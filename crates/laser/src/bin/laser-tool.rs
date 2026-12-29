//! Explicit, operator-supervised bench test. No camera or neck.
use anyhow::{Result, bail, ensure};
use kepler_core::Config;
use std::{
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};
use tokio::signal::unix::{SignalKind, signal};

#[tokio::main(flavor = "current_thread")]
async fn main() -> Result<()> {
    if kepler_core::report_build() {
        return Ok(());
    }
    let config = Config::load("config/kepler.toml")?;
    let args: Vec<_> = std::env::args().skip(1).collect();
    let mut term = signal(SignalKind::terminate())?;
    let mut hup = signal(SignalKind::hangup())?;
    let mut interrupt = signal(SignalKind::interrupt())?;
    let stop = Arc::new(AtomicBool::new(false));
    let cancel = stop.clone();
    tokio::spawn(async move {
        tokio::select! {_=interrupt.recv()=>(),_=term.recv()=>(),_=hup.recv()=>()}
        cancel.store(true, Ordering::Release);
    });
    tokio::task::spawn_blocking(move || {
        match args
            .iter()
            .map(String::as_str)
            .collect::<Vec<_>>()
            .as_slice()
        {
            ["id"] => {
                laser::connect(&config)?;
                println!("{}", laser::ID);
            }
            ["off"] => {
                laser::connect(&config)?.off()?;
                println!("OFF confirmed");
            }
            ["status"] => println!(
                "{}",
                if laser::connect(&config)?.status()? {
                    "ON"
                } else {
                    "OFF"
                }
            ),
            ["on", "--secs", n] => {
                // Explicit bench command, independent of automatic companion enablement.
                laser::check_physical_command("ON")?;
                let secs = n.parse::<u64>()?;
                ensure!(
                    (1..=config.laser.max_on_secs.min(10)).contains(&secs),
                    "duration outside configured limit"
                );
                let mut device = laser::connect(&config)?;
                device.pulse(
                    Duration::from_secs(secs),
                    || !stop.load(Ordering::Acquire),
                    || println!("ON acknowledged"),
                )?;
                println!("OFF confirmed");
            }
            _ => bail!("usage: laser-tool id | on --secs N | off | status"),
        }
        Ok(())
    })
    .await?
}
