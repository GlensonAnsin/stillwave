#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use std::sync::{Arc, Mutex};
use std::time::Duration;
use stillwave_core::cpal_io::{list_inputs, list_outputs, CpalFactory};
use stillwave_core::denoiser::{deepfilter::DeepFilter, Denoiser};
use stillwave_core::device::DeviceFactory;
use stillwave_core::phone::{PhoneHub, WithPhone};
use stillwave_phone::{PhoneServer, ServerConfig};
use stillwave_core::service::{Service, ServiceDeps, Status};
use stillwave_core::system_mic::{self, PreferredMic};
use tauri::menu::{CheckMenuItem, Menu, MenuItem, PredefinedMenuItem, Submenu};
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use tauri::{AppHandle, Emitter, Manager, RunEvent, State, WindowEvent};
use tauri_plugin_autostart::{MacosLauncher, ManagerExt};
use tauri_plugin_updater::UpdaterExt;

struct AppState(Mutex<Service>);

/// The phone-as-microphone feature: the hub the engine reads from, and the server while it is switched on.
struct PhoneState {
    hub: PhoneHub,
    server: Mutex<Option<PhoneServer>>,
    /// The microphone to go back to when the phone is stopped (None = nothing remembered).
    previous_mic: Mutex<Option<Option<String>>>,
}

#[derive(serde::Serialize)]
struct PhoneInfo {
    listening: bool,
    url: Option<String>,
    qr_svg: Option<String>,
    connected: Option<String>,
    /// The phone is also playing the computer's sound.
    speaker: bool,
}

fn phone_info(p: &PhoneState) -> PhoneInfo {
    let g = p.server.lock().unwrap_or_else(|e| e.into_inner());
    let url = g.as_ref().map(|s| s.url.clone());
    let qr_svg = url.as_deref().and_then(|u| {
        qrcode::QrCode::new(u.as_bytes()).ok().map(|c| {
            c.render::<qrcode::render::svg::Color>().min_dimensions(220, 220).quiet_zone(true).build()
        })
    });
    PhoneInfo { listening: g.is_some(), url, qr_svg, connected: p.hub.connected_name(), speaker: p.hub.speaker_active() }
}

#[derive(serde::Serialize, Clone)]
struct UpdateInfo {
    available: bool,
    version: Option<String>,
    notes: Option<String>,
    current: String,
    /// False where the app cannot replace itself (a Linux .deb is updated by the package manager).
    supported: bool,
}

fn updates_supported() -> bool {
    !cfg!(target_os = "linux") || std::env::var_os("APPIMAGE").is_some()
}

async fn find_update(app: &AppHandle) -> Result<UpdateInfo, String> {
    let current = app.package_info().version.to_string();
    if !updates_supported() {
        return Ok(UpdateInfo { available: false, version: None, notes: None, current, supported: false });
    }
    let found = app.updater().map_err(|e| e.to_string())?.check().await.map_err(|e| e.to_string())?;
    Ok(match found {
        Some(u) => UpdateInfo { available: true, version: Some(u.version), notes: u.body, current, supported: true },
        None => UpdateInfo { available: false, version: None, notes: None, current, supported: true },
    })
}

#[tauri::command]
async fn check_update(app: AppHandle) -> Result<UpdateInfo, String> {
    find_update(&app).await
}

#[tauri::command]
async fn install_update(app: AppHandle) -> Result<(), String> {
    let update = app
        .updater()
        .map_err(|e| e.to_string())?
        .check()
        .await
        .map_err(|e| e.to_string())?
        .ok_or_else(|| "No update available".to_string())?;
    update.download_and_install(|_, _| {}, || {}).await.map_err(|e| e.to_string())?;
    app.restart()
}

#[tauri::command]
fn phone_status(p: State<PhoneState>) -> PhoneInfo {
    phone_info(&p)
}

#[tauri::command]
fn phone_start(p: State<PhoneState>) -> Result<PhoneInfo, String> {
    {
        let mut g = p.server.lock().unwrap_or_else(|e| e.into_inner());
        if g.is_none() {
            *g = Some(stillwave_phone::start(p.hub.clone(), ServerConfig::default()).map_err(|e| e.to_string())?);
        }
    }
    Ok(phone_info(&p))
}

#[tauri::command]
fn phone_stop(app: AppHandle, p: State<PhoneState>, s: State<AppState>) -> PhoneInfo {
    if let Some(server) = p.server.lock().unwrap_or_else(|e| e.into_inner()).take() {
        server.stop();
    }
    let back = p.previous_mic.lock().unwrap_or_else(|e| e.into_inner()).take();
    let mut g = svc(&s);
    if g.settings().mic.as_deref().is_some_and(stillwave_core::phone::is_phone_selection) {
        g.set_mic(back.unwrap_or(None));
    }
    drop(g);
    refresh_tray(&app);
    phone_info(&p)
}

fn svc<'a>(s: &'a State<'_, AppState>) -> std::sync::MutexGuard<'a, Service> {
    s.0.lock().unwrap_or_else(|e| e.into_inner())
}

#[tauri::command]
fn get_status(s: State<AppState>) -> Status {
    svc(&s).status()
}

#[tauri::command]
fn list_mics(s: State<AppState>) -> Vec<String> {
    svc(&s).list_mics()
}

/// The device "System default" currently resolves to. Async because enumerating devices is slow.
#[tauri::command]
async fn default_mic(s: State<'_, AppState>) -> Result<Option<String>, String> {
    let preferred = svc(&s).preferred();
    Ok(CpalFactory::following(preferred).default_capture_name())
}

#[tauri::command]
fn set_auto_default(s: State<AppState>, on: bool) -> Status {
    let mut g = svc(&s);
    g.set_auto_default(on);
    g.status()
}

#[tauri::command]
fn set_enabled(app: AppHandle, s: State<AppState>, on: bool) -> Status {
    let st = {
        let mut g = svc(&s);
        g.set_enabled(on);
        g.status()
    };
    refresh_tray(&app);
    st
}

#[tauri::command]
fn set_intensity(s: State<AppState>, value: f32) -> Status {
    let mut g = svc(&s);
    g.set_intensity(value);
    g.status()
}

#[tauri::command]
fn set_mic(app: AppHandle, s: State<AppState>, name: Option<String>) -> Status {
    let st = {
        let mut g = svc(&s);
        g.set_mic(name);
        g.status()
    };
    refresh_tray(&app);
    st
}

#[tauri::command]
async fn retry_start(s: State<'_, AppState>) -> Result<Status, String> {
    let mut g = svc(&s);
    g.start();
    Ok(g.status())
}

#[tauri::command]
fn set_start_with_windows(app: AppHandle, s: State<AppState>, on: bool) -> Status {
    let al = app.autolaunch();
    let _ = if on { al.enable() } else { al.disable() };
    let mut g = svc(&s);
    g.set_start_with_windows(on);
    g.status()
}

#[tauri::command]
fn set_buffer_frames(s: State<AppState>, frames: usize) -> Status {
    let mut g = svc(&s);
    g.set_buffer_frames(frames);
    g.status()
}

fn show_main(app: &AppHandle) {
    if let Some(w) = app.get_webview_window("main") {
        let _ = w.show();
        let _ = w.unminimize();
        let _ = w.set_focus();
    }
}

fn build_menu(app: &AppHandle) -> tauri::Result<Menu<tauri::Wry>> {
    let state = app.state::<AppState>();
    let (st, mics) = {
        let mut g = svc(&state);
        (g.status(), g.list_mics())
    };
    let toggle = CheckMenuItem::with_id(app, "toggle", "Noise cancelling on", true, st.enabled, None::<&str>)?;
    let mic_menu = Submenu::with_id(app, "mics", "Microphone", true)?;
    mic_menu.append(&CheckMenuItem::with_id(app, "mic:", "System default", true, st.mic.is_none(), None::<&str>)?)?;
    for m in &mics {
        mic_menu.append(&CheckMenuItem::with_id(
            app,
            format!("mic:{m}"),
            m,
            true,
            st.mic.as_deref() == Some(m.as_str()),
            None::<&str>,
        )?)?;
    }
    let open = MenuItem::with_id(app, "open", "Open Stillwave", true, None::<&str>)?;
    let quit = MenuItem::with_id(app, "quit", "Quit", true, None::<&str>)?;
    Menu::with_items(app, &[&toggle, &mic_menu, &PredefinedMenuItem::separator(app)?, &open, &quit])
}

fn refresh_tray(app: &AppHandle) {
    if let (Some(tray), Ok(menu)) = (app.tray_by_id("main"), build_menu(app)) {
        let _ = tray.set_menu(Some(menu));
    }
}

fn on_menu(app: &AppHandle, id: &str) {
    let state = app.state::<AppState>();
    match id {
        "toggle" => {
            let mut g = svc(&state);
            let on = !g.settings().enabled;
            g.set_enabled(on);
        }
        "open" => show_main(app),
        "quit" => app.exit(0),
        _ => {
            if let Some(name) = id.strip_prefix("mic:") {
                svc(&state).set_mic(if name.is_empty() { None } else { Some(name.to_string()) });
            }
        }
    }
    refresh_tray(app);
}

/// When a phone connects while the phone feature is on, switch the engine to it (remembering the old mic).
fn follow_phone(app: &AppHandle, last: &mut Option<String>) {
    let p = app.state::<PhoneState>();
    let now = p.hub.connected_name();
    if now == *last {
        return;
    }
    *last = now.clone();
    let Some(name) = now else { return };
    if p.server.lock().unwrap_or_else(|e| e.into_inner()).is_none() {
        return;
    }
    let s = app.state::<AppState>();
    let mut g = svc(&s);
    let current = g.settings().mic.clone();
    if !current.as_deref().is_some_and(stillwave_core::phone::is_phone_selection) {
        *p.previous_mic.lock().unwrap_or_else(|e| e.into_inner()) = Some(current);
    }
    g.set_mic(Some(format!("{}{}", stillwave_core::phone::MIC_PREFIX, name)));
    drop(g);
    refresh_tray(app);
}

#[derive(Default)]
struct DeviceSnapshot {
    mics: Vec<String>,
    cable: bool,
}

/// Enumerating WASAPI devices takes hundreds of ms (about 850 ms with a USB headset attached), so
/// it must never run on the UI path or under the service lock.
fn scan_devices() -> DeviceSnapshot {
    DeviceSnapshot {
        mics: list_inputs(),
        cable: cfg!(target_os = "linux") || list_outputs().iter().any(|n| n.to_lowercase().contains(&stillwave_core::virtual_mic::sink_match().to_lowercase())),
    }
}

fn make_service_deps(hub: PhoneHub) -> ServiceDeps {
    let cache = Arc::new(Mutex::new(scan_devices()));
    {
        let cache = cache.clone();
        std::thread::spawn(move || loop {
            std::thread::sleep(Duration::from_secs(3));
            let snap = scan_devices();
            *cache.lock().unwrap_or_else(|e| e.into_inner()) = snap;
        });
    }
    let (mics, cable) = (cache.clone(), cache);
    let (hub_for_factory, hub_for_list) = (hub.clone(), hub);
    let preferred = PreferredMic::default();
    let preferred_for_factory = preferred.clone();
    ServiceDeps {
        factory: Box::new(move || {
            let inner = CpalFactory::following(preferred_for_factory.clone());
            Box::new(WithPhone { inner, hub: hub_for_factory.clone() })
        }),
        system_mic: system_mic::native(),
        preferred,
        denoiser: Box::new(|| DeepFilter::new().map(|d| Box::new(d) as Box<dyn Denoiser>)),
        list_mics: Box::new(move || {
            let mut m = mics.lock().unwrap_or_else(|e| e.into_inner()).mics.clone();
            m.extend(hub_for_list.mics());
            m
        }),
        cable_present: Box::new(move || cable.lock().unwrap_or_else(|e| e.into_inner()).cable),
    }
}

fn main() {
    // Run by the uninstaller, so the system is not left on a microphone that is about to go silent.
    if std::env::args().any(|a| a == "--restore-default-mic") {
        if let Some(data) = std::env::var_os("APPDATA") {
            let settings = std::path::Path::new(&data).join("dev.stillwave.app").join("settings.json");
            system_mic::restore(&*system_mic::native(), &settings);
        }
        return;
    }

    let app = tauri::Builder::default()
        .plugin(tauri_plugin_updater::Builder::new().build())
        .plugin(tauri_plugin_single_instance::init(|app, _args, _cwd| show_main(app)))
        .plugin(tauri_plugin_autostart::init(MacosLauncher::LaunchAgent, Some(vec!["--minimized"])))
        .on_window_event(|w, e| {
            if let WindowEvent::CloseRequested { api, .. } = e {
                api.prevent_close(); // keep the engine running in the tray
                let _ = w.hide();
            }
        })
        .invoke_handler(tauri::generate_handler![
            get_status,
            list_mics,
            default_mic,
            set_auto_default,
            set_enabled,
            set_intensity,
            set_mic,
            retry_start,
            set_start_with_windows,
            set_buffer_frames,
            phone_status,
            phone_start,
            phone_stop,
            check_update,
            install_update
        ])
        .setup(|app| {
            let path = app.path().app_config_dir()?.join("settings.json");
            let hub = PhoneHub::new();
            let mut service = Service::new(make_service_deps(hub.clone()), Some(path));
            service.start(); // a failure is shown in the UI, not fatal
            let al = app.autolaunch();
            let _ = if service.settings().start_with_windows { al.enable() } else { al.disable() };
            app.manage(AppState(Mutex::new(service)));
            app.manage(PhoneState { hub, server: Mutex::new(None), previous_mic: Mutex::new(None) });

            TrayIconBuilder::with_id("main")
                .icon(app.default_window_icon().cloned().expect("window icon"))
                .tooltip("Stillwave")
                .menu(&build_menu(app.handle())?)
                .on_menu_event(|app, ev| on_menu(app, ev.id().as_ref()))
                .on_tray_icon_event(|tray, ev| {
                    if let TrayIconEvent::Click { button: MouseButton::Left, button_state: MouseButtonState::Up, .. } = ev {
                        show_main(tray.app_handle());
                    }
                })
                .build(app)?;

            if !std::env::args().any(|a| a == "--minimized") {
                show_main(app.handle());
            }

            // Look for a new version shortly after start and then every few hours; the UI shows a banner.
            let updater_handle = app.handle().clone();
            std::thread::spawn(move || {
                std::thread::sleep(Duration::from_secs(15));
                loop {
                    if let Ok(info) = tauri::async_runtime::block_on(find_update(&updater_handle)) {
                        if info.available {
                            let _ = updater_handle.emit("update-available", info);
                        }
                    }
                    std::thread::sleep(Duration::from_secs(6 * 3600));
                }
            });

            // 10 Hz status feed; tray menu re-synced every 3 s (mic hot-plug, external changes).
            let handle = app.handle().clone();
            std::thread::spawn(move || {
                let mut tick = 0u32;
                let mut last_phone: Option<String> = None;
                loop {
                    std::thread::sleep(Duration::from_millis(100));
                    let st = svc(&handle.state::<AppState>()).status();
                    let _ = handle.emit("status", st);
                    tick += 1;
                    if tick % 5 == 0 {
                        follow_phone(&handle, &mut last_phone);
                    }
                    if tick % 20 == 0 {
                        svc(&handle.state::<AppState>()).sync_system_mic();
                    }
                    if tick % 30 == 0 {
                        refresh_tray(&handle);
                    }
                }
            });
            Ok(())
        })
        .build(tauri::generate_context!())
        .expect("error building Stillwave");

    app.run(|handle, event| {
        if let RunEvent::Exit = event {
            svc(&handle.state::<AppState>()).stop();
        }
    });
}
