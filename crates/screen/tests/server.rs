//! Runs the web server on a free local port and talks to it like the page does.

use std::sync::Arc;
use std::time::Duration;

use futures_util::{SinkExt, StreamExt};
use kepler_core::{BoundingBox, Detection, Detections, Frame, Sight, SightSender, sight_channel};
use screen::FrameHeader;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::watch;
use tokio::task::JoinHandle;
use tokio::time::timeout;
use tokio_tungstenite::tungstenite::Message;

type Ws = tokio_tungstenite::WebSocketStream<tokio_tungstenite::MaybeTlsStream<TcpStream>>;

const WAIT: Duration = Duration::from_secs(5);

struct Server {
    address: std::net::SocketAddr,
    sight: SightSender,
    stop: watch::Sender<bool>,
    task: JoinHandle<anyhow::Result<()>>,
}

async fn start() -> Server {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let (sight, sight_rx) = sight_channel();
    let (stop, stop_rx) = watch::channel(false);
    let task = tokio::spawn(screen::serve(listener, sight_rx, 75, stop_rx));
    Server {
        address,
        sight,
        stop,
        task,
    }
}

async fn connect(server: &Server) -> Ws {
    let url = format!("ws://{}/ws", server.address);
    tokio_tungstenite::connect_async(url).await.unwrap().0
}

/// The next message that isn't a WebSocket ping or pong.
async fn next(ws: &mut Ws) -> Message {
    loop {
        let message = timeout(WAIT, ws.next())
            .await
            .expect("timed out")
            .expect("socket closed")
            .unwrap();
        if !matches!(message, Message::Ping(_) | Message::Pong(_)) {
            return message;
        }
    }
}

fn test_frame(frame: u64) -> Sight {
    let (width, height) = (64, 48);
    Sight::Frame(Arc::new(Frame {
        width,
        height,
        rgb: vec![128; (width * height * 3) as usize],
        detections: Detections {
            frame,
            captured_at_ms: 1_000,
            objects: vec![Detection {
                label: "cup".into(),
                confidence: 0.9,
                bbox: BoundingBox {
                    x0: 1.0,
                    y0: 2.0,
                    x1: 30.0,
                    y1: 40.0,
                },
                distance_mm: Some(812),
            }],
        },
        processed_at_ms: 1_030,
        fps: 29.0,
        calibration_depth: None,
        centre_mm: None,
        intrinsics: None,
    }))
}

/// Splits a frame message into its header and JPEG.
fn parse_frame(message: Message) -> (FrameHeader, Vec<u8>) {
    let Message::Binary(data) = message else {
        panic!("expected a frame, got {message:?}");
    };
    let len = u32::from_le_bytes(data[..4].try_into().unwrap()) as usize;
    let header = serde_json::from_slice(&data[4..4 + len]).unwrap();
    (header, data[4 + len..].to_vec())
}

async fn ack(ws: &mut Ws) {
    ws.send(Message::text(r#"{"type":"ack"}"#)).await.unwrap();
}

#[tokio::test]
async fn serves_the_page() {
    let server = start().await;
    let mut tcp = TcpStream::connect(server.address).await.unwrap();
    tcp.write_all(b"GET / HTTP/1.1\r\nHost: kepler\r\nConnection: close\r\n\r\n")
        .await
        .unwrap();
    let mut response = String::new();
    tcp.read_to_string(&mut response).await.unwrap();
    assert!(response.starts_with("HTTP/1.1 200"), "{response}");
    assert!(response.contains("text/html"));
    assert!(response.contains("<title>Kepler's eyes</title>"));
}

#[tokio::test]
async fn shows_a_placeholder_without_a_camera() {
    let server = start().await;
    server
        .sight
        .send_replace(Sight::NoPicture("camera disabled".into()));
    let mut ws = connect(&server).await;
    let Message::Text(text) = next(&mut ws).await else {
        panic!("expected a status message");
    };
    let status: serde_json::Value = serde_json::from_str(&text).unwrap();
    assert_eq!(status["type"], "status");
    assert_eq!(status["message"], "camera disabled");
}

#[tokio::test]
async fn sends_frames_with_detections_and_answers_pings() {
    let server = start().await;
    let mut ws = connect(&server).await;
    // The starting status comes first.
    assert!(matches!(next(&mut ws).await, Message::Text(_)));

    server.sight.send_replace(test_frame(7));
    let (header, jpeg) = parse_frame(next(&mut ws).await);
    assert_eq!(header.frame, 7);
    assert_eq!((header.width, header.height), (64, 48));
    assert_eq!(header.captured_at_ms, 1_000);
    assert!(header.encoded_at_ms >= header.processed_at_ms);
    assert_eq!(header.objects.len(), 1);
    assert_eq!(header.objects[0].label, "cup");
    assert_eq!(header.objects[0].distance_mm, Some(812));
    assert_eq!(&jpeg[..2], &[0xFF, 0xD8], "not a JPEG");

    ws.send(Message::text(r#"{"type":"ping","client_ms":123.5}"#))
        .await
        .unwrap();
    let Message::Text(text) = next(&mut ws).await else {
        panic!("expected a pong");
    };
    let pong: serde_json::Value = serde_json::from_str(&text).unwrap();
    assert_eq!(pong["type"], "pong");
    assert_eq!(pong["client_ms"], 123.5);
    assert!(pong["server_ms"].as_u64().unwrap() > 0);
}

#[tokio::test]
async fn slow_pages_get_at_most_two_frames_ahead() {
    let server = start().await;
    let mut ws = connect(&server).await;
    assert!(matches!(next(&mut ws).await, Message::Text(_)));

    for n in 1..=2 {
        server.sight.send_replace(test_frame(n));
        assert_eq!(parse_frame(next(&mut ws).await).0.frame, n);
    }
    // Two frames unacknowledged: newer frames are held back...
    for n in 3..=5 {
        server.sight.send_replace(test_frame(n));
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    assert!(
        timeout(Duration::from_millis(300), ws.next())
            .await
            .is_err(),
        "sent a third frame before any ack"
    );
    // ...and after an ack the page gets the newest one, not the backlog.
    ack(&mut ws).await;
    assert_eq!(parse_frame(next(&mut ws).await).0.frame, 5);
}

#[tokio::test]
async fn stops_cleanly_with_a_page_open() {
    let server = start().await;
    let mut ws = connect(&server).await;
    assert!(matches!(next(&mut ws).await, Message::Text(_)));
    server.stop.send_replace(true);
    assert!(matches!(next(&mut ws).await, Message::Close(_)));
    timeout(WAIT, server.task)
        .await
        .expect("server did not stop")
        .unwrap()
        .unwrap();
}

#[tokio::test]
async fn keeps_the_latest_page_report() {
    let server = start().await;
    let mut ws = connect(&server).await;
    assert!(matches!(next(&mut ws).await, Message::Text(_)));
    ws.send(Message::text(
        r#"{"type":"stats","fps":24.5,"latency_mean_ms":80,"latency_p95_ms":95,"detect_ms":35,"encode_ms":20,"deliver_ms":25,"rtt_ms":3}"#,
    ))
    .await
    .unwrap();
    // Round trip a ping so the report has been handled.
    ws.send(Message::text(r#"{"type":"ping","client_ms":1}"#))
        .await
        .unwrap();
    next(&mut ws).await;

    let mut tcp = TcpStream::connect(server.address).await.unwrap();
    tcp.write_all(b"GET /stats HTTP/1.1\r\nHost: kepler\r\nConnection: close\r\n\r\n")
        .await
        .unwrap();
    let mut response = String::new();
    tcp.read_to_string(&mut response).await.unwrap();
    let body = response.split("\r\n\r\n").nth(1).unwrap();
    let stats: serde_json::Value = serde_json::from_str(body).unwrap();
    assert_eq!(stats["fps"], 24.5);
    assert_eq!(stats["latency_p95_ms"], 95.0);
    assert!(stats["from"].as_str().unwrap().starts_with("127.0.0.1:"));
}

#[tokio::test]
async fn first_viewer_gets_the_current_picture_even_if_camera_is_idle() {
    let server = start().await;
    server.sight.send_replace(test_frame(42));
    tokio::time::sleep(Duration::from_millis(40)).await;
    let mut ws = connect(&server).await;
    assert_eq!(parse_frame(next(&mut ws).await).0.frame, 42);
}

#[tokio::test]
async fn camera_rejects_an_unrelated_browser_origin() {
    use tokio_tungstenite::tungstenite::{Error, client::IntoClientRequest};
    let server = start().await;
    let url = format!("ws://{}/ws", server.address);
    let mut request = url.into_client_request().unwrap();
    request
        .headers_mut()
        .insert("Origin", "https://example.org".parse().unwrap());
    assert!(
        matches!(tokio_tungstenite::connect_async(request.clone()).await,
        Err(Error::Http(response)) if response.status() == 403)
    );
    request.headers_mut().insert(
        "Origin",
        format!("http://{}", server.address).parse().unwrap(),
    );
    tokio_tungstenite::connect_async(request).await.unwrap();
}
