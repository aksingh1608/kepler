//! A single, identified USB-UART controller. No port enumeration.
use anyhow::{Result, bail, ensure};
use std::time::{Duration, Instant};

#[cfg(feature = "serial")]
mod serial;
#[cfg(feature = "serial")]
pub use serial::connect;
pub mod calibration;
#[cfg(test)]
#[path = "../../../firmware/laser/src/gate.rs"]
mod gate;
pub mod safety;

/// Manual emission has no production safety monitor. Respect the operator's
/// disabled setting even outside the companion. This never restricts OFF.
pub fn require_enabled(config: &kepler_core::LaserConfig) -> Result<()> {
    ensure!(config.enabled, "laser disabled");
    Ok(())
}

/// Only protocol tokens. Device::pulse owns ON, renewal and OFF.
pub fn check_physical_command(command: &str) -> Result<()> {
    ensure!(
        matches!(command, "ID" | "OFF" | "STATUS" | "ON"),
        "invalid controller command"
    );
    Ok(())
}

pub const ID: &str = "KEPLER-LASER 1";
pub trait Wire: Send {
    fn exchange(&mut self, command: &str) -> Result<String>;
}

impl Wire for Box<dyn Wire> {
    fn exchange(&mut self, cmd: &str) -> Result<String> {
        (**self).exchange(cmd)
    }
}

pub struct Device<W: Wire> {
    wire: W,
    possible: bool,
    failed: bool,
}

impl<W: Wire> Device<W> {
    pub fn identify(mut wire: W) -> Result<Self> {
        ensure!(wire.exchange("ID")? == ID, "wrong laser identity");
        Ok(Self {
            wire,
            possible: false,
            failed: false,
        })
    }

    pub fn status(&mut self) -> Result<bool> {
        match self.wire.exchange("STATUS").as_deref() {
            Ok("ON") => {
                self.possible = true;
                Ok(true)
            }
            Ok("OFF") => Ok(false),
            _ => {
                self.failed = true;
                let _ = self.off();
                bail!("laser status unavailable")
            }
        }
    }

    pub fn faulted(&self) -> bool {
        self.failed
    }

    pub fn off(&mut self) -> Result<()> {
        for _ in 0..2 {
            if matches!(self.wire.exchange("OFF").as_deref(), Ok("OK"))
                && matches!(self.wire.exchange("STATUS").as_deref(), Ok("OFF"))
            {
                self.possible = false;
                return Ok(());
            }
            self.failed = true;
        }
        self.possible = true;
        bail!("Laser OFF unconfirmed. Disconnect the ESP32 USB power.")
    }

    /// The caller supplies a continuously rechecked local interlock. Never
    /// start another pulse after a failed transaction on this connection.
    pub fn pulse(
        &mut self,
        duration: Duration,
        mut safe: impl FnMut() -> bool,
        started: impl FnOnce(),
    ) -> Result<()> {
        ensure!(
            !self.failed && !duration.is_zero() && duration <= Duration::from_secs(10),
            "invalid or inhibited laser pulse"
        );
        self.off()?;
        ensure!(!self.failed, "unreliable laser connection");
        let start = Instant::now();
        let mut next = start;
        let mut previous = start;
        let mut on_sent = false;
        let mut ack = Some(started);
        // The device can outlive a worker/callback panic. Attempt OFF before
        // unwinding out of pulse, even if its owner keeps the connection.
        let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            while start.elapsed() < duration {
                ensure!(safe(), "laser interlock opened");
                ensure!(start.elapsed() < duration, "laser deadline elapsed");
                // Do not resume a pulse after the controller could have
                // gone dark while the host was suspended or blocked.
                ensure!(
                    previous.elapsed() < Duration::from_millis(250),
                    "laser monitor stalled"
                );
                previous = Instant::now();
                if Instant::now() >= next {
                    self.possible = true;
                    on_sent = true;
                    next = Instant::now() + Duration::from_secs(1);
                    if !matches!(self.wire.exchange("ON").as_deref(), Ok("OK")) {
                        self.failed = true;
                        bail!("laser ON unconfirmed")
                    }
                    ensure!(
                        safe()
                            && start.elapsed() < duration
                            && previous.elapsed() < Duration::from_millis(250),
                        "laser cancelled"
                    );
                    if !self.status()? {
                        self.failed = true;
                        bail!("laser ON readback disagrees")
                    }
                    ensure!(
                        safe()
                            && start.elapsed() < duration
                            && previous.elapsed() < Duration::from_millis(250),
                        "laser cancelled"
                    );
                    if let Some(ack) = ack.take() {
                        ack();
                    }
                }
                std::thread::sleep(
                    Duration::from_millis(5).min(duration.saturating_sub(start.elapsed())),
                );
            }
            ensure!(ack.is_none(), "laser never started");
            Ok(())
        }));
        let off = self.off();
        let result = result.unwrap_or_else(|payload| {
            self.failed = true;
            std::panic::resume_unwind(payload)
        });
        if on_sent {
            use std::io::Write;
            let _ = writeln!(
                std::io::stdout(),
                "LASER interval_ms={} off={} acknowledged={}",
                start.elapsed().as_millis(),
                off.is_ok(),
                ack.is_none()
            );
        }
        off?;
        result?;
        ensure!(
            !self.failed,
            "laser link fault, controller reported OFF on retry"
        );
        Ok(())
    }
}
impl<W: Wire> Drop for Device<W> {
    fn drop(&mut self) {
        if self.possible
            && let Err(e) = self.off()
        {
            use std::io::Write;
            let _ = writeln!(std::io::stderr(), "{e}");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gate::Gate;
    use std::sync::{Arc, Mutex};

    fn send(g: &mut Gate, command: &str, t: u64) -> &'static str {
        command
            .bytes()
            .chain(std::iter::once(b'\n'))
            .find_map(|b| g.feed(b, t))
            .unwrap()
    }
    #[test]
    fn firmware_boot_and_watchdog() {
        let mut g = Gate::default();
        assert_eq!(send(&mut g, "STATUS", 0), "OFF");
        assert_eq!(send(&mut g, "ID\r", 1), ID);
        assert_eq!(send(&mut g, "ON", 2), "OK");
        assert_eq!(send(&mut g, "STATUS", 3001), "ON");
        g.feed(b'O', 3002);
        assert!(!g.on());
        assert_eq!(send(&mut g, "N", 3005), "OK");
        assert_eq!(send(&mut g, "OFF", 3006), "OK");
        assert!(!g.on());
    }
    #[test]
    fn hard_limit_cannot_be_extended_with_keepalives() {
        let mut g = Gate::default();
        for t in (0..12000).step_by(500) {
            assert_eq!(send(&mut g, "ON", t), "OK")
        }
        assert_eq!(send(&mut g, "ON", 12000), "ERR");
        assert!(!g.on());
        send(&mut g, "OFF", 12200);
        send(&mut g, "ID", 13000);
        assert_eq!(send(&mut g, "ON", 13999), "ERR");
        assert_eq!(send(&mut g, "ON", 14000), "OK");
    }
    #[test]
    fn bad_or_oversize_input_trips_and_discards_tail() {
        for bad in ["", "on", "ON ", "O\rN", "123456789ON", "INVALID", "ON\0"] {
            let mut g = Gate::default();
            send(&mut g, "ON", 0);
            assert_eq!(send(&mut g, bad, 2), "ERR");
            assert!(!g.on());
        }
    }

    #[test]
    fn firmware_discards_partial_expired_and_malformed_commands() {
        for (start, finish) in [(1, 101), (2999, 3000), (500, 499)] {
            let mut gate = Gate::default();
            assert_eq!(send(&mut gate, "ON", 0), "OK");
            gate.feed(b'O', start);
            gate.tick(finish);
            assert!(!gate.on());
            assert_eq!(send(&mut gate, "N", finish), "ERR");
            assert!(!gate.on());
        }
        let mut g = Gate::default();
        send(&mut g, "ON", 0);
        g.feed(b'X', 1);
        assert!(!g.on());
        assert_eq!(send(&mut g, "ON", 2), "ERR");
        assert_eq!(send(&mut g, "STATUS", 3), "OFF");
    }

    #[derive(Default)]
    struct Mock {
        gate: Gate,
        history: Vec<String>,
        lose: Option<&'static str>,
    }
    #[derive(Clone, Default)]
    struct Shared(Arc<Mutex<Mock>>);
    impl Wire for Shared {
        fn exchange(&mut self, cmd: &str) -> Result<String> {
            let mut m = self.0.lock().unwrap();
            m.history.push(cmd.to_string());
            let s = send(&mut m.gate, cmd, 0);
            if m.lose == Some(cmd) {
                bail!("mock timeout")
            }
            Ok(s.into())
        }
    }
    #[test]
    fn only_exact_protocol_tokens_are_allowed() {
        let c = kepler_core::LaserConfig {
            enabled: true,
            device: "/dev/serial/by-id/fake".into(),
            ..Default::default()
        };
        assert!(require_enabled(&c).is_ok());
        for command in ["on", "ID\nON", "OFF\r\nON", "STATUS ", ""] {
            assert!(check_physical_command(command).is_err());
        }
        for command in ["ON", "OFF", "STATUS", "ID"] {
            check_physical_command(command).unwrap();
        }
    }
    #[test]
    fn disabled_policy_rejects_manual_emission_without_blocking_off() {
        assert!(require_enabled(&kepler_core::LaserConfig::default()).is_err());
        let w = Shared::default();
        send(&mut w.0.lock().unwrap().gate, "ON", 0);
        let mut d = Device::identify(w.clone()).unwrap();
        assert!(d.status().unwrap());
        drop(d);
        assert!(!w.0.lock().unwrap().gate.on());
    }
    #[test]
    fn wrong_id_never_sends_power_command() {
        struct Other;
        impl Wire for Other {
            fn exchange(&mut self, c: &str) -> Result<String> {
                assert_eq!(c, "ID");
                Ok("KEPLER-LASER 2".into())
            }
        }
        assert!(Device::identify(Other).is_err());
    }
    #[test]
    fn lost_on_ack_forces_off_and_latches_error() {
        let w = Shared::default();
        let mut d = Device::identify(w.clone()).unwrap();
        w.0.lock().unwrap().lose = Some("ON");
        assert!(
            d.pulse(Duration::from_secs(1), || true, || panic!())
                .is_err()
        );
        assert!(!w.0.lock().unwrap().gate.on());
        assert!(
            d.pulse(Duration::from_secs(1), || true, || panic!())
                .is_err()
        );
    }
    #[test]
    fn cancellation_and_bench_limits() {
        let w = Shared::default();
        let mut d = Device::identify(w.clone()).unwrap();
        for duration in [Duration::ZERO, Duration::from_secs(11)] {
            assert!(d.pulse(duration, || true, || panic!()).is_err())
        }
        assert!(
            d.pulse(Duration::from_secs(1), || false, || panic!())
                .is_err()
        );
        assert!(!w.0.lock().unwrap().history.iter().any(|cmd| cmd == "ON"));
        let safe = std::cell::Cell::new(true);
        assert!(
            d.pulse(Duration::from_secs(1), || safe.get(), || safe.set(false))
                .is_err()
        );
        assert!(!w.0.lock().unwrap().gate.on());
    }

    #[test]
    fn delayed_interlock_cannot_start_after_deadline() {
        let w = Shared::default();
        let mut d = Device::identify(w.clone()).unwrap();
        assert!(
            d.pulse(
                Duration::from_millis(2),
                || {
                    std::thread::sleep(Duration::from_millis(5));
                    true
                },
                || panic!()
            )
            .is_err()
        );
        assert!(!w.0.lock().unwrap().history.iter().any(|s| s == "ON"));
    }

    #[test]
    fn stalled_monitor_cannot_resume_and_send_on() {
        let w = Shared::default();
        let mut d = Device::identify(w.clone()).unwrap();
        let result = d.pulse(
            Duration::from_secs(1),
            || {
                std::thread::sleep(Duration::from_millis(260));
                true
            },
            || panic!(),
        );
        assert!(result.is_err());
        assert!(!w.0.lock().unwrap().history.iter().any(|cmd| cmd == "ON"));
    }

    #[test]
    fn panic_while_borrowed_forces_off_and_inhibits_restart() {
        let w = Shared::default();
        let mut d = Device::identify(w.clone()).unwrap();
        assert!(
            std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                let _ = d.pulse(Duration::from_secs(1), || true, || panic!("worker lost"));
            }))
            .is_err()
        );
        assert!(!w.0.lock().unwrap().gate.on());
        assert!(d.faulted());
        assert!(
            d.pulse(Duration::from_secs(1), || true, || panic!())
                .is_err()
        );
    }

    #[test]
    fn missing_off_evidence_inhibits_even_after_recovery() {
        for cmd in ["OFF", "STATUS"] {
            let w = Shared::default();
            let mut d = Device::identify(w.clone()).unwrap();
            let r = d.pulse(
                Duration::from_millis(20),
                || true,
                || w.0.lock().unwrap().lose = Some(cmd),
            );
            assert!(r.unwrap_err().to_string().contains("Disconnect"));
            assert!(d.possible && d.faulted());
            w.0.lock().unwrap().lose = None;
            d.off().unwrap();
            assert!(!d.possible && d.faulted());
            assert!(
                d.pulse(Duration::from_secs(1), || true, || panic!())
                    .is_err()
            );
        }
    }

    #[test]
    fn false_on_readback_never_announces_start() {
        struct StuckOff;
        impl Wire for StuckOff {
            fn exchange(&mut self, c: &str) -> Result<String> {
                Ok(match c {
                    "ID" => ID,
                    "STATUS" => "OFF",
                    _ => "OK",
                }
                .into())
            }
        }
        let mut d = Device::identify(StuckOff).unwrap();
        assert!(
            d.pulse(Duration::from_secs(1), || true, || panic!())
                .is_err()
        );
        assert!(d.faulted());
    }

    fn image(t: u64) -> kepler_core::Frame {
        kepler_core::Frame {
            width: 100,
            height: 100,
            rgb: vec![0; 30_000],
            detections: kepler_core::Detections {
                frame: t,
                captured_at_ms: t,
                objects: vec![],
            },
            calibration_depth: Some(vec![1000; 625]),
            centre_mm: Some(1000),
            processed_at_ms: t,
            fps: 28.,
            intrinsics: None,
        }
    }
    #[test]
    fn beam_path_keeps_away_from_animals() {
        use kepler_core::{BoundingBox, Calibration, Detection};
        let cal = Calibration {
            width: 100,
            height: 100,
            near_mm: 700,
            far_mm: 1300,
            x: [0., 0.05],
            y: [0.; 2],
        };
        let mut f = image(50);
        assert!(safety::animals_clear(&f, cal, 549) && safety::clear(&f, 549));
        for now in [49, 550] {
            assert!(!safety::animals_clear(&f, cal, now) && !safety::clear(&f, now));
        }
        let mut object = |label: &str, x0: f32, x1: f32| {
            f.detections.objects = vec![Detection {
                label: label.into(),
                confidence: 0.4,
                distance_mm: None,
                bbox: BoundingBox {
                    x0,
                    x1,
                    y0: 20.,
                    y1: 90.,
                },
            }];
            (safety::animals_clear(&f, cal, 50), safety::clear(&f, 50))
        };
        assert_eq!(object("cup", 40., 60.), (true, true));
        // People are judged by `eyes_clear`. Calibration still wants nobody.
        assert_eq!(object("Person", 45., 55.), (true, false));
        for label in ["cat", "dog"] {
            // On the target, beside it, and beside the beam near the emitter.
            for (a, b) in [(45., 55.), (20., 41.), (78., 95.)] {
                assert_eq!(object(label, a, b), (false, false), "{label} {a}");
            }
            assert_eq!(object(label, 5., 39.), (true, false));
            assert_eq!(object(label, 81., 95.), (true, false));
        }
        for label in ["horse", "unknown", ""] {
            assert_eq!(object(label, 1., 5.), (false, false));
        }
        assert_eq!(object("person", f32::NAN, 5.), (false, false));
        assert_eq!(object("cup", f32::NAN, 5.), (false, false));
    }
    #[test]
    fn distance_survives_holes_in_the_depth_picture() {
        let mut f = image(1);
        assert_eq!(safety::depth_near(&f, 50., 50.), Some(1000));
        let grid = f.calibration_depth.as_mut().unwrap();
        for y in 10..15 {
            for x in 10..15 {
                grid[y * 25 + x] = 0;
            }
        }
        assert_eq!(safety::depth_near(&f, 50., 50.), Some(1000));
        assert_eq!(safety::depth_near(&f, 100., 50.), None);
        f.calibration_depth.as_mut().unwrap().fill(0);
        assert_eq!(safety::depth_near(&f, 50., 50.), None);
    }
}
