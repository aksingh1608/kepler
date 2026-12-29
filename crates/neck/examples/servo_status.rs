//! Read a single servo without changing torque, position, mode or ID.
use anyhow::{Result, bail};

fn main() -> Result<()> {
    let args: Vec<_> = std::env::args().skip(1).collect();
    let [device, id] = args.as_slice() else {
        bail!("usage: servo_status /dev/serial/by-id/... 1|2");
    };
    let id = id.parse::<u8>()?;
    let status = neck::open(device)?.feedback(id)?;
    println!("ID {id}: {status:?}");
    Ok(())
}
