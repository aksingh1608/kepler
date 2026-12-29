//! The `screen` part of Kepler: a small web server showing what the camera
//! sees, with boxes, labels and distances, the list of objects in view, the
//! frame rate and the time from capture to display.
//!
//! `GET /` serves one plain HTML page (`page.html`, no build step). The page
//! opens a WebSocket on `/ws` and receives:
//!
//! - binary messages, one per frame: a little-endian `u32` header length, a
//!   JSON header (see [`FrameHeader`]), then the JPEG picture.
//! - text messages: `{"type":"status","message":...}` when there is no
//!   picture, and `{"type":"pong",...}` replies to the page's clock pings.
//!
//! The page acknowledges each frame once it is drawn, and the server keeps at
//! most [`MAX_IN_FLIGHT`] frames unacknowledged, so a slow link skips frames
//! instead of falling behind. The page also reports its frame rate and
//! latency, which are logged and served as JSON on `GET /stats`.

pub mod preview;
use std::net::{IpAddr, SocketAddr, UdpSocket};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use anyhow::Context as _;
use axum::Router;
use axum::body::Bytes;
use axum::extract::State;
use axum::extract::ws::{Message, WebSocket, WebSocketUpgrade};
use axum::http::{HeaderMap, StatusCode, header};
use axum::response::{Html, IntoResponse, Json, Response};
use axum::routing::get;
use kepler_core::{Bus, Config, Detection, Frame, Sight, SightReceiver, unix_ms};
use serde::{Deserialize, Serialize};
use tokio::net::TcpListener;
use tokio::sync::{Notify, watch};

/// Name used in logs.
pub const NAME: &str = "screen";

/// Frames a page may have unacknowledged before it is sent no more.
pub const MAX_IN_FLIGHT: u32 = 2;
/// How long to wait for connections to close at shutdown.
const SHUTDOWN_GRACE: Duration = Duration::from_secs(3);
/// How often to log the page's own report of what it shows.
const LOG_PAGE_STATS_EVERY: Duration = Duration::from_secs(30);

const PAGE: &str = include_str!("page.html");

/// Starts the part and runs until shutdown.
pub async fn run(bus: Bus, config: Arc<Config>, sight: SightReceiver) -> anyhow::Result<()> {
    let address = config.screen.address;
    if !address.ip().is_loopback() {
        tracing::warn!("camera feed has no authentication and is listening on {address}");
    }
    let listener = TcpListener::bind(address)
        .await
        .with_context(|| format!("listening on {address}"))?;
    tracing::info!("{NAME} started: open {}", page_url(listener.local_addr()?));

    let (stop_tx, stop_rx) = watch::channel(false);
    let server = serve(listener, sight, config.screen.jpeg_quality, stop_rx);
    tokio::pin!(server);
    tokio::select! {
        result = &mut server => return result,
        () = bus.stopped() => {}
    }
    let _ = stop_tx.send(true);
    match tokio::time::timeout(SHUTDOWN_GRACE, server).await {
        Ok(result) => result?,
        Err(_) => {
            tracing::warn!("{NAME}: connections still open after {SHUTDOWN_GRACE:?}, dropping them")
        }
    }
    tracing::info!("{NAME} stopped");
    Ok(())
}

/// Serves the page on `listener` until `stop` turns true.
pub async fn serve(
    listener: TcpListener,
    sight: SightReceiver,
    jpeg_quality: u8,
    stop: watch::Receiver<bool>,
) -> anyhow::Result<()> {
    let (encoded, _) = watch::channel(None);
    let state = AppState {
        refresh: Arc::new(Notify::new()),
        encoded: Arc::new(encoded),
        stop: stop.clone(),
        page_stats: Arc::new(Mutex::new(None)),
    };
    let encoder = encode_loop(
        sight,
        state.encoded.clone(),
        state.refresh.clone(),
        jpeg_quality.clamp(1, 100),
        stop.clone(),
    );
    let app = Router::new()
        .route("/", get(page))
        .route("/ws", get(websocket))
        .route("/stats", get(stats))
        .with_state(state);
    let mut stop_signal = stop;
    let server = axum::serve(
        listener,
        app.into_make_service_with_connect_info::<SocketAddr>(),
    )
    .with_graceful_shutdown(async move { stopped(&mut stop_signal).await });
    let server = async { server.await };
    tokio::pin!(server);
    let result = tokio::select! {
        result = &mut server => result,
        () = encoder => server.await,
    };
    result.context("web server")
}

#[derive(Clone)]
struct AppState {
    refresh: Arc<Notify>,
    /// The newest message for the pages: a frame or a status line.
    encoded: Arc<watch::Sender<Option<Outgoing>>>,
    stop: watch::Receiver<bool>,
    /// The latest report a page sent about what it shows.
    page_stats: Arc<Mutex<Option<PageStats>>>,
}

/// A message ready to send to every page.
#[derive(Clone, Debug)]
enum Outgoing {
    Frame(Bytes),
    Status(String),
}

/// The JSON header in front of each JPEG.
#[derive(Serialize, Deserialize, Debug, PartialEq)]
pub struct FrameHeader {
    pub frame: u64,
    pub width: u32,
    pub height: u32,
    /// Capture, detection done and JPEG done, in ms since the Unix epoch on
    /// the robot's clock.
    pub captured_at_ms: u64,
    pub processed_at_ms: u64,
    pub encoded_at_ms: u64,
    /// Frames per second the eyes are processing.
    pub eyes_fps: f32,
    pub objects: Vec<Detection>,
}

/// What a page reports about itself every couple of seconds.
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
pub struct PageStats {
    /// Frames drawn per second.
    pub fps: f64,
    /// Capture to display, in milliseconds.
    pub latency_mean_ms: f64,
    pub latency_p95_ms: f64,
    /// Mean time spent in each step, in milliseconds.
    pub detect_ms: f64,
    pub encode_ms: f64,
    pub deliver_ms: f64,
    /// Round trip of the clock ping.
    pub rtt_ms: f64,
    /// Added by the server: who sent it and when.
    #[serde(default)]
    pub from: String,
    #[serde(default)]
    pub at_ms: u64,
}

async fn page() -> Html<&'static str> {
    Html(PAGE)
}

async fn stats(State(state): State<AppState>) -> Json<Option<PageStats>> {
    Json(state.page_stats.lock().expect("stats lock").clone())
}

async fn websocket(
    ws: WebSocketUpgrade,
    headers: HeaderMap,
    State(state): State<AppState>,
    axum::extract::ConnectInfo(peer): axum::extract::ConnectInfo<SocketAddr>,
) -> Response {
    // Browsers include Origin even for a loopback WebSocket. A page on a
    // different site should never be able to read the camera through it.
    if let Some(origin) = headers.get(header::ORIGIN) {
        let host = headers.get(header::HOST).and_then(|v| v.to_str().ok());
        let authority = origin.to_str().ok().and_then(|s| {
            s.strip_prefix("http://")
                .or_else(|| s.strip_prefix("https://"))
        });
        if authority.is_none() || authority != host {
            return StatusCode::FORBIDDEN.into_response();
        }
    }
    ws.on_upgrade(move |socket| async move {
        tracing::info!("{NAME}: page opened from {peer}");
        if let Err(e) = client_loop(socket, state, peer).await {
            tracing::debug!("{NAME}: page {peer}: {e}");
        }
        tracing::info!("{NAME}: page closed from {peer}");
    })
    .into_response()
}

/// Encodes each new frame as JPEG, but only while a page is watching.
async fn encode_loop(
    mut sight: SightReceiver,
    encoded: Arc<watch::Sender<Option<Outgoing>>>,
    refresh: Arc<Notify>,
    quality: u8,
    mut stop: watch::Receiver<bool>,
) {
    sight.mark_changed();
    loop {
        tokio::select! {
            changed = sight.changed() => if changed.is_err() { break },
            () = refresh.notified() => if encoded.borrow().is_some() { continue },
            () = stopped(&mut stop) => break,
        }
        // Invalidate the cached picture while idle. Recheck after clearing so
        // a subscriber racing this transition always gets a fresh picture.
        if encoded.receiver_count() == 0 {
            encoded.send_replace(None);
            if encoded.receiver_count() == 0 {
                continue;
            }
        }
        let current = sight.borrow_and_update().clone();
        let message = match current {
            Sight::NoPicture(reason) => Outgoing::Status(reason),
            Sight::Frame(frame) => {
                match tokio::task::spawn_blocking(move || frame_message(&frame, quality)).await {
                    Ok(Ok(bytes)) => Outgoing::Frame(bytes),
                    Ok(Err(e)) => {
                        tracing::warn!("{NAME}: JPEG encoding failed: {e}");
                        continue;
                    }
                    Err(e) => {
                        tracing::warn!("{NAME}: JPEG encoder panicked: {e}");
                        continue;
                    }
                }
            }
        };
        encoded.send_replace(Some(message));
    }
}

/// Builds the binary message for one frame: header length, JSON header, JPEG.
fn frame_message(frame: &Frame, quality: u8) -> anyhow::Result<Bytes> {
    let width = u16::try_from(frame.width).context("frame too wide for JPEG")?;
    let height = u16::try_from(frame.height).context("frame too tall for JPEG")?;
    let mut jpeg = Vec::with_capacity(frame.rgb.len() / 8);
    jpeg_encoder::Encoder::new(&mut jpeg, quality).encode(
        &frame.rgb,
        width,
        height,
        jpeg_encoder::ColorType::Rgb,
    )?;
    let header = serde_json::to_vec(&FrameHeader {
        frame: frame.detections.frame,
        width: frame.width,
        height: frame.height,
        captured_at_ms: frame.detections.captured_at_ms,
        processed_at_ms: frame.processed_at_ms,
        encoded_at_ms: unix_ms(),
        eyes_fps: frame.fps,
        objects: frame.detections.objects.clone(),
    })?;
    let mut out = Vec::with_capacity(4 + header.len() + jpeg.len());
    out.extend_from_slice(&u32::try_from(header.len())?.to_le_bytes());
    out.extend_from_slice(&header);
    out.extend_from_slice(&jpeg);
    Ok(out.into())
}

/// Messages a page sends.
#[derive(Deserialize)]
#[serde(tag = "type", rename_all = "lowercase")]
enum FromPage {
    /// Clock ping: the page's time in ms since the Unix epoch.
    Ping {
        client_ms: f64,
    },
    /// A frame was drawn.
    Ack,
    Stats(PageStats),
}

async fn client_loop(
    mut socket: WebSocket,
    state: AppState,
    peer: SocketAddr,
) -> Result<(), axum::Error> {
    let mut frames = state.encoded.subscribe();
    state.refresh.notify_one();
    let mut stop = state.stop.clone();
    // Send whatever is current straight away.
    let mut pending = true;
    let mut in_flight = 0u32;
    let mut last_log = tokio::time::Instant::now() - LOG_PAGE_STATS_EVERY;
    loop {
        if pending && in_flight < MAX_IN_FLIGHT {
            pending = false;
            let message = frames.borrow_and_update().clone();
            match message {
                Some(Outgoing::Frame(bytes)) => {
                    socket.send(Message::Binary(bytes)).await?;
                    in_flight += 1;
                }
                Some(Outgoing::Status(text)) => {
                    let json = serde_json::json!({"type": "status", "message": text});
                    socket.send(Message::Text(json.to_string().into())).await?;
                }
                None => {}
            }
        }
        tokio::select! {
            changed = frames.changed(), if !pending => {
                if changed.is_err() { break; }
                pending = true;
            }
            () = stopped(&mut stop) => {
                let _ = socket.send(Message::Close(None)).await;
                break;
            }
            message = socket.recv() => {
                let text = match message {
                    Some(Ok(Message::Text(text))) => text,
                    Some(Ok(Message::Close(_))) | None => break,
                    Some(Ok(_)) => continue,
                    Some(Err(e)) => return Err(e),
                };
                match serde_json::from_str::<FromPage>(&text) {
                    Ok(FromPage::Ping { client_ms }) => {
                        let json = serde_json::json!({
                            "type": "pong", "client_ms": client_ms, "server_ms": unix_ms(),
                        });
                        socket.send(Message::Text(json.to_string().into())).await?;
                    }
                    Ok(FromPage::Ack) => in_flight = in_flight.saturating_sub(1),
                    Ok(FromPage::Stats(mut report)) => {
                        report.from = peer.to_string();
                        report.at_ms = unix_ms();
                        if last_log.elapsed() >= LOG_PAGE_STATS_EVERY {
                            last_log = tokio::time::Instant::now();
                            tracing::info!(
                                "{NAME}: page at {peer} shows {:.1} fps, capture to display {:.0} ms (p95 {:.0} ms)",
                                report.fps, report.latency_mean_ms, report.latency_p95_ms
                            );
                        }
                        *state.page_stats.lock().expect("stats lock") = Some(report);
                    }
                    Err(e) => tracing::debug!("{NAME}: bad message from {peer}: {e}"),
                }
            }
        }
    }
    Ok(())
}

/// The address to type into a browser.
fn page_url(bound: SocketAddr) -> String {
    let ip = if bound.ip().is_unspecified() {
        lan_ip().unwrap_or(bound.ip())
    } else {
        bound.ip()
    };
    format!("http://{}/", SocketAddr::new(ip, bound.port()))
}

/// This machine's address on the local network: the source address the
/// kernel would pick for an outside destination. Connecting a UDP socket
/// sends no packets.
fn lan_ip() -> Option<IpAddr> {
    let socket = UdpSocket::bind("0.0.0.0:0").ok()?;
    socket.connect("192.0.2.1:9").ok()?;
    socket.local_addr().ok().map(|a| a.ip())
}

/// Waits until `stop` turns true (or its sender is gone).
async fn stopped(stop: &mut watch::Receiver<bool>) {
    let _ = stop.wait_for(|&s| s).await;
}

/// Dedicated loopback-only cards, independent of the diagnostic video server.
pub async fn monitor(bus: Bus, port: u16, display: kepler_core::Monitor) -> anyhow::Result<()> {
    let listener = TcpListener::bind((std::net::Ipv4Addr::LOCALHOST, port)).await?;
    serve_monitor(bus, listener, display).await
}

async fn serve_monitor(
    bus: Bus,
    listener: TcpListener,
    display: kepler_core::Monitor,
) -> anyhow::Result<()> {
    let host = listener.local_addr()?.to_string();
    tracing::info!("monitor at http://{host}");
    let app = Router::new().route(
            "/",
            get(move |headers: HeaderMap| async move {
                if headers.get(header::HOST).and_then(|v| v.to_str().ok()) != Some(host.as_str())
                    || headers
                        .get(header::ORIGIN)
                        .is_some_and(|origin| origin != format!("http://{host}").as_str())
                {
                    return StatusCode::FORBIDDEN.into_response();
                }
                let mut html = include_str!("monitor.html").to_owned();
                if let Some(card)=display.read(unix_ms()) {
                    let text=card.text.replace('&',"&amp;").replace('<',"&lt;").replace('>',"&gt;");
                    html.push_str(&format!("<main>{text}</main>"));
                    if let Some((x,y))=card.marker {
                        html.push_str(&format!(
                            r#"<figure aria-label="Estimated position in camera view"><i style="left:{}%;top:{}%"></i></figure>"#,
                            x*100.,y*100.
                        ));
                    }
                }
                html.push_str("</body></html>");
                ([(header::CACHE_CONTROL,"no-store"),(header::X_FRAME_OPTIONS,"DENY"),
                  (header::CONTENT_SECURITY_POLICY,"default-src 'none'; style-src 'unsafe-inline'")],
                  Html(html)).into_response()
            }),
        );
    tokio::select! {
        result=axum::serve(listener,app).into_future()=>result?,
        ()=bus.stopped()=>{}
    }
    Ok(())
}

#[tokio::test]
async fn cards_require_local_host_and_expire_without_serving_video() {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let display = kepler_core::Monitor::default();
    let task = tokio::spawn(serve_monitor(Bus::new(1), listener, display.clone()));
    let get = async |path: &str, host: &str| {
        let mut stream = tokio::net::TcpStream::connect(address).await.unwrap();
        stream
            .write_all(
                format!("GET {path} HTTP/1.1\r\nHost: {host}\r\nConnection: close\r\n\r\n")
                    .as_bytes(),
            )
            .await
            .unwrap();
        let mut text = String::new();
        stream.read_to_string(&mut text).await.unwrap();
        text
    };
    display.show("Printer help <script>".into(), Some((0.5, 0.2)), unix_ms());
    let host = address.to_string();
    let card = get("/", &host).await;
    assert!(card.contains("Printer help &lt;script&gt;") && card.contains("no-store"));
    assert!(card.contains("left:50%;top:20%"));
    assert!(
        get("/", "external.example")
            .await
            .starts_with("HTTP/1.1 403")
    );
    assert!(get("/ws", &host).await.starts_with("HTTP/1.1 404"));
    display.show("Gone".into(), None, 0);
    assert!(!get("/", &host).await.contains("Gone"));
    task.abort();
}
