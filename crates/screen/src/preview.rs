//! Operator-only, one client and one frame at a time.
use font8x8::{BASIC_FONTS, UnicodeFonts};
use kepler_core::{Frame, Sight, SightReceiver, unix_ms};
use std::{
    io::{Read, Write},
    net::TcpListener,
    path::PathBuf,
    time::{Duration, Instant},
};
const W: usize = 640;
const H: usize = 360;
const FOOT: usize = 80;
#[derive(Default)]
pub struct Overlay {
    pub owner: Option<[f32; 2]>,
    pub target: Option<[f32; 2]>,
    pub pose: Vec<[f32; 2]>,
    pub aim: Option<[f32; 2]>,
    pub status: String,
    pub scene: String,
}
struct Canvas(Vec<u8>);
impl Canvas {
    fn pixel(&mut self, x: usize, y: usize, color: [u8; 3]) {
        if x < W && y < H + FOOT {
            let i = (y * W + x) * 3;
            self.0[i..i + 3].copy_from_slice(&color);
        }
    }
    fn text(&mut self, x: usize, y: usize, line: &str, c: [u8; 3]) {
        for (i, ch) in line.chars().take((W - x) / 8).enumerate() {
            if let Some(g) = BASIC_FONTS.get(ch).or_else(|| BASIC_FONTS.get('?')) {
                for (row, bits) in g.into_iter().enumerate() {
                    for col in 0..8 {
                        self.pixel(
                            x + i * 8 + col,
                            y + row,
                            if bits & (1 << col) != 0 {
                                c
                            } else {
                                [9, 18, 31]
                            },
                        );
                    }
                }
            }
        }
    }
    fn dot(&mut self, p: [f32; 2], r: usize, c: [u8; 3]) {
        let x = (p[0].clamp(0., 1.) * W as f32) as usize;
        let y = (p[1].clamp(0., 1.) * H as f32) as usize;
        for i in 0..=r * 2 {
            self.pixel((x + i).saturating_sub(r), y, c);
            self.pixel(x, (y + i).saturating_sub(r), c);
        }
    }
    fn render(&mut self, f: &Frame, info: Overlay) {
        let (w, h) = (f.width as usize, f.height as usize);
        for y in 0..H {
            for x in 0..W {
                let i = 3 * ((y * h / H) * w + x * w / W);
                self.pixel(x, y, [f.rgb[i], f.rgb[i + 1], f.rgb[i + 2]]);
            }
        }
        for d in f.detections.objects.iter().take(64) {
            let b = d.bbox;
            let sx = |x: f32| ((x / w as f32).clamp(0., 1.) * W as f32) as usize;
            let sy = |y: f32| ((y / h as f32).clamp(0., 1.) * H as f32) as usize;
            let (x, y, a, z) = (sx(b.x0), sy(b.y0), sx(b.x1), sy(b.y1));
            let c = [69, 228, 176];
            for u in x..a {
                self.pixel(u, y, c);
                self.pixel(u, z, c);
            }
            for v in y..z {
                self.pixel(x, v, c);
                self.pixel(a, v, c);
            }
            let m = d
                .distance_mm
                .map_or("?".into(), |mm| format!("{:.2}m", mm as f32 / 1000.));
            self.text(
                x.min(W - 120),
                y.saturating_sub(9),
                &format!("{} {}", d.label, m),
                c,
            );
        }
        for p in info.pose {
            self.dot(p, 2, [255, 255, 255]);
        }
        if let Some(p) = info.target {
            self.dot(p, 10, [255, 220, 10]);
        }
        if let Some(p) = info.owner {
            self.dot(p, 6, [40, 150, 255]);
        }
        if let Some(p) = info.aim {
            self.dot(p, 6, [255, 42, 66]);
        }
        self.text(
            5,
            H + 5,
            "Yellow target | Blue owner match | White pose | Red estimated aim",
            [210, 225, 250],
        );
        self.text(5, H + 18, &info.status, [118, 241, 213]);
        for (i, row) in info
            .scene
            .chars()
            .take(312)
            .collect::<Vec<_>>()
            .chunks(78)
            .enumerate()
        {
            self.text(
                5,
                H + 31 + i * 12,
                &row.iter().collect::<String>(),
                [229, 231, 236],
            );
        }
    }
}
fn allowed(header: &str, token: &str) -> bool {
    header.starts_with(&format!("GET /{token} HTTP/1.1\r\n"))
        && header
            .lines()
            .any(|s| s.eq_ignore_ascii_case("Host: 127.0.0.1:8765"))
        && !header.lines().any(|s| {
            s.to_ascii_lowercase()
                .starts_with("sec-fetch-site: cross-site")
        })
}
fn send(stream: &mut impl Write, picture: &Canvas) -> anyhow::Result<()> {
    let mut jpeg = Vec::new();
    jpeg_encoder::Encoder::new(&mut jpeg, 68).encode(
        &picture.0,
        W as u16,
        (H + FOOT) as u16,
        jpeg_encoder::ColorType::Rgb,
    )?;
    write!(
        stream,
        "--frame\r\nContent-Type: image/jpeg\r\nContent-Length: {}\r\n\r\n",
        jpeg.len()
    )?;
    stream.write_all(&jpeg)?;
    stream.write_all(b"\r\n")?;
    Ok(())
}
pub fn start(
    path: PathBuf,
    sight: SightReceiver,
    overlay: impl Fn(&Frame) -> Option<Overlay> + Send + 'static,
    stopped: impl Fn() -> bool + Send + 'static,
) -> std::io::Result<()> {
    std::thread::Builder::new().name("operator-view".into()).spawn(move||{
    let token=||std::fs::read_to_string(&path).ok().filter(|s|s.len()==32 && s.bytes().all(|b|b.is_ascii_hexdigit()));
    while !stopped(){
       std::thread::sleep(Duration::from_millis(200));
       let Some(id)=token() else{continue};
       let Ok(socket)=TcpListener::bind("127.0.0.1:8765") else{continue};
       if socket.set_nonblocking(true).is_err(){continue}
       while !stopped() && token().as_ref()==Some(&id){
         let Ok((mut stream,_))=socket.accept() else{std::thread::sleep(Duration::from_millis(100));continue};
         let timeout=Some(Duration::from_millis(500));
         if stream.set_read_timeout(timeout).is_err() || stream.set_write_timeout(timeout).is_err(){continue}
         let mut buf=[0;4096];
         let Ok(size)=stream.read(&mut buf) else{continue};
         if !allowed(std::str::from_utf8(&buf[..size]).unwrap_or(""),&id){continue}
         if stream.write_all(b"HTTP/1.1 200 OK\r\nContent-Type: multipart/x-mixed-replace; boundary=frame\r\nCache-Control: no-store, private\r\nReferrer-Policy: no-referrer\r\nCross-Origin-Resource-Policy: same-origin\r\nConnection: close\r\n\r\n").is_err(){continue}
         while !stopped() && token().as_ref()==Some(&id){
           let start=Instant::now();
           let mut canvas=Canvas(vec![0;W*(H+FOOT)*3]);
           let frame=sight.borrow().clone();
           if let Sight::Frame(f)=frame && sight.has_changed().is_ok()
             && (1..=8192).contains(&f.width) && (1..=8192).contains(&f.height)
             && f.rgb.len()==f.width as usize*f.height as usize*3
             && matches!(unix_ms().checked_sub(f.detections.captured_at_ms),Some(0..=499))
             && let Some(data)=overlay(&f){canvas.render(&f,data);}
           else{canvas.text(15,H/2,"Paused - private or stale",[255;3]);}
           if send(&mut stream,&canvas).is_err(){break}
           std::thread::sleep(Duration::from_millis(160).saturating_sub(start.elapsed()));
         }
       }
    }
 })?;
    Ok(())
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn viewer_requires_local_origin_and_per_run_token() {
        let h = "GET /xyz HTTP/1.1\r\nHost: 127.0.0.1:8765\r\n";
        assert!(allowed(h, "xyz"));
        assert!(!allowed(h, "old"));
        assert!(!allowed(&h.replace("127.0.0.1", "elsewhere"), "xyz"));
        assert!(!allowed(
            &format!("{h}Sec-Fetch-Site: cross-site\r\n"),
            "xyz"
        ));
        let mut bytes = Vec::new();
        send(&mut bytes, &Canvas(vec![0; W * (H + FOOT) * 3])).unwrap();
        assert!(bytes.windows(2).any(|s| s == [255, 216]));
    }
}
