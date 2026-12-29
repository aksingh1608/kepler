//! One-time ID provisioning, isolated from the robot binary.
use anyhow::{Result, bail, ensure};
use std::io::IsTerminal;

fn main() -> Result<()> {
    let args: Vec<_> = std::env::args().skip(1).collect();
    let [device] = args.as_slice() else {
        bail!("usage: assign_tilt_id /dev/serial/by-id/...");
    };
    ensure!(std::io::stdin().is_terminal(), "interactive setup only");
    eprintln!(
        "This writes EEPROM on ID 1. Disconnect every servo except the unmounted tilt servo before powering up. Identical IDs cannot be distinguished."
    );
    eprintln!("Type ONLY TILT CONNECTED to assign ID 2 on {device}.");
    let mut line = String::new();
    std::io::stdin().read_line(&mut line)?;
    ensure!(
        line.trim() == "ONLY TILT CONNECTED",
        "cancelled without opening the bus"
    );
    neck::open(device)?.assign_isolated_tilt()?;
    println!("ID 2 read back and locked. Power cycle and verify ID 2 alone before connecting pan.");
    Ok(())
}
