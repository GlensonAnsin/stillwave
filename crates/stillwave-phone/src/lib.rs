//! Receives a phone's microphone over the local network.
//!
//! The desktop app starts a [`PhoneServer`]. The phone opens its URL (shown as a QR code), a small web page asks for
//! the microphone and streams 16-bit PCM over a WebSocket. Browsers only allow microphone access on HTTPS, so the
//! server uses a self-signed certificate generated at start; the phone shows a one-time warning to accept.
//! Access needs the random token in the URL, which only the QR code carries.

use axum::extract::ws::{Message, WebSocket, WebSocketUpgrade};
use axum::extract::{Query, State};
use axum::http::{header, HeaderValue, StatusCode};
use axum::response::{Html, IntoResponse, Response};
use axum::routing::get;
use axum::Router;
use serde::Deserialize;
use std::net::{IpAddr, Ipv4Addr, SocketAddr, TcpListener, UdpSocket};
use std::sync::Arc;
use std::time::Duration;
use stillwave_core::device::CaptureSource;
use stillwave_core::device::DeviceError;
use stillwave_core::phone::PhoneHub;

const PAGE: &str = include_str!("phone.html");

#[derive(Debug, thiserror::Error)]
pub enum PhoneError {
    #[error("could not listen: {0}")]
    Listen(String),
    #[error("could not create the certificate: {0}")]
    Cert(String),
    #[error("could not read randomness: {0}")]
    Random(String),
}

/// Opens a capture of what the computer is playing (sent to the phone's speaker). Replaceable for tests.
pub type SpeakerSource = Arc<dyn Fn() -> Result<Box<dyn CaptureSource>, DeviceError> + Send + Sync>;

#[derive(Clone)]
pub struct ServerConfig {
    /// 0 picks a free port.
    pub port: u16,
    /// Plain HTTP is for tests only; phones need HTTPS.
    pub tls: bool,
    pub bind: IpAddr,
    /// Host shown in the URL; defaults to the machine's LAN address.
    pub public_host: Option<String>,
    pub speaker_source: SpeakerSource,
}

impl Default for ServerConfig {
    fn default() -> Self {
        Self {
            port: 8443,
            tls: true,
            bind: IpAddr::V4(Ipv4Addr::UNSPECIFIED),
            public_host: None,
            speaker_source: Arc::new(stillwave_core::cpal_io::open_loopback),
        }
    }
}

pub struct PhoneServer {
    pub url: String,
    pub token: String,
    pub port: u16,
    handle: axum_server::Handle,
    thread: Option<std::thread::JoinHandle<()>>,
}

impl PhoneServer {
    pub fn stop(mut self) {
        self.handle.graceful_shutdown(Some(Duration::from_millis(500)));
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

impl Drop for PhoneServer {
    fn drop(&mut self) {
        self.handle.shutdown();
    }
}

#[derive(Clone)]
struct AppState {
    hub: PhoneHub,
    token: Arc<str>,
    speaker: SpeakerSource,
}

#[derive(Deserialize)]
struct TokenQuery {
    t: Option<String>,
}

#[derive(Deserialize)]
struct Hello {
    name: String,
    rate: u32,
    /// The phone wants the computer's sound played on it.
    #[serde(default)]
    speaker: bool,
}

/// 48 kHz mono f32 -> little-endian 16-bit PCM bytes.
pub fn f32_to_i16_le(x: &[f32]) -> Vec<u8> {
    x.iter().flat_map(|&v| ((v.clamp(-1.0, 1.0) * 32767.0) as i16).to_le_bytes()).collect()
}

/// The machine's address on the local network (no packet is sent).
pub fn lan_ip() -> Option<IpAddr> {
    let s = UdpSocket::bind("0.0.0.0:0").ok()?;
    s.connect("192.0.2.1:9").ok()?;
    let ip = s.local_addr().ok()?.ip();
    (!ip.is_unspecified() && !ip.is_loopback()).then_some(ip)
}

pub fn random_token() -> Result<String, PhoneError> {
    let mut b = [0u8; 16];
    getrandom::getrandom(&mut b).map_err(|e| PhoneError::Random(e.to_string()))?;
    Ok(b.iter().map(|x| format!("{x:02x}")).collect())
}

fn token_ok(expected: &str, given: Option<&str>) -> bool {
    let g = given.unwrap_or("");
    if g.len() != expected.len() {
        return false;
    }
    g.bytes().zip(expected.bytes()).fold(0u8, |a, (x, y)| a | (x ^ y)) == 0
}

fn forbidden() -> Response {
    (StatusCode::FORBIDDEN, "Open the link from the Stillwave QR code.").into_response()
}

async fn index(State(st): State<AppState>, Query(q): Query<TokenQuery>) -> Response {
    if !token_ok(&st.token, q.t.as_deref()) {
        return forbidden();
    }
    let mut r = Html(PAGE).into_response();
    let h = r.headers_mut();
    h.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    h.insert(header::REFERRER_POLICY, HeaderValue::from_static("no-referrer"));
    r
}

async fn ws(State(st): State<AppState>, Query(q): Query<TokenQuery>, up: WebSocketUpgrade) -> Response {
    if !token_ok(&st.token, q.t.as_deref()) {
        return forbidden();
    }
    up.max_message_size(64 * 1024).on_upgrade(move |sock| stream(sock, st.hub, st.speaker))
}

async fn stream(mut sock: WebSocket, hub: PhoneHub, speaker: SpeakerSource) {
    // The first message must be a text hello with the phone's name and sample rate.
    let hello = match tokio::time::timeout(Duration::from_secs(5), sock.recv()).await {
        Ok(Some(Ok(Message::Text(t)))) => serde_json::from_str::<Hello>(&t).ok(),
        _ => None,
    };
    let Some(hello) = hello.filter(|h| (8_000..=96_000).contains(&h.rate)) else {
        let _ = sock.close().await;
        return;
    };
    let Ok(mut session) = hub.connect(&hello.name, hello.rate) else {
        let _ = sock.close().await;
        return;
    };

    // Optional: send the computer's sound to the phone over the same connection.
    let (tx, mut rx) = tokio::sync::mpsc::channel::<Vec<u8>>(64);
    let mut tap: Option<Box<dyn CaptureSource>> = None;
    if hello.speaker {
        let started = (speaker)().and_then(|mut cap| {
            let tx = tx.clone();
            cap.start(
                Box::new(move |frame| {
                    let _ = tx.try_send(f32_to_i16_le(frame)); // a slow phone drops audio, never blocks capture
                }),
                Box::new(|_| {}),
            )
            .map(|_| cap)
        });
        match started {
            Ok(cap) => {
                tap = Some(cap);
                hub.set_speaker_active(true);
            }
            Err(e) => {
                let reason = e.to_string().replace('"', "'");
                let _ = sock.send(Message::Text(format!(r#"{{"speaker":"unavailable","reason":"{reason}"}}"#))).await;
            }
        }
    }

    loop {
        tokio::select! {
            msg = sock.recv() => match msg {
                Some(Ok(Message::Binary(b))) => session.push_i16_le(&b),
                Some(Ok(Message::Close(_))) | None | Some(Err(_)) => break,
                Some(Ok(Message::Text(t))) if t == "bye" => break,
                _ => {}
            },
            Some(frame) = rx.recv() => {
                if sock.send(Message::Binary(frame)).await.is_err() {
                    break;
                }
            }
        }
    }
    if let Some(mut cap) = tap {
        cap.stop();
        hub.set_speaker_active(false);
    }
    // dropping `session` disconnects the phone
}

fn make_cert(host: &str) -> Result<(String, String), PhoneError> {
    let mut sans = vec!["localhost".to_string()];
    if !sans.iter().any(|s| s == host) {
        sans.push(host.to_string());
    }
    let ck = rcgen::generate_simple_self_signed(sans).map_err(|e| PhoneError::Cert(e.to_string()))?;
    Ok((ck.cert.pem(), ck.key_pair.serialize_pem()))
}

pub fn start(hub: PhoneHub, cfg: ServerConfig) -> Result<PhoneServer, PhoneError> {
    let token = random_token()?;
    let listener =
        TcpListener::bind(SocketAddr::new(cfg.bind, cfg.port)).map_err(|e| PhoneError::Listen(e.to_string()))?;
    listener.set_nonblocking(true).map_err(|e| PhoneError::Listen(e.to_string()))?;
    let port = listener.local_addr().map_err(|e| PhoneError::Listen(e.to_string()))?.port();
    let host = cfg
        .public_host
        .clone()
        .or_else(|| lan_ip().map(|i| i.to_string()))
        .unwrap_or_else(|| "localhost".to_string());
    let scheme = if cfg.tls { "https" } else { "http" };
    let url = format!("{scheme}://{host}:{port}/?t={token}");

    let tls = if cfg.tls {
        #[allow(deprecated)]
        let _ = rustls::crypto::ring::default_provider().install_default();
        let (cert, key) = make_cert(&host)?;
        Some((cert, key))
    } else {
        None
    };

    let app = Router::new()
        .route("/", get(index))
        .route("/ws", get(ws))
        .with_state(AppState { hub, token: token.clone().into(), speaker: cfg.speaker_source.clone() });
    let handle = axum_server::Handle::new();
    let h2 = handle.clone();
    let thread = std::thread::spawn(move || {
        let Ok(rt) = tokio::runtime::Builder::new_multi_thread().worker_threads(2).enable_all().build() else {
            return;
        };
        rt.block_on(async move {
            let res = match tls {
                Some((cert, key)) => {
                    match axum_server::tls_rustls::RustlsConfig::from_pem(cert.into_bytes(), key.into_bytes()).await {
                        Ok(conf) => axum_server::from_tcp_rustls(listener, conf)
                            .handle(h2)
                            .serve(app.into_make_service())
                            .await,
                        Err(e) => Err(e),
                    }
                }
                None => axum_server::from_tcp(listener).handle(h2).serve(app.into_make_service()).await,
            };
            if let Err(e) = res {
                eprintln!("phone server stopped: {e}");
            }
        });
    });
    Ok(PhoneServer { url, token, port, handle, thread: Some(thread) })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Read, Write};
    use std::net::TcpStream;

    fn plain_server(hub: &PhoneHub) -> PhoneServer {
        let cfg = ServerConfig { port: 0, tls: false, bind: Ipv4Addr::LOCALHOST.into(), public_host: Some("127.0.0.1".into()), ..Default::default() };
        start(hub.clone(), cfg).unwrap()
    }

    fn http_get(port: u16, path: &str) -> String {
        let mut s = TcpStream::connect(("127.0.0.1", port)).unwrap();
        write!(s, "GET {path} HTTP/1.1\r\nHost: x\r\nConnection: close\r\n\r\n").unwrap();
        let mut out = String::new();
        s.read_to_string(&mut out).unwrap();
        out
    }

    fn wait_for<T>(mut f: impl FnMut() -> Option<T>) -> Option<T> {
        for _ in 0..100 {
            if let Some(v) = f() {
                return Some(v);
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        None
    }

    #[test]
    fn page_needs_the_token() {
        let hub = PhoneHub::new();
        let srv = plain_server(&hub);
        assert!(http_get(srv.port, "/").starts_with("HTTP/1.1 403"));
        assert!(http_get(srv.port, "/?t=wrong").starts_with("HTTP/1.1 403"));
        let ok = http_get(srv.port, &format!("/?t={}", srv.token));
        assert!(ok.starts_with("HTTP/1.1 200"), "{ok}");
        assert!(ok.to_lowercase().contains("referrer-policy: no-referrer"));
        assert!(ok.contains("getUserMedia"));
        srv.stop();
    }

    #[test]
    fn audio_reaches_the_hub_and_disconnect_clears_it() {
        let hub = PhoneHub::new();
        let srv = plain_server(&hub);
        let url = format!("ws://127.0.0.1:{}/ws?t={}", srv.port, srv.token);
        let (mut ws, _) = tungstenite::connect(url).unwrap();
        ws.send(tungstenite::Message::Text(r#"{"name":"Test Phone","rate":48000}"#.into())).unwrap();
        let pcm: Vec<u8> = (0..960).flat_map(|i| (((i % 50) as i16 - 25) * 500).to_le_bytes()).collect();
        ws.send(tungstenite::Message::Binary(pcm)).unwrap();
        assert_eq!(wait_for(|| hub.connected_name()).as_deref(), Some("Test Phone"));
        ws.close(None).unwrap();
        drop(ws);
        assert!(wait_for(|| hub.connected_name().is_none().then_some(())).is_some(), "phone still connected");
        srv.stop();
    }

    #[test]
    fn websocket_with_wrong_token_or_bad_hello_is_refused() {
        let hub = PhoneHub::new();
        let srv = plain_server(&hub);
        assert!(tungstenite::connect(format!("ws://127.0.0.1:{}/ws?t=nope", srv.port)).is_err());
        let (mut ws, _) = tungstenite::connect(format!("ws://127.0.0.1:{}/ws?t={}", srv.port, srv.token)).unwrap();
        ws.send(tungstenite::Message::Text(r#"{"name":"x","rate":5}"#.into())).unwrap();
        std::thread::sleep(Duration::from_millis(300));
        assert!(hub.connected_name().is_none());
        srv.stop();
    }

    struct ToneTap {
        stop: Arc<std::sync::atomic::AtomicBool>,
        h: Option<std::thread::JoinHandle<()>>,
    }
    impl CaptureSource for ToneTap {
        fn start(&mut self, mut push: stillwave_core::device::PushFn, _e: stillwave_core::device::ErrorFn) -> Result<(), DeviceError> {
            let stop = self.stop.clone();
            self.h = Some(std::thread::spawn(move || {
                let mut n = 0usize;
                while !stop.load(std::sync::atomic::Ordering::SeqCst) {
                    let f: Vec<f32> = (0..480).map(|i| ((n + i) as f32 * 0.05).sin() * 0.5).collect();
                    n += 480;
                    push(&f);
                    std::thread::sleep(Duration::from_millis(10));
                }
            }));
            Ok(())
        }
        fn stop(&mut self) {
            self.stop.store(true, std::sync::atomic::Ordering::SeqCst);
            if let Some(h) = self.h.take() {
                let _ = h.join();
            }
        }
    }

    fn server_with(hub: &PhoneHub, source: SpeakerSource) -> PhoneServer {
        let cfg = ServerConfig {
            port: 0,
            tls: false,
            bind: Ipv4Addr::LOCALHOST.into(),
            public_host: Some("127.0.0.1".into()),
            speaker_source: source,
        };
        start(hub.clone(), cfg).unwrap()
    }

    #[test]
    fn computer_sound_is_sent_to_a_phone_that_asks_for_it() {
        let hub = PhoneHub::new();
        let srv = server_with(
            &hub,
            Arc::new(|| Ok(Box::new(ToneTap { stop: Arc::new(false.into()), h: None }) as Box<dyn CaptureSource>)),
        );
        let (mut ws, _) = tungstenite::connect(format!("ws://127.0.0.1:{}/ws?t={}", srv.port, srv.token)).unwrap();
        ws.send(tungstenite::Message::Text(r#"{"name":"P","rate":48000,"speaker":true}"#.into())).unwrap();
        let mut bytes = 0usize;
        let mut loud = false;
        while bytes < 4_800 * 2 {
            match ws.read().unwrap() {
                tungstenite::Message::Binary(b) => {
                    bytes += b.len();
                    loud |= b.chunks_exact(2).any(|c| i16::from_le_bytes([c[0], c[1]]).abs() > 8_000);
                }
                _ => {}
            }
        }
        assert!(loud, "the tone did not arrive");
        assert!(hub.speaker_active());
        ws.close(None).unwrap();
        drop(ws);
        assert!(wait_for(|| (!hub.speaker_active()).then_some(())).is_some(), "speaker flag stayed on");
        srv.stop();
    }

    #[test]
    fn nothing_is_sent_unless_the_phone_asks() {
        let hub = PhoneHub::new();
        let srv = server_with(&hub, Arc::new(|| panic!("must not open the computer's sound")));
        let (mut ws, _) = tungstenite::connect(format!("ws://127.0.0.1:{}/ws?t={}", srv.port, srv.token)).unwrap();
        ws.send(tungstenite::Message::Text(r#"{"name":"P","rate":48000}"#.into())).unwrap();
        assert_eq!(wait_for(|| hub.connected_name()).as_deref(), Some("P"));
        assert!(!hub.speaker_active());
        ws.close(None).unwrap();
        srv.stop();
    }

    #[test]
    fn unavailable_computer_sound_is_reported_and_the_mic_still_works() {
        let hub = PhoneHub::new();
        let srv = server_with(&hub, Arc::new(|| Err(DeviceError::NotFound("default speakers".into()))));
        let (mut ws, _) = tungstenite::connect(format!("ws://127.0.0.1:{}/ws?t={}", srv.port, srv.token)).unwrap();
        ws.send(tungstenite::Message::Text(r#"{"name":"P","rate":48000,"speaker":true}"#.into())).unwrap();
        match ws.read().unwrap() {
            tungstenite::Message::Text(t) => {
                let v: serde_json::Value = serde_json::from_str(&t).unwrap();
                assert_eq!(v["speaker"], "unavailable");
                assert!(v["reason"].as_str().unwrap().contains("default speakers"));
            }
            m => panic!("expected the unavailable notice, got {m:?}"),
        }
        assert_eq!(hub.connected_name().as_deref(), Some("P"));
        assert!(!hub.speaker_active());
        ws.close(None).unwrap();
        srv.stop();
    }

    #[test]
    fn pcm_conversion_clamps_and_is_little_endian() {
        assert_eq!(f32_to_i16_le(&[0.0, 1.0, -2.0]), vec![0, 0, 0xFF, 0x7F, 0x01, 0x80]);
    }

    #[test]
    fn token_compare_and_generation() {
        assert!(token_ok("abc", Some("abc")));
        assert!(!token_ok("abc", Some("abd")));
        assert!(!token_ok("abc", Some("ab")));
        assert!(!token_ok("abc", None));
        let a = random_token().unwrap();
        assert_eq!(a.len(), 32);
        assert_ne!(a, random_token().unwrap());
    }

    #[test]
    fn tls_server_starts_and_reports_an_https_url() {
        let hub = PhoneHub::new();
        let cfg = ServerConfig { port: 0, tls: true, bind: Ipv4Addr::LOCALHOST.into(), public_host: Some("127.0.0.1".into()), ..Default::default() };
        let srv = start(hub, cfg).unwrap();
        assert!(srv.url.starts_with("https://127.0.0.1:"));
        assert!(wait_for(|| TcpStream::connect(("127.0.0.1", srv.port)).ok()).is_some());
        srv.stop();
    }
}
