//! Single-turn direct-drive calibration. Positive pan is right, positive tilt is up.
use serde::Deserialize;

use crate::Error;

#[derive(Debug, Clone, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct NeckConfig {
    pub device: String,
    pub pan: AxisConfig,
    pub tilt: AxisConfig,
}

#[derive(Debug, Clone, Copy, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct AxisConfig {
    pub center: u16,
    /// True if positive motion decreases the encoder count.
    pub reversed: bool,
    pub min_deg: i16,
    pub max_deg: i16,
}

impl AxisConfig {
    /// Round toward the centre. Both ends must stay within one encoder turn.
    fn endpoint(self, degrees: i16) -> i32 {
        let delta = i32::from(degrees) * 4096 / 360;
        i32::from(self.center) + if self.reversed { -delta } else { delta }
    }

    pub fn bounds(self) -> Result<(u16, u16), Error> {
        let a = self.endpoint(self.min_deg);
        let b = self.endpoint(self.max_deg);
        if self.min_deg >= 0 || self.max_deg <= 0 || a.min(b) < 0 || a.max(b) > 4095 {
            return Err(Error::InvalidConfig(
                "neck travel must straddle zero without encoder wrap",
            ));
        }
        Ok((a.min(b) as u16, a.max(b) as u16))
    }
}

impl NeckConfig {
    pub fn validate(&self) -> Result<(), Error> {
        if !self.device.starts_with("/dev/") || self.device.len() <= 5 {
            return Err(Error::InvalidConfig(
                "neck.device must be a serial device under /dev/",
            ));
        }
        if self.pan.min_deg < -170
            || self.pan.max_deg > 170
            || self.tilt.min_deg < -35
            || self.tilt.max_deg > 50
        {
            return Err(Error::InvalidConfig(
                "pan must stay within ±170°, tilt within -35° to +50°",
            ));
        }
        self.pan.bounds()?;
        self.tilt.bounds()?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mechanical_limits_are_inward_rounded_and_never_wrap() {
        let mut cfg: NeckConfig = toml::from_str(
            r#"
            device="/dev/ttyUSB0"
            pan={center=2048,reversed=false,min_deg=-170,max_deg=170}
            tilt={center=2048,reversed=true,min_deg=-35,max_deg=50}
        "#,
        )
        .unwrap();
        cfg.validate().unwrap();
        assert_eq!(cfg.pan.bounds().unwrap(), (114, 3982));
        assert_eq!(cfg.tilt.bounds().unwrap(), (1480, 2446));
        cfg.pan.min_deg = -171;
        assert!(cfg.validate().is_err());
        cfg.pan.min_deg = -170;
        cfg.tilt.max_deg = 51;
        assert!(cfg.validate().is_err());
        cfg.tilt.max_deg = 50;
        cfg.pan.center = 1900;
        assert!(cfg.validate().is_err());
    }
}
