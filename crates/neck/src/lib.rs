//! Two direct-drive ST3215 axes. Only an explicit --room --follow opens the bus.
#[cfg(any(feature = "serial", test))]
mod sts;

#[cfg(any(feature = "serial", test))]
mod tracking;

#[cfg(feature = "serial")]
pub use tracking::{
    DEADBAND_DEG, FOLLOW_ACCEL, FOLLOW_SPEED, GAIN, Head, MAX_STEP_DEG, MIN_UPDATE, Report,
};

#[cfg(feature = "serial")]
pub use sts::{
    ACCEL_CAP, BadRead, Calibration, Feedback, Link, MAX_BAD_READS, MAX_ID, PAN, Progress,
    SETTLE_DEADLINE, SETTLE_MAX_ERROR, SPEED_CAP, STABLE_STEPS, Sample, Stable, Sts, Suspect,
    TEMP_MEDIAN_OF, TILT, Watch, hex, open, progress, settle_deadline,
};

pub use kepler_core::NeckConfig;

pub const NAME: &str = "neck";

#[cfg(feature = "serial")]
pub async fn run(bus: kepler_core::Bus, config: NeckConfig) -> anyhow::Result<()> {
    use std::time::Duration;

    config.validate()?;
    // Serial reads have an explicit timeout. Keep all transactions on one thread.
    tokio::task::spawn_blocking(move || {
        let port = open(&config.device)?;
        let mut head = Head::new(port, config)?;
        head.check_start()?;
        tracing::info!("ST3215 pair verified. Waiting for a fresh single-person target.");
        let mut cycles = 0u32;
        while !bus.is_stopped() {
            if head.armed() || bus.target().is_some() {
                let report = head.step(&bus, std::time::Instant::now())?;
                if cycles.is_multiple_of(50) {
                    tracing::debug!(pan=?report.feedback[0], tilt=?report.feedback[1], "neck feedback");
                }
                cycles = cycles.wrapping_add(1);
            }
            std::thread::sleep(Duration::from_millis(100));
        }
        head.release()
    })
    .await?
}

/// Soft limits of one neck axis from `[neck]`: the same `bounds()` the
/// follow code enforces. `None` when no `[neck]` calibration is configured.
pub fn soft_limits(neck: Option<&NeckConfig>, id: u8) -> anyhow::Result<Option<(u16, u16)>> {
    let Some(neck) = neck else {
        return Ok(None);
    };
    let axis = match id {
        1 => neck.pan,
        2 => neck.tilt,
        _ => anyhow::bail!("ID {id} is not a neck axis"),
    };
    Ok(Some(axis.bounds()?))
}

pub fn check_soft_limit(id: u8, target: u16, limits: Option<(u16, u16)>) -> anyhow::Result<()> {
    if let Some((lo, hi)) = limits {
        anyhow::ensure!(
            (lo..=hi).contains(&target),
            "ID {id}: target {target} outside soft limits {lo}..={hi} from [neck]"
        );
    }
    Ok(())
}

#[cfg(test)]
mod limit_tests {
    use super::*;
    use kepler_core::AxisConfig;

    fn neck(tilt: AxisConfig) -> NeckConfig {
        NeckConfig {
            device: "/dev/ttyACM0".into(),
            pan: AxisConfig {
                center: 2048,
                reversed: false,
                min_deg: -90,
                max_deg: 90,
            },
            tilt,
        }
    }

    #[test]
    fn pan_soft_limits_are_1024_to_3072() {
        let tilt = AxisConfig {
            center: 2048,
            reversed: false,
            min_deg: -5,
            max_deg: 5,
        };
        let n = neck(tilt);
        assert_eq!(soft_limits(Some(&n), 1).unwrap(), Some((1024, 3072)));
        assert_eq!(soft_limits(Some(&n), 2).unwrap(), Some((1992, 2104)));
        assert!(soft_limits(Some(&n), 3).is_err());
        assert_eq!(soft_limits(None, 1).unwrap(), None);
        let pan = soft_limits(Some(&n), 1).unwrap();
        for ok in [1024, 2048, 3072] {
            check_soft_limit(1, ok, pan).unwrap();
        }
        for bad in [1023, 3073, 0, 4095] {
            assert!(check_soft_limit(1, bad, pan).is_err());
        }
        check_soft_limit(1, 4000, None).unwrap();
    }
}
