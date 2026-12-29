//! Terminal input for typed conversation and optional voice controls.
use std::io::{BufRead, IsTerminal};

use anyhow::Result;
use kepler_core::{Dialogue, VoiceEvent, VoiceInput};
use tokio::sync::mpsc;

pub enum Mode {
    Passive,
    Chat(Dialogue),
    Voice(VoiceInput),
}

// A blocked stdin read on Tokio's blocking pool would hold up runtime shutdown.
fn lines() -> Result<mpsc::Receiver<std::io::Result<String>>> {
    let (tx, rx) = mpsc::channel(1);
    std::thread::Builder::new()
        .name("terminal".into())
        .spawn(move || {
            for line in std::io::stdin().lock().lines() {
                if tx.blocking_send(line).is_err() {
                    break;
                }
            }
        })?;
    Ok(rx)
}

pub async fn run(name: &str, mode: &Mode) -> Result<()> {
    match mode {
        Mode::Passive => return std::future::pending().await,
        Mode::Voice(_) if !std::io::stdin().is_terminal() => return std::future::pending().await,
        Mode::Voice(_) => println!("Press Enter to interrupt a reply or type /quit to exit."),
        Mode::Chat(dialogue) => {
            println!(
                "OpenAI chat. Type a message or /quit. Messages and recent turns go to OpenAI."
            );
            if dialogue.say.is_some() {
                println!("Replies are spoken with an AI-generated voice.");
            }
        }
    }
    let mut lines = lines()?;
    while let Some(line) = lines.recv().await {
        let line = line?;
        let text = line.trim();
        if text == "/quit" {
            break;
        }
        match mode {
            Mode::Voice(input) => {
                if input.send(VoiceEvent::Interrupt).await.is_err() {
                    break;
                }
            }
            Mode::Chat(dialogue) if !text.is_empty() => {
                let show = |answer: &str| {
                    let display: String = answer
                        .chars()
                        .filter(|c| !c.is_control() || *c == '\n')
                        .collect();
                    println!("{name}: {display}");
                };
                if let Err(error) = dialogue.turn(text.to_owned(), show).await {
                    eprintln!("{error:#}");
                }
            }
            _ => {}
        }
    }
    Ok(())
}
