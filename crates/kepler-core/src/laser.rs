use crate::{Error, NeckConfig};
use serde::Deserialize;

#[derive(Debug, Clone, Deserialize, PartialEq)]
#[serde(default, deny_unknown_fields)]
pub struct LaserConfig {
    pub enabled: bool,
    pub device: String,
    pub max_on_secs: u64,
    pub calibration: Option<Calibration>,
}
impl Default for LaserConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            device: String::new(),
            max_on_secs: 10,
            calibration: None,
        }
    }
}

/// Distances the pointer may aim at.
pub const AIM_MM: std::ops::RangeInclusive<u16> = 250..=10_000;

/// Normalised offset from frame centre = intercept + slope / distance in metres.
#[derive(Debug, Clone, Copy, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Calibration {
    pub width: u32,
    pub height: u32,
    pub near_mm: u16,
    pub far_mm: u16,
    pub x: [f32; 2],
    pub y: [f32; 2],
}
impl Calibration {
    pub fn aim(self, depth: u16) -> Option<[f32; 2]> {
        // The dot's offset is linear in 1/distance by geometry, so the fit
        // also holds outside the measured distances.
        if self.near_mm < 200
            || self.far_mm <= self.near_mm
            || !(AIM_MM).contains(&depth)
            || self.width == 0
            || self.height == 0
        {
            return None;
        }
        let uv = [self.x, self.y].map(|[a, b]| 0.5 + a + b * 1000. / depth as f32);
        uv.iter().all(|v| (0.25..=0.75).contains(v)).then_some(uv)
    }
}

pub fn by_id(device: &str) -> bool {
    device.strip_prefix("/dev/serial/by-id/").is_some_and(|id| {
        !id.is_empty()
            && id != "."
            && id != ".."
            && !id.contains('/')
            && !id.chars().any(char::is_control)
    })
}

impl LaserConfig {
    pub fn validate(&self, neck: Option<&NeckConfig>) -> Result<(), Error> {
        if !(1..=10).contains(&self.max_on_secs) {
            return Err(Error::InvalidConfig("laser.max_on_secs must be 1..10"));
        }
        if (self.enabled || !self.device.is_empty())
            && (!by_id(&self.device) || neck.is_some_and(|n| n.device == self.device))
        {
            return Err(Error::InvalidConfig(
                "laser.device must be a distinct /dev/serial/by-id/ path",
            ));
        }
        if let Some(c) = self.calibration
            && (c.aim(c.near_mm).is_none() || c.aim(c.far_mm).is_none())
        {
            return Err(Error::InvalidConfig("invalid laser calibration"));
        }
        Ok(())
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn disabled_and_distinct_by_default() {
        let mut c = LaserConfig::default();
        assert!(!c.enabled);
        assert!(c.validate(None).is_ok());
        c.enabled = true;
        for path in [
            "",
            "/dev/ttyACM1",
            "/dev/serial/by-id/../ttyACM0",
            "/dev/serial/by-id/..",
        ] {
            c.device = path.into();
            assert!(c.validate(None).is_err());
        }
        c.device = "/dev/serial/by-id/usb-laser".into();
        assert!(c.validate(None).is_ok());
        c.max_on_secs = 11;
        assert!(c.validate(None).is_err());
    }
}

#[test]
fn registered_ports_reject_swaps_and_missing_ids() {
    let mut ids = crate::config::Devices::default();
    let neck = "/dev/serial/by-id/usb-1a86_USB_Single_Serial_A1-if00";
    let laser = "/dev/serial/by-id/usb-1a86_USB_Single_Serial_B2-if00";
    assert!(!ids.neck_matches(neck) && !ids.laser_matches(laser));
    ids.neck_serial = "A1".into();
    ids.laser_serial = "B2".into();
    assert!(ids.neck_matches(neck) && ids.laser_matches(laser));
    assert!(!ids.neck_matches(laser) && !ids.laser_matches(neck));
    ids.laser_serial = ids.neck_serial.clone();
    assert!(!ids.laser_matches(neck));
}
