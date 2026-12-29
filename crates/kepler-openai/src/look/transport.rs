//! One measured HTTP/1 exchange. Hyper still handles framing, status and
//! bounded body reads. Dropping this future also drops the connection driver.
use crate::Client;
use anyhow::{Context as _, Result, ensure};
use http_body_util::{BodyExt, Full, Limited};
use hyper::{
    Request, Uri,
    body::Bytes,
    client::conn::http1,
    rt::{Read, ReadBufCursor, Write},
};
use std::{
    io,
    pin::Pin,
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    },
    task::{Context, Poll},
    time::{Duration, Instant},
};
use tower_service::Service;

#[derive(Clone, Default)]
pub struct Uploads(Arc<AtomicUsize>);

impl Uploads {
    pub fn active(&self) -> bool {
        self.0.load(Ordering::Relaxed) != 0
    }
    fn begin(&self) -> Pending<'_> {
        self.0.fetch_add(1, Ordering::Relaxed);
        Pending(self)
    }
}
struct Pending<'a>(&'a Uploads);
impl Drop for Pending<'_> {
    fn drop(&mut self) {
        self.0.0.fetch_sub(1, Ordering::Relaxed);
    }
}

#[derive(Default)]
pub(super) struct Attempt {
    clock: Clock,
    status: Option<u16>,
}

#[derive(Default)]
struct Clock {
    start: Option<Instant>,
    connected: Option<Instant>,
    flushed: Option<Instant>,
    first: Option<Instant>,
    written: usize,
}

impl Attempt {
    fn cheap_retry(&self) -> bool {
        self.clock
            .start
            .is_some_and(|t| t.elapsed() < Duration::from_secs(2))
            && (self.clock.written == 0 || matches!(self.status, Some(502..=504)))
    }

    pub(super) fn fields(&self) -> String {
        let c = &self.clock;
        let delta = |a: Option<Instant>, b: Option<Instant>| {
            a.zip(b).map_or_else(
                || "unknown".into(),
                |(a, b)| b.saturating_duration_since(a).as_millis().to_string(),
            )
        };
        let stage = if c.connected.is_none() {
            "connect"
        } else if self.status.is_some() {
            "response"
        } else if c.first.is_some() {
            "headers"
        } else if c.flushed.is_some() {
            "wait"
        } else {
            "upload"
        };
        format!(
            "stage={stage} connect_ms={} upload_ms={} ttfb_ms={} wait_ms={} http_status={} written_bytes={}",
            delta(c.start, c.connected),
            delta(c.connected, c.flushed),
            delta(c.start, c.first),
            delta(c.flushed, c.first),
            self.status
                .map_or_else(|| "unknown".into(), |s| s.to_string()),
            c.written
        )
    }
}

// Observe the first decrypted byte, not the end of response headers.
// Upload ends at the local TLS flush, not a remote acknowledgement.
struct Measured<'a, T> {
    io: T,
    clock: &'a mut Clock,
    body_size: usize,
}
impl<T: Read + Unpin> Read for Measured<'_, T> {
    fn poll_read(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        mut buf: ReadBufCursor<'_>,
    ) -> Poll<io::Result<()>> {
        let mut bytes = [0u8; 4096];
        let len = buf.remaining().min(bytes.len());
        let mut tmp = hyper::rt::ReadBuf::new(&mut bytes[..len]);
        let result = Pin::new(&mut self.io).poll_read(cx, tmp.unfilled());
        if !tmp.filled().is_empty() {
            buf.put_slice(tmp.filled());
            self.clock.first.get_or_insert_with(Instant::now);
        }
        result
    }
}
impl<T: Write + Unpin> Write for Measured<'_, T> {
    fn poll_write(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &[u8],
    ) -> Poll<io::Result<usize>> {
        let result = Pin::new(&mut self.io).poll_write(cx, buf);
        if let Poll::Ready(Ok(n)) = result {
            self.clock.written += n;
            self.clock.flushed = None;
        }
        result
    }
    fn poll_flush(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        let result = Pin::new(&mut self.io).poll_flush(cx);
        if matches!(result, Poll::Ready(Ok(()))) && self.clock.written >= self.body_size {
            self.clock.flushed.get_or_insert_with(Instant::now);
        }
        result
    }
    fn poll_shutdown(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.io).poll_shutdown(cx)
    }
}

impl Client {
    pub fn picture_uploads(&self) -> Uploads {
        self.uploads.clone()
    }

    pub(super) async fn exchange(&self, body: Bytes, attempt: &mut Attempt) -> Result<Bytes> {
        let uri: Uri = format!("{}/responses", self.base).parse()?;
        #[allow(deprecated)]
        let tls = hyper_rustls::HttpsConnectorBuilder::new()
            .with_provider_and_webpki_roots(rustls::crypto::ring::default_provider())?;
        #[cfg(not(test))]
        let tls = tls.https_only();
        #[cfg(test)]
        let tls = tls.https_or_http();
        let mut connector = tls.enable_http1().build();
        let req = Request::post(uri.path())
            .header("host", uri.authority().context("missing host")?.as_str())
            .header("authorization", self.authorization.clone())
            .header("content-type", "application/json")
            .body(Full::new(body.clone()))?;
        attempt.clock.start = Some(Instant::now());
        let io = tokio::time::timeout(Duration::from_secs(4), connector.call(uri))
            .await?
            .map_err(|_| anyhow::anyhow!("picture connection failed"))?;
        attempt.clock.connected = Some(Instant::now());
        let (mut sender, driver) = http1::handshake(Measured {
            io,
            clock: &mut attempt.clock,
            body_size: body.len(),
        })
        .await?;
        let read = async {
            let priority = self.uploads.begin();
            let response = sender.send_request(req).await?;
            drop(priority);
            attempt.status = Some(response.status().as_u16());
            ensure!(response.status().is_success(), "picture HTTP error");
            let body = Limited::new(response.into_body(), 1024 * 1024)
                .collect()
                .await
                .map_err(|_| anyhow::anyhow!("invalid picture response"))?;
            Ok(body.to_bytes())
        };
        tokio::pin!(read);
        tokio::select! {
            result=&mut read=>result,
            _=driver=>read.await,
        }
    }

    pub(super) async fn picture_post(
        &self,
        bytes: Vec<u8>,
        attempts: &mut Vec<Attempt>,
    ) -> Result<Bytes> {
        let body = Bytes::from(bytes);
        for n in 0..=1 {
            attempts.push(Attempt::default());
            let attempt = &mut attempts[n];
            let result = self.exchange(body.clone(), attempt).await;
            if n == 1 || result.is_ok() || !attempt.cheap_retry() {
                return result;
            }
            tokio::time::sleep(Duration::from_millis(150)).await;
        }
        unreachable!()
    }
}
