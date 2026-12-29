use super::*;

/// Per-process restrictions. Never write these back to calibration.
pub struct CompanionRun {
    pub time: Option<Duration>,
    pub no_head: bool,
    pub vision: bool,
    pub local_only: bool,
    pub neck: NeckConfig,
}

impl CompanionRun {
    /// Apply the exact same privacy, capability and calibration checks during
    /// dry readiness and a supervised run. No persisted settings are modified.
    pub fn prepare_demo(config: &mut kepler_core::Config) -> Result<()> {
        config.validate()?;

        ensure!(
            config.live.watch != kepler_core::WatchMode::Always,
            "idle uploads disabled"
        );
        ensure!(
            config.live.owner_recognition && config.live.look && config.live.video,
            "integrated run needs opt-in for local recognition, live video and pictures"
        );
        ensure!(
            !config.live.delegate_model.trim().is_empty(),
            "Responses delegation missing"
        );
        let neck = config.neck.as_ref().context("missing neck calibration")?;
        ensure!(
            config.devices.neck_matches(&neck.device),
            "expected the registered neck adapter by ID"
        );
        ensure!(
            neck.pan.min_deg >= -90
                && neck.pan.max_deg <= 90
                && neck.tilt.min_deg >= -13
                && neck.tilt.max_deg <= 39,
            "outside reviewed mechanical envelope"
        );
        config.live.object_notes = true;
        config.live.barge_in = false;
        config.follow.multi_person = kepler_core::MultiPerson::KeepTarget;
        Ok(())
    }

    pub fn parse(mut args: impl Iterator<Item = String>, mut neck: NeckConfig) -> Result<Self> {
        const USAGE: &str = "usage: companion_test run [seconds] [--pan-deg 1..90 | --no-head]";
        ensure!(args.next().as_deref() == Some("run"), USAGE);
        let mut time = None;
        let mut no_head = false;
        let mut pan = None;
        let mut vision = false;
        let mut local_only = false;
        while let Some(arg) = args.next() {
            match arg.as_str() {
                "--vision-local" | "--vision-live" if !no_head && pan.is_none() => {
                    no_head = true;
                    vision = true;
                    local_only = arg == "--vision-local";
                }
                "--no-head" if !no_head && pan.is_none() => no_head = true,
                "--pan-deg" if !no_head && pan.is_none() => {
                    let degrees: i16 = args.next().context(USAGE)?.parse().context(USAGE)?;
                    ensure!((1..=90).contains(&degrees), USAGE);
                    pan = Some(degrees);
                }
                _ if time.is_none() => {
                    let secs: u64 = arg.parse().context(USAGE)?;
                    ensure!(secs > 0, USAGE);
                    time = Some(Duration::from_secs(secs));
                }
                _ => bail!(USAGE),
            }
        }
        let cap = pan.unwrap_or(90);
        neck.pan.min_deg = neck.pan.min_deg.max(-cap);
        neck.pan.max_deg = neck.pan.max_deg.min(cap);
        neck.validate()?;
        Ok(Self {
            time,
            no_head,
            vision,
            local_only,
            neck,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn demo_requires_real_opt_ins_and_registered_adapter() {
        let mut c = kepler_core::Config::load(
            std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("../../config/kepler.example.toml"),
        )
        .unwrap();
        c.neck = Some(super::super::tests::agent().neck);
        c.live.owner_recognition = true;
        c.live.video = true;
        c.live.look = true;
        assert!(CompanionRun::prepare_demo(&mut c).is_err());
        c.devices.neck_serial = "TEST123".into();
        c.neck.as_mut().unwrap().device =
            "/dev/serial/by-id/usb-1a86_USB_Single_Serial_TEST123-if00".into();
        let geometry = c.neck.clone();
        CompanionRun::prepare_demo(&mut c).unwrap();
        assert_eq!(geometry, c.neck);
        for case in 0..6 {
            let mut cfg = c.clone();
            match case {
                0 => cfg.live.owner_recognition = false,
                1 => cfg.live.video = false,
                2 => cfg.live.look = false,
                3 => cfg.laser.max_on_secs = 11,
                4 => cfg.live.delegate_model.clear(),
                _ => cfg.neck.as_mut().unwrap().tilt.max_deg = 40,
            }
            assert!(CompanionRun::prepare_demo(&mut cfg).is_err());
        }
    }
    #[test]
    fn run_cap_intersects_calibration_and_never_changes_tilt() {
        for mode in ["--vision-local", "--vision-live"] {
            let neck = super::super::tests::agent().neck;
            let run = CompanionRun::parse(
                ["run", "360", mode].map(String::from).into_iter(),
                neck.clone(),
            )
            .unwrap();
            assert!(run.no_head && run.vision);
            assert_eq!(run.local_only, mode == "--vision-local");
            for other in ["--no-head", "--pan-deg", "--full-test", "--vision-live"] {
                assert!(
                    CompanionRun::parse(
                        ["run", mode, other].map(String::from).into_iter(),
                        neck.clone()
                    )
                    .is_err()
                );
            }
        }
        let mut original = super::super::tests::agent().neck;
        original.pan.max_deg = 45;
        for (args, ends) in [
            ("run 60 --pan-deg 30", (-30, 30)),
            ("run --pan-deg 60", (-60, 45)),
            ("run", (-90, 45)),
        ] {
            let run =
                CompanionRun::parse(args.split_whitespace().map(String::from), original.clone())
                    .unwrap();
            assert_eq!((run.neck.pan.min_deg, run.neck.pan.max_deg), ends);
            assert_eq!(run.neck.tilt, original.tilt);
            assert!(!run.no_head);
        }
        for bad in [
            "run --pan-deg 0",
            "run --pan-deg -1",
            "run --pan-deg 91",
            "run --pan-deg",
            "run --pan-deg 30 --pan-deg 60",
            "run --no-head --pan-deg 30",
            "run --no-haed",
        ] {
            assert!(
                CompanionRun::parse(bad.split_whitespace().map(String::from), original.clone())
                    .is_err()
            );
        }
        let r = CompanionRun::parse(
            ["run", "--no-head", "90"].map(String::from).into_iter(),
            original,
        )
        .unwrap();
        assert!(r.no_head);
        assert_eq!(r.time, Some(Duration::from_secs(90)));
    }
}
