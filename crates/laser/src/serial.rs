use super::*;
use anyhow::Context;
use kepler_core::Config;
use serialport::{ClearBuffer, SerialPort};
use std::io::{Read, Write};

trait Uart: Send {
    fn dtr(&mut self, asserted: bool) -> Result<()>;
    fn rts(&mut self, asserted: bool) -> Result<()>;
    fn request(&mut self, command: &str) -> Result<String>;
}

impl Uart for Box<dyn SerialPort> {
    fn dtr(&mut self, asserted: bool) -> Result<()> {
        self.write_data_terminal_ready(asserted)
            .context("setting DTR")
    }

    fn rts(&mut self, asserted: bool) -> Result<()> {
        self.write_request_to_send(asserted).context("setting RTS")
    }

    fn request(&mut self, command: &str) -> Result<String> {
        // Discard ROM boot text before ID and stale replies before each command.
        self.clear(ClearBuffer::Input)?;
        self.write_all(format!("{command}\n").as_bytes())?;
        let start = Instant::now();
        let mut line = Vec::new();
        while line.len() < 32 && start.elapsed() < Duration::from_millis(80) {
            let mut b = [0];
            self.read_exact(&mut b)?;
            if b[0] == b'\n' {
                if line.last() == Some(&b'\r') {
                    line.pop();
                }
                return Ok(String::from_utf8(line)?);
            }
            line.push(b[0]);
        }
        bail!("invalid or late laser reply")
    }
}

struct Port<T>(T);
impl<T: Uart> Wire for Port<T> {
    fn exchange(&mut self, command: &str) -> Result<String> {
        check_physical_command(command)?;
        if command != "ID" {
            return self.0.request(command);
        }
        let deadline = Instant::now() + Duration::from_secs(2);
        loop {
            let reply = self.0.request("ID");
            if matches!(reply.as_deref(), Ok(ID)) {
                return reply;
            }
            let pause = Duration::from_millis(100);
            if Instant::now() + pause >= deadline {
                return reply.context("laser ID failed after boot");
            }
            std::thread::sleep(pause);
        }
    }
}

fn startup(mut uart: impl Uart + 'static) -> Result<Device<Box<dyn Wire>>> {
    // Release GPIO0 before EN so a reset on open boots the application.
    // GPIO4 is high-impedance during reset. The switch needs a pull-down.
    uart.dtr(false)?;
    uart.rts(false)?;
    std::thread::sleep(Duration::from_secs(1));
    Device::identify(Box::new(Port(uart)) as Box<dyn Wire>)
}

pub fn connect(config: &Config) -> Result<Device<Box<dyn Wire>>> {
    let path = &config.laser.device;
    config.validate()?;
    ensure!(kepler_core::by_id(path), "configure [laser] device");
    let resolved = std::fs::canonicalize(path).context("laser by-id link unavailable")?;
    if let Some(neck) = &config.neck {
        ensure!(
            resolved != std::fs::canonicalize(&neck.device).context("cannot exclude neck port")?,
            "laser port aliases the neck"
        );
    }
    let uart = serialport::new(path, 115200)
        .timeout(Duration::from_millis(60))
        .flow_control(serialport::FlowControl::None)
        .exclusive(true)
        .open()?;
    startup(uart)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Default)]
    struct Mock {
        step: usize,
        silent: bool,
    }

    impl Uart for Mock {
        fn dtr(&mut self, asserted: bool) -> Result<()> {
            assert_eq!((self.step, asserted), (0, false));
            self.step += 1;
            Ok(())
        }

        fn rts(&mut self, asserted: bool) -> Result<()> {
            assert_eq!((self.step, asserted), (1, false));
            self.step += 1;
            Ok(())
        }

        fn request(&mut self, command: &str) -> Result<String> {
            assert!(self.step >= 2);
            assert_eq!(command, "ID");
            self.step += 1;
            if self.silent || self.step == 3 {
                bail!("timeout")
            }
            Ok(if self.step == 4 { "boot text" } else { ID }.into())
        }
    }

    #[test]
    fn blocked_commands_never_reach_the_uart() {
        let mut port = Port(Mock::default());
        for cmd in ["ON ", "OFF\nON"] {
            assert!(port.exchange(cmd).is_err());
        }
        assert_eq!(port.0.step, 0);
    }

    #[test]
    fn releases_dtr_then_rts_once_and_retries_only_id() {
        startup(Mock::default()).unwrap();
    }

    #[test]
    fn silent_board_fails_closed_after_boot_and_retry_window() {
        let start = Instant::now();
        assert!(
            startup(Mock {
                silent: true,
                ..Mock::default()
            })
            .is_err()
        );
        assert!(start.elapsed() >= Duration::from_millis(2900));
    }
}
