#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use std::sync::{Arc, Mutex};
use std::time::Duration;
use stillwave_core::cpal_io::{list_inputs, list_outputs, CpalFactory};
use stillwave_core::denoiser::{deepfilter::DeepFilter, Denoiser};
use stillwave_core::service::{Service, ServiceDeps, Status};
use tauri::menu::{CheckMenuItem, Menu, MenuItem, PredefinedMenuItem, Submenu};
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use tauri::{AppHandle, Emitter, Manager, RunEvent, State, WindowEvent};
use tauri_plugin_autostart::{MacosLauncher, ManagerExt};

struct AppState(Mutex<Service>);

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

fn make_service_deps() -> ServiceDeps {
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
    ServiceDeps {
        factory: Box::new(|| Box::new(CpalFactory::new())),
        denoiser: Box::new(|| DeepFilter::new().map(|d| Box::new(d) as Box<dyn Denoiser>)),
        list_mics: Box::new(move || mics.lock().unwrap_or_else(|e| e.into_inner()).mics.clone()),
        cable_present: Box::new(move || cable.lock().unwrap_or_else(|e| e.into_inner()).cable),
    }
}

fn main() {
    let app = tauri::Builder::default()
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
            set_enabled,
            set_intensity,
            set_mic,
            retry_start,
            set_start_with_windows,
            set_buffer_frames
        ])
        .setup(|app| {
            let path = app.path().app_config_dir()?.join("settings.json");
            let mut service = Service::new(make_service_deps(), Some(path));
            service.start(); // a failure is shown in the UI, not fatal
            let al = app.autolaunch();
            let _ = if service.settings().start_with_windows { al.enable() } else { al.disable() };
            app.manage(AppState(Mutex::new(service)));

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

            // 10 Hz status feed; tray menu re-synced every 3 s (mic hot-plug, external changes).
            let handle = app.handle().clone();
            std::thread::spawn(move || {
                let mut tick = 0u32;
                loop {
                    std::thread::sleep(Duration::from_millis(100));
                    let st = svc(&handle.state::<AppState>()).status();
                    let _ = handle.emit("status", st);
                    tick += 1;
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
