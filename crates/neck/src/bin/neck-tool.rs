//! Bench tool for ST3215 servos. Protocol and sources: `crates/neck/src/sts.rs`.
//! `scan` and `read` only read. `set-id` writes only the EEPROM lock and the ID.
//! `move` and `torque` act only on the neck axes (IDs 1 and 2), with capped speed
//! and acceleration. `move` starts from torque off or retargets an axis that
//! already holds; it switches torque off on that axis if it is more than
//! 20 steps from the target 3 s after the goal, or on any failed read.
//! `move` and `hold` refuse targets outside the `[neck]` soft limits in the
//! config file (default `config/kepler.toml`) when that section exists.
//! `calibrate-middle` is the documented torque-switch 128 middle calibration.
//!
//! neck-tool [--port DEV] [--config PATH] scan [--first N] [--last M]
//! neck-tool [--port DEV] [--config PATH] read --id N [--stable]
//! neck-tool [--port DEV] [--config PATH] set-id --from A --to B
//! neck-tool [--port DEV] [--config PATH] move --id N --to POS [--speed S] [--accel A]
//! neck-tool [--port DEV] [--config PATH] hold --id N [--speed S] [--accel A]
//! neck-tool [--port DEV] [--config PATH] torque --id N --off
//! neck-tool [--port DEV] [--config PATH] calibrate-middle --id N
use anyhow::{Context, Result, bail, ensure};
use std::process::ExitCode;
use std::time::{Duration, Instant};

const USAGE: &str = "usage: neck-tool [--port DEV] [--config PATH] COMMAND
  scan [--first N] [--last M]
  read --id N [--stable]
  set-id --from A --to B
  move --id N --to POS [--speed S] [--accel A]
  hold --id N [--speed S] [--accel A]
  torque --id N --off
  calibrate-middle --id N";

const POLL: Duration = Duration::from_millis(100);
/// Stability sampling: 15 samples 200 ms apart, about 3 s.
const STABLE_SAMPLES: usize = 15;
const STABLE_INTERVAL: Duration = Duration::from_millis(200);

/// `[neck]` soft limits for `id`, or `None` (with a note) when the config
/// file or its `[neck]` section is absent. A config that fails to load is an error.
fn soft_limits(config: &str, id: u8) -> Result<Option<(u16, u16)>> {
    if !std::path::Path::new(config).exists() {
        println!("note: {config} not found, no soft limits; hard guards only");
        return Ok(None);
    }
    let config = kepler_core::Config::load(config).with_context(|| format!("loading {config}"))?;
    let limits = neck::soft_limits(config.neck.as_ref(), id)?;
    match limits {
        Some((lo, hi)) => println!("ID {id}: soft limits {lo}..={hi} from [neck]"),
        None => println!("note: no [neck] section, no soft limits; hard guards only"),
    }
    Ok(limits)
}

fn print_offset(port: &mut Port, id: u8, label: &str) -> Result<()> {
    let (raw, steps) = port.offset(id)?;
    println!("ID {id}: {label}offset register (31) raw {raw} = {steps:+} steps");
    Ok(())
}

type Port = neck::Sts<Box<dyn serialport::SerialPort>>;

fn number<T: std::str::FromStr>(args: &[String], name: &str) -> Result<Option<T>> {
    match args.iter().position(|a| a == name) {
        None => Ok(None),
        Some(i) => {
            let value = args
                .get(i + 1)
                .with_context(|| format!("{name} needs a value"))?;
            let n = value
                .parse::<T>()
                .ok()
                .with_context(|| format!("{name} {value} is not a valid number"))?;
            Ok(Some(n))
        }
    }
}

fn describe(f: &neck::Feedback) -> String {
    format!(
        "position {:>4}  {:.1} V  {} C  load {:+.1} %{}",
        f.position,
        f64::from(f.voltage_tenths) / 10.0,
        f.temperature_c,
        f64::from(f.load_tenths_percent) / 10.0,
        if f.moving { "  moving" } else { "" }
    )
}

/// Poll until the axis arrives (`neck::progress` judges every good sample).
/// Every sample goes through `Watch`: a bad read (a position jump the move's
/// speed cannot explain) is printed with both raw replies and skipped; a
/// median of the last 5 temperatures at 60 C or more aborts. Any abort condition or read failure switches
/// torque off on this axis only before returning the error. Torque stays on
/// when it arrives.
fn follow(
    port: &mut Port,
    id: u8,
    target: u16,
    speed: u16,
    deadline: Duration,
    started: Instant,
) -> Result<neck::Feedback> {
    let mut watch = neck::Watch::default();
    let result = (|| -> Result<neck::Feedback> {
        loop {
            std::thread::sleep(POLL);
            let (f, raw) = port.powered_feedback_raw(id)?;
            println!(
                "  {:>5} ms  {}",
                started.elapsed().as_millis(),
                describe(&f)
            );
            let f = match watch.sample(id, f, raw, Instant::now(), Some(speed))? {
                neck::Sample::Good(f) => f,
                neck::Sample::Bad(bad) => {
                    println!("  {bad}");
                    continue;
                }
            };
            if neck::progress(&f, target, started.elapsed(), deadline)? == neck::Progress::Arrived {
                return Ok(f);
            }
        }
    })();
    if result.is_err() {
        match port.torque(id, false) {
            Ok(()) => eprintln!("ID {id}: torque switched off"),
            Err(e) => eprintln!("ID {id}: COULD NOT CONFIRM TORQUE OFF: {e:#}"),
        }
    }
    result
}

fn main() -> ExitCode {
    if kepler_core::report_build() {
        return ExitCode::SUCCESS;
    }
    match run() {
        Ok(code) => code,
        Err(e) => {
            eprintln!("error: {e:#}");
            ExitCode::FAILURE
        }
    }
}

/// `--name value` pairs after the subcommand.
fn flag(args: &[String], name: &str) -> Result<Option<u8>> {
    match args.iter().position(|a| a == name) {
        None => Ok(None),
        Some(i) => {
            let value = args
                .get(i + 1)
                .with_context(|| format!("{name} needs a value"))?;
            let id = value
                .parse::<u8>()
                .with_context(|| format!("{name} {value}"))?;
            ensure!(id <= neck::MAX_ID, "{name} must be 0..={}", neck::MAX_ID);
            Ok(Some(id))
        }
    }
}

fn required(args: &[String], name: &str) -> Result<u8> {
    flag(args, name)?.with_context(|| format!("missing {name}\n{USAGE}"))
}

fn find_port(config: &str) -> Result<String> {
    let cfg = kepler_core::Config::load(config)?;
    let device = cfg
        .neck
        .context("set [neck] device or supply --port explicitly")?
        .device;
    ensure!(
        kepler_core::by_id(&device),
        "set [neck] device to a stable by-id path or supply --port explicitly"
    );
    Ok(device)
}

fn scan(port: &mut Port, first: u8, last: u8) -> Result<Vec<u8>> {
    let mut answered = vec![];
    for id in first..=last {
        if port.ping(id)? {
            answered.push(id);
        }
    }
    Ok(answered)
}

fn run() -> Result<ExitCode> {
    let mut args: Vec<String> = std::env::args().skip(1).collect();
    let device = match args.iter().position(|a| a == "--port") {
        Some(i) => {
            ensure!(i + 1 < args.len(), "--port needs a value");
            let device = args.remove(i + 1);
            args.remove(i);
            Some(device)
        }
        None => None,
    };
    let config = match args.iter().position(|a| a == "--config") {
        Some(i) => {
            ensure!(i + 1 < args.len(), "--config needs a value");
            let config = args.remove(i + 1);
            args.remove(i);
            config
        }
        None => "config/kepler.toml".to_owned(),
    };
    let device = match device {
        Some(explicit) => explicit,
        None => find_port(&config)?,
    };
    if std::path::Path::new(&config).exists() {
        let laser = kepler_core::Config::load(&config)?.laser.device;
        if !laser.is_empty() {
            ensure!(
                device != laser
                    && !std::fs::canonicalize(&laser)
                        .is_ok_and(|p| std::fs::canonicalize(&device).is_ok_and(|d| d == p)),
                "refusing configured laser port"
            );
        }
    }
    let Some((command, rest)) = args.split_first() else {
        bail!("{USAGE}");
    };

    // Check access first, so a permission problem gets a clear fix and nothing else runs.
    if let Err(e) = std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .open(&device)
    {
        if e.kind() == std::io::ErrorKind::PermissionDenied {
            eprintln!(
                "Permission denied opening {device}. Run this once, then log out and back in:"
            );
            eprintln!("    sudo usermod -aG dialout $USER");
            return Ok(ExitCode::from(2));
        }
        return Err(e).with_context(|| format!("opening {device}"));
    }
    let mut port = neck::open(&device)?;
    println!("port {device}, 1000000 baud");

    match command.as_str() {
        "scan" => {
            let first = flag(rest, "--first")?.unwrap_or(0);
            let last = flag(rest, "--last")?.unwrap_or(neck::MAX_ID);
            ensure!(first <= last, "--first must not exceed --last");
            let answered = scan(&mut port, first, last)?;
            println!("scanned IDs {first}..={last}: {} answered", answered.len());
            for id in answered {
                println!("  ID {id}");
            }
        }
        "read" => {
            let id = required(rest, "--id")?;
            let f = if rest.iter().any(|a| a == "--stable") {
                let s = port.stable_feedback(id, STABLE_SAMPLES, STABLE_INTERVAL)?;
                println!(
                    "ID {id}: stable over {STABLE_SAMPLES} samples in {} ms: {}..={} (spread {})",
                    STABLE_INTERVAL.as_millis() * (STABLE_SAMPLES as u128 - 1),
                    s.min,
                    s.max,
                    s.max - s.min
                );
                for bad in &s.bad_reads {
                    println!("{bad}");
                }
                s.feedback
            } else {
                port.feedback(id)?
            };
            println!(
                "ID {id}: position {} ({:.1} deg), voltage {:.1} V, temperature {} C, load {:+.1} %, torque {}",
                f.position,
                f64::from(f.position) * 360.0 / 4096.0,
                f64::from(f.voltage_tenths) / 10.0,
                f.temperature_c,
                f64::from(f.load_tenths_percent) / 10.0,
                if port.torque_enabled(id)? {
                    "ON"
                } else {
                    "off"
                }
            );
            print_offset(&mut port, id, "")?;
        }
        "calibrate-middle" => {
            let id = required(rest, "--id")?;
            println!(
                "ID {id}: checking torque off, EEPROM locked and a stable position (about 3 s)"
            );
            let c = port.calibrate_middle(id, STABLE_SAMPLES, STABLE_INTERVAL)?;
            println!(
                "ID {id}: before: position {}, offset raw {} = {:+} steps",
                c.position_before, c.offset_before.0, c.offset_before.1
            );
            println!(
                "ID {id}: after:  position {}, offset raw {} = {:+} steps, EEPROM lock {}, torque off",
                c.position_after, c.offset_after.0, c.offset_after.1, c.lock_after
            );
        }
        "hold" => {
            let id = required(rest, "--id")?;
            let speed = number::<u16>(rest, "--speed")?.unwrap_or(neck::SPEED_CAP);
            let accel = number::<u8>(rest, "--accel")?.unwrap_or(neck::ACCEL_CAP);
            let limits = soft_limits(&config, id)?;
            let target = port.feedback(id)?.position;
            neck::check_soft_limit(id, target, limits)?;
            port.move_to(id, target, speed, accel)?;
            let started = Instant::now();
            println!("ID {id}: holding {target}, torque on");
            let f = follow(&mut port, id, target, speed, neck::SETTLE_DEADLINE, started)?;
            println!("ID {id}: holds, {}", describe(&f));
        }
        "set-id" => {
            let from = required(rest, "--from")?;
            let to = required(rest, "--to")?;
            // Identical IDs cannot be told apart: insist on exactly one servo on the bus.
            let answered = scan(&mut port, 0, neck::MAX_ID)?;
            ensure!(
                answered == [from],
                "set-id needs exactly one servo on the bus with ID {from}; found {answered:?}"
            );
            port.change_id(from, to)?;
            let f = port.feedback(to)?;
            println!("ID {from} -> {to}: read back ID {to}, EEPROM locked");
            println!(
                "ID {to}: position {}, voltage {:.1} V, temperature {} C",
                f.position,
                f64::from(f.voltage_tenths) / 10.0,
                f.temperature_c
            );
        }
        "move" => {
            let id = required(rest, "--id")?;
            let target =
                number::<u16>(rest, "--to")?.with_context(|| format!("missing --to\n{USAGE}"))?;
            let speed = number::<u16>(rest, "--speed")?.unwrap_or(neck::SPEED_CAP);
            let accel = number::<u8>(rest, "--accel")?.unwrap_or(neck::ACCEL_CAP);
            neck::check_soft_limit(id, target, soft_limits(&config, id)?)?;
            let start = port.move_to(id, target, speed, accel)?;
            let started = Instant::now();
            let deadline = neck::settle_deadline(start.position.abs_diff(target), speed, accel);
            println!(
                "ID {id}: {} -> {target}, speed {speed} steps/s, acceleration {accel} (x100 steps/s^2), torque on, arrival deadline {:.1} s",
                start.position,
                deadline.as_secs_f64()
            );
            let f = follow(&mut port, id, target, speed, deadline, started)?;
            println!(
                "ID {id}: arrived, {} (target {target}, error {:+}). Torque stays ON and holds.",
                describe(&f),
                i32::from(f.position) - i32::from(target)
            );
        }
        "torque" => {
            let id = required(rest, "--id")?;
            ensure!(
                rest.iter().any(|a| a == "--off"),
                "only `torque --id N --off` is supported; `move` switches torque on"
            );
            port.torque(id, false)?;
            let f = port.feedback(id)?;
            println!("ID {id}: torque off, position {}", f.position);
        }
        other => bail!("unknown command {other}\n{USAGE}"),
    }
    Ok(ExitCode::SUCCESS)
}
