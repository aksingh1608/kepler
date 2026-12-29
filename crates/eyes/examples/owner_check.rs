use anyhow::{Result, bail};
fn main() -> Result<()> {
    let mut model = eyes::owner::Matcher::load("")?;
    model.self_test()?;
    println!("YuNet and SFace inference passed.");
    match std::env::args().nth(1).as_deref() {
        Some("--self-test") => Ok(()),
        Some("--check-reference") => {
            let count = model.enroll()?;
            let hits = model.check_resized()?;
            println!(
                "Resized copies matched {hits}/{count}. Accepted {count} local reference photo(s). Verify against separate images before relying on matches."
            );
            Ok(())
        }
        _ => bail!("expected --self-test or --check-reference"),
    }
}
