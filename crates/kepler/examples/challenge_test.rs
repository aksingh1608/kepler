//! Runs a challenge list against still pictures: no camera, microphone,
//! speaker, servo or laser. The conversation is the companion's.
//!
//! ```text
//! challenge_test <list.json> <result.jsonl> [part/parts]
//! challenge_test --judge <list.json> <result.jsonl> <judged.jsonl>
//! ```
//!
//! Pictures are looked up beside the list. Paid cloud calls, about $0.07 a
//! minute plus speech and judging.
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::AtomicBool;

use anyhow::{Context, Result};
use kepler::agent::Agent;
use kepler_core::{Config, sight_channel};

#[path = "shared/voice.rs"]
mod voice;

#[tokio::main]
async fn main() -> Result<()> {
    let args = std::env::args().skip(1).collect::<Vec<_>>();
    if let [flag, list, results, out] = args.as_slice()
        && flag == "--judge"
    {
        let config = Config::load("config/kepler.toml")?;
        let [list, results, out] = [list, results, out].map(Path::new);
        return voice::challenge::rejudge(&config, list, results, out).await;
    }
    let (list, out) = match args.as_slice() {
        [list, out] | [list, out, _] => (list, out),
        _ => anyhow::bail!("usage: challenge_test <list.json> <result.jsonl> [part/parts]"),
    };
    let part = match args.get(2).and_then(|p| p.split_once('/')) {
        Some((k, n)) => {
            let (k, n) = (k.parse::<usize>()?, n.parse::<usize>()?);
            anyhow::ensure!((1..=n).contains(&k), "part/parts, such as 1/3");
            Some((k - 1, n))
        }
        None => None,
    };
    let mut config = Config::load("config/kepler.toml")?;
    config.mouth.device = "null".into();
    config.live.owner_recognition = false;
    config.laser.enabled = false;
    let instructions = if config.live.instructions.trim().is_empty() {
        voice::default_instructions(&config.name)
    } else {
        config.live.instructions.clone()
    };
    let (tx, rx) = sight_channel();
    let dir = Path::new(list).parent().context("list path")?.to_owned();
    let stills = voice::challenge::Stills::start(dir, tx);
    let agent = Agent::new(
        config.neck.clone().context("missing [neck]")?,
        None,
        memory::Store::default(),
    )
    .stationary();
    let extras = voice::Extras {
        trace: agent.trace.clone(),
        camera: kepler_openai::look::LookCamera::new(&config.live, rx.clone(), None),
        sight: Some(rx),
        stop: Some(Arc::new(AtomicBool::new(false))),
        agent: Some(agent),
        ..Default::default()
    };
    let mut stats = voice::Stats::default();
    voice::challenge::run(
        &config,
        &instructions,
        Path::new(list),
        Path::new(out),
        extras,
        Some(stills),
        &mut stats,
        part,
    )
    .await?;
    stats.print(&config);
    Ok(())
}
