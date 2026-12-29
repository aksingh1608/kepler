//! Kepler: a home companion robot.
#[cfg(feature = "companion-video")]
#[path = "../examples/companion_test.rs"]
mod companion;
mod room;
mod speaker;
mod summary;
mod terminal;

use std::sync::Arc;

use anyhow::{Context, Result, bail};
use kepler_core::{Bus, Config, Dialogue, Supervisor, commands, sight_channel, voice_channel};
use kepler_openai::Client;
use terminal::Mode;
use tracing_subscriber::EnvFilter;

const CONFIG_PATH: &str = "config/kepler.toml";

#[tokio::main]
async fn main() -> Result<()> {
    if kepler_core::report_build() {
        return Ok(());
    }
    let args: Vec<_> = std::env::args().skip(1).collect();
    if let [mode, log, id] = args.as_slice()
        && mode == "--run-status"
    {
        let log = std::fs::read_to_string(log)?;
        let (message, safe) = summary::run_status(&log, id);
        println!("{message}");
        if !safe {
            std::process::exit(1)
        }
        return Ok(());
    }
    if let [mode, log] = args.as_slice()
        && mode == "--torque-status"
    {
        let log = std::fs::read_to_string(log)?;
        let (message, safe) = summary::torque(&log);
        println!("{message}");
        if !safe {
            std::process::exit(1)
        }
        return Ok(());
    }
    if let [mode, log] = args.as_slice()
        && mode == "--summary"
    {
        println!("{}", summary::render(&std::fs::read_to_string(log)?));
        return Ok(());
    }
    if args.first().is_some_and(|s| s == "--companion") {
        #[cfg(feature = "companion-video")]
        return companion::run_companion(args.into_iter().skip(1)).await;
        #[cfg(not(feature = "companion-video"))]
        bail!("build with companion-video on the Jetson");
    }
    #[cfg(feature = "companion-video")]
    if args == ["--check-companion"] {
        return companion::check_companion();
    }
    #[cfg(feature = "companion-video")]
    if args == ["--check-look"] {
        return check_look().await;
    }
    #[cfg(feature = "companion-video")]
    if args == ["--check-devices"] {
        return companion::check_devices().await;
    }
    if args
        .iter()
        .any(|a| matches!(a.as_str(), "--voice" | "--chat" | "--room"))
    {
        bail!("legacy TTS modes retired. Use --companion run or --text-chat")
    }
    let follow = args == ["--room", "--follow"];
    let mode = match args.as_slice() {
        [] => "passive",
        #[cfg(feature = "speaker-id")]
        [arg, file] if arg == "--check-speaker" => {
            return speaker::check(&Config::load(CONFIG_PATH)?, file);
        }
        #[cfg(not(feature = "speaker-id"))]
        [arg, _] if arg == "--check-speaker" => bail!("rebuild with --features speaker-id"),
        _ if follow => "--room",
        [arg]
            if matches!(
                arg.as_str(),
                "--chat" | "--text-chat" | "--voice" | "--room"
            ) =>
        {
            arg.as_str()
        }
        _ => bail!("usage: kepler [--text-chat | --companion run [seconds]]"),
    };
    if mode == "--room" && !cfg!(feature = "jetson") {
        bail!("--room requires a Jetson build with --features jetson");
    }
    let config = Config::load(CONFIG_PATH).with_context(|| {
        format!("loading {CONFIG_PATH} (copy config/kepler.example.toml to create it)")
    })?;
    #[cfg(feature = "neck-serial")]
    let calibration = if follow {
        Some(
            config
                .neck
                .clone()
                .context("--follow requires measured [neck] calibration")?,
        )
    } else {
        None
    };
    let filter =
        EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new(&config.log_level));
    tracing_subscriber::fmt().with_env_filter(filter).init();
    tracing::info!("{} is waking up", config.name);

    let config = Arc::new(config);
    let bus = Bus::new(config.bus_capacity);
    let mut parts = Supervisor::new(bus.clone());
    let (sight_tx, sight_rx) = sight_channel();
    let services = Services::start(&mut parts, &bus, &config, mode)?;
    let conversation = if mode == "--room" {
        let client = Client::from_env(config.openai.clone())?;
        parts.spawn(
            "room",
            room::run(bus.clone(), config.clone(), client, sight_rx, services),
        );
        Mode::Passive
    } else {
        parts.spawn(
            screen::NAME,
            screen::run(bus.clone(), config.clone(), sight_rx),
        );
        if mode == "passive" {
            Mode::Passive
        } else {
            let client = Client::from_env(config.openai.clone())?;
            let kind = match mode {
                "--voice" => Conversation::Voice(None),
                "--text-chat" => Conversation::Text,
                _ => Conversation::SpokenChat,
            };
            start_conversation(&mut parts, &bus, &config, client, kind, &services)
        }
    };
    parts.spawn(eyes::NAME, eyes::run(bus.clone(), config.clone(), sight_tx));
    #[cfg(feature = "neck-serial")]
    if let Some(calibration) = calibration {
        parts.spawn(neck::NAME, neck::run(bus.clone(), calibration));
    }

    parts
        .run(async {
            let signal = async {
                tokio::signal::ctrl_c()
                    .await
                    .context("listening for Ctrl+C")
            };
            tokio::select! {
                result = signal => result,
                result = terminal::run(&config.name, &conversation) => result,
            }
        })
        .await?;
    tracing::info!("goodbye");
    Ok(())
}

/// Operator-only one-shot. Start just the existing detector and camera.
#[cfg(feature = "companion-video")]
async fn check_look() -> Result<()> {
    use kepler_core::Sight;
    use std::{
        io::Read,
        time::{Duration, Instant},
    };
    let mut question = String::new();
    std::io::stdin().take(4097).read_to_string(&mut question)?;
    let question = question.trim();
    anyhow::ensure!(
        !question.is_empty() && question.len() <= 4096,
        "invalid question"
    );
    let mut config = Config::load(CONFIG_PATH)?;
    config.live.look = true;
    let client = Client::from_env(config.openai.clone())?;
    let (tx, mut rx) = sight_channel();
    let pose = eyes::pose::Worker::start(&config.ears.onnxruntime).ok();
    let (landmarks, samples) = tokio::sync::watch::channel(None);
    let camera = kepler_openai::look::LookCamera::new(&config.live, rx.clone(), None)
        .context("look disabled")?
        .with_pose(samples);
    let bus = Bus::new(config.bus_capacity);
    let mut parts = Supervisor::new(bus.clone());
    let start = Instant::now();
    println!("Starting camera. One colour picture and local detections will go to OpenAI.");
    parts.spawn(eyes::NAME, eyes::preview(bus, Arc::new(config), tx));
    parts
        .run(async move {
            tokio::time::timeout(
                Duration::from_secs(60),
                rx.wait_for(|s| matches!(s, Sight::Frame(_))),
            )
            .await
            .context("camera startup timed out")??;
            println!(
                "camera_ready_ms={} Hold steady. Taking one picture in 3 seconds.",
                start.elapsed().as_millis()
            );
            let mut world = kepler_core::World::default();
            let deadline = tokio::time::sleep(Duration::from_secs(3));
            tokio::pin!(deadline);
            loop {
                tokio::select! {
                    _=&mut deadline=>break,
                    result=rx.changed()=>result?,
                }
                let sight = rx.borrow_and_update().clone();
                let now = kepler_core::unix_ms();
                world.observe(&sight, now);
                let mut people = world.visible(now).filter(|o| o.label == "person");
                let sample = if let (Some(worker), Sight::Frame(frame), Some(person), None) =
                    (&pose, &sight, people.next(), people.next())
                {
                    worker.sample(frame, person.bounds)
                } else {
                    None
                };
                landmarks.send_replace(sample);
            }
            let answer = client.check_look(&camera, question).await?;
            println!(
                "Answer: {}",
                answer
                    .chars()
                    .filter(|c| !c.is_control())
                    .collect::<String>()
            );
            Ok(())
        })
        .await
}

enum Conversation {
    Text,
    SpokenChat,
    Voice(Option<kepler_core::SightReceiver>),
}

fn start_conversation(
    parts: &mut Supervisor,
    bus: &Bus,
    config: &Config,
    client: Client,
    kind: Conversation,
    services: &Services,
) -> Mode {
    let (ask, questions) = commands();
    let scene = if let Conversation::Voice(Some(sight)) = &kind {
        let scene = kepler_core::Scene::default();
        parts.spawn("world", scene.clone().track(bus.clone(), sight.clone()));
        Some(scene)
    } else {
        None
    };
    let assistant = brain::Assistant::new(
        services.store.clone().unwrap_or_default(),
        services.monitor.clone(),
        scene,
        config.assistant.personality.clone(),
        matches!(kind, Conversation::Voice(_)),
    );
    parts.spawn(
        brain::NAME,
        brain::run_assistant(
            bus.clone(),
            config.name.clone(),
            client.clone(),
            questions,
            assistant.clone(),
        ),
    );

    let (playback, playing) = tokio::sync::watch::channel(false);
    let say = (!matches!(kind, Conversation::Text)).then(|| {
        let (say, speech) = commands();
        parts.spawn(
            mouth::NAME,
            mouth::run(
                bus.clone(),
                client.clone(),
                speech,
                playback,
                config.mouth.clone(),
            ),
        );
        say
    });
    let dialogue = Dialogue { ask, say };
    if matches!(kind, Conversation::Voice(_)) {
        println!(
            "Microphone enabled. Detected speech, transcripts and recent turns go to OpenAI. Replies use an AI-generated voice."
        );
        let (input, events) = voice_channel();
        let gate = services.gate.session();
        let speech = dialogue.say.clone().expect("voice queue");
        let checked = speaker::Checked(gate.clone(), client);
        let session = bus.clone();
        parts.spawn("dialogue", async move {
            let retry_at = std::sync::atomic::AtomicU64::new(0);
            dialogue
                .listen_with_idle(session, checked, events, || async {
                    use std::sync::atomic::Ordering::Relaxed;
                    let now = kepler_core::unix_ms();
                    if now >= retry_at.load(Relaxed) {
                        retry_at.store(now.saturating_add(15_000), Relaxed);
                        if gate.may_announce(now) {
                            assistant.announce(&speech, now).await?;
                        } else if gate.matched_this_visit() {
                            assistant.prompt_for_voice(&speech, now).await?;
                        }
                        retry_at.store(0, Relaxed);
                    }
                    Ok(())
                })
                .await
        });
        parts.spawn(
            ears::NAME,
            ears::run(bus.clone(), config.ears.clone(), input.clone(), playing),
        );
        Mode::Voice(input)
    } else {
        Mode::Chat(dialogue)
    }
}

struct Services {
    store: Option<memory::Store>,
    monitor: Option<kepler_core::Monitor>,
    gate: speaker::Gate,
}

impl Services {
    fn start(parts: &mut Supervisor, bus: &Bus, config: &Config, mode: &str) -> Result<Self> {
        let voice = matches!(mode, "--voice" | "--room");
        let gate = if voice {
            speaker::Gate::load(config)?
        } else {
            Default::default()
        };
        let mut store = None;
        if mode != "passive"
            && let Some(path) = &config.assistant.memory_dir
        {
            if !voice || gate.enabled() {
                store = Some(memory::Store::open(path)?);
                tracing::info!(
                    "personal profile enabled, recent exchanges and notes can go to OpenAI"
                );
            } else {
                tracing::warn!("no speaker references, voice memory limited to this visit");
            }
        }
        let monitor = if mode != "passive"
            && let Some(port) = config.assistant.monitor_port
        {
            let display = kepler_core::Monitor::default();
            parts.spawn(
                "monitor",
                screen::monitor(bus.clone(), port, display.clone()),
            );
            Some(display)
        } else {
            None
        };
        Ok(Self {
            store,
            monitor,
            gate,
        })
    }
}
