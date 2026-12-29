//! Exercise both ONNX clients together without opening any hardware or network.
use anyhow::{Result, ensure};
use kepler_core::Config;
fn main() -> Result<()> {
    let config = Config::load("config/kepler.toml")?;
    let mut model = eyes::owner::Matcher::load(&config.ears.onnxruntime)?;
    let count = model.enroll()?;
    std::thread::scope(|s| -> Result<()> {
        let vad = s.spawn(|| -> Result<()> {
            let mut finder = ears::SpeechFinder::new(&config.ears)?;
            for _ in 0..3000 {
                finder.push(&config.ears, [0; ears::FRAME_BYTES])?;
                std::thread::sleep(std::time::Duration::from_millis(2));
            }
            Ok(())
        });
        for round in 1..=20 {
            ensure!(
                model.check_resized()? == count,
                "reference mismatch in round {round}"
            );
        }
        vad.join()
            .map_err(|_| anyhow::anyhow!("VAD worker failed"))??;
        Ok(())
    })?;
    println!(
        "{} repeated reference matches and 3000 silent frames passed",
        count * 20
    );
    Ok(())
}
