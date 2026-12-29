//! The demo: follow-me and the live voice conversation in one process.
//!
//! ```text
//! cargo run --release -p kepler --features jetson,silero --example companion_test -- run [seconds] [--pan-deg N | --no-head]
//! ```
//!
//! Without `seconds` it runs until Ctrl-C, SIGTERM or SIGHUP.
//!
//! - **Follow-me** is `follow_test`'s: the eyes, `kepler_core::Room` and
//!   `neck::Head` with its current settings and every safety stop. The head
//!   is powered as soon as the camera works, and searches when it loses you. With
//!   several people in view, `[follow] multi_person = "keep_target"` (the
//!   default) keeps the person already followed, or takes the nearest when
//!   there is none yet; `"hold"` holds still as `follow_test` does.
//!   A safety stop switches torque off at once and the head stays still for
//!   the rest of the run; the voice goes on.
//! - **Voice** is `live_test`'s (`shared/voice.rs`). If it fails (no
//!   internet, session error, microphone) follow-me goes on.
//! - **Camera notes:** send the latest changed text as background context
//!   after 1.5 s of stability, with at least 5 s between sends.
//!   Optionally includes local object labels and owner presence. With live.look
//!   enabled, a separate delegated look can send one fresh frame to OpenAI.
//! - **Stop:** the session closes, the head parks slowly at its centres, and
//!   torque goes off, as in `follow_test`.
//!
//! The summary at the end lists the voice turns, latency and cost, clips
//! heard while the head moved, and the follow errors, bad reads and
//! temperatures.

use kepler::agent::{Agent, CompanionRun};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;
use std::time::{Duration, Instant};

use anyhow::{Context, Result, anyhow, bail};
use kepler_core::{
    Bus, Config, NeckConfig, Room, RoomStats, Sight, SightReceiver, Supervisor, sight_channel,
};
use neck::{Head, Report};
use tokio::sync::watch;

#[path = "shared/voice.rs"]
mod voice;

const CONFIG_PATH: &str = "config/kepler.toml";
const TICK: Duration = Duration::from_millis(50);
/// Follow status line interval.
const PRINT_EVERY: Duration = Duration::from_secs(5);
const CAMERA: &str = " You have a camera, and scene notes are your own sight. Speak in the first \
    person. You cannot tell who is speaking. Greet someone who is introduced to you. Give concrete, \
    practical help with what you see, and ask at most one question. You cannot look up live weather \
    or control appliances.";

/// Why the motion stopped: safety stops switch torque off at once, anything
/// else parks first.
enum Stop {
    Safety(anyhow::Error),
    Other(anyhow::Error),
}

impl From<anyhow::Error> for Stop {
    fn from(e: anyhow::Error) -> Self {
        Stop::Other(e)
    }
}

fn safety<T>(r: Result<T>) -> Result<T, Stop> {
    r.map_err(Stop::Safety)
}

/// No ports, camera, media pipeline, session, profile writes or engine builds.
#[cfg(feature = "companion-video")]
#[allow(dead_code)]
pub fn check_companion() -> Result<()> {
    use kepler_openai::live;
    use std::path::Path;
    let mut c =
        Config::load(CONFIG_PATH).map_err(|_| anyhow!("configuration missing or invalid"))?;
    println!("The laser works in supervised runs with a saved calibration.");
    println!(
        "Laser calibration {}.",
        if c.laser.calibration.is_some() {
            "saved"
        } else {
            "missing"
        }
    );
    CompanionRun::prepare_demo(&mut c)?;
    let mut ready = true;
    let mut check = |name: &str, ok: bool| {
        println!("CHECK {name} {}", if ok { "ok" } else { "MISSING/INVALID" });
        ready &= ok;
    };
    let file = |p: &str| {
        Path::new(p)
            .metadata()
            .is_ok_and(|m| m.is_file() && m.len() > 0)
    };
    check(
        "credential-present-only",
        kepler_openai::Client::from_env(c.openai.clone()).is_ok(),
    );
    println!("Voice backend {:?}.", c.live.backend);
    if c.live.backend == kepler_core::LiveBackend::Gemini {
        check(
            "gemini-key-present-only",
            kepler_openai::gemini::ready().is_ok(),
        );
    }
    check(
        "TensorRT-10.16.2-and-current-engine",
        eyes::tensorrt::check_cached(&c.eyes).is_ok(),
    );
    check(
        "Silero-and-ORT",
        c.ears.detector == kepler_core::SpeechDetector::Silero
            && file(&c.ears.vad_model)
            && file(&c.ears.onnxruntime),
    );
    check("body-pose-model", file(eyes::pose::MODEL_PATH));
    check(
        "owner-profile-references-and-models",
        eyes::owner::assets_present(),
    );
    check(
        "household-memory-format",
        memory::Store::check(Path::new("private/companion")).is_ok(),
    );
    let clock = kepler::agent::berlin(kepler_core::unix_ms())?;
    let available = kepler_core::by_id(&c.laser.device);
    let start = live::companion_tools(
        &c.live,
        "",
        &clock,
        available,
        Some("demo"),
        live::Eyes::Video,
    );
    let offered = live::offered_tools(&start);
    check(
        "audio-video-tool-routing",
        [
            "time",
            "who_is_here",
            "scene",
            "inventory",
            "compare",
            "manage",
            "look",
            "look_again",
            "task",
            "scan_room",
            "find_me",
            "look_at",
            "teach_place",
            "set_follow",
            "learn_face",
            "learn_face_photo",
            "forget_face",
            "correct_face",
            "remember",
            "recall",
            "set_reminder",
        ]
        .iter()
        .all(|n| offered.contains(*n))
            && offered.contains("point_at") == available
            && offered.contains("where_is") != available
            && offered.contains("laser_off") == available,
    );
    println!(
        "Configured {} delegated tools. No motion, device or cloud function tested.",
        offered.len()
    );
    anyhow::ensure!(ready, "software prerequisites incomplete");
    println!("Companion software ready for operator preflight. No devices opened.");
    Ok(())
}

#[cfg(feature = "companion-video")]
#[allow(dead_code)]
pub async fn check_devices() -> Result<()> {
    let c = Config::load(CONFIG_PATH)?;
    println!("FEATURE key start 0");
    let _ = kepler_openai::Client::from_env(c.openai.clone()).context("key missing")?;
    println!("FEATURE key ok 0 present");
    let start = Instant::now();
    println!("FEATURE microphone start 0");
    tokio::time::timeout(
        Duration::from_secs(5),
        ears::Microphone::open(&c.ears)?.frame(),
    )
    .await??;
    println!("FEATURE microphone ok {}", start.elapsed().as_millis());
    let start = Instant::now();
    println!("FEATURE camera start 0");
    let camera = eyes::camera::Camera::start(&c.eyes)?;
    loop {
        let f = camera.framesets.recv_timeout(Duration::from_secs(5))?;
        if camera.aligned(f)?.is_some() {
            break;
        }
        anyhow::ensure!(
            start.elapsed() < Duration::from_secs(10),
            "no aligned colour and depth"
        );
    }
    println!("FEATURE camera ok {}", start.elapsed().as_millis());
    Ok(())
}

#[allow(dead_code)]
#[tokio::main]
async fn main() -> Result<()> {
    if kepler_core::report_build() {
        return Ok(());
    }
    run_companion(std::env::args().skip(1)).await
}

pub async fn run_companion(args: impl Iterator<Item = String>) -> Result<()> {
    tracing_subscriber::fmt().with_target(false).init();
    let mut config = Config::load(CONFIG_PATH).with_context(|| format!("loading {CONFIG_PATH}"))?;
    anyhow::ensure!(
        config.live.watch != kepler_core::WatchMode::Always,
        "idle uploads disabled, use off or session"
    );
    let mut args = args.collect::<Vec<_>>();
    anyhow::ensure!(
        !args.iter().any(|a| a == "--full-test"),
        "use the supervised demo wrapper"
    );
    let demo = args
        .iter()
        .any(|a| matches!(a.as_str(), "--supervised" | "--full-test-no-laser"));
    // A list of challenges instead of a free conversation.
    let challenges = match args.iter().position(|a| a == "--challenges") {
        Some(i) => {
            anyhow::ensure!(i + 1 < args.len(), "--challenges needs a list");
            args.remove(i);
            Some(std::path::PathBuf::from(args.remove(i)))
        }
        None => None,
    };
    let run_dir = if demo {
        Some(std::path::PathBuf::from(
            std::env::var("KEPLER_RUN_DIR").context("supervisor required")?,
        ))
    } else {
        None
    };
    if let Some(i) = args
        .iter()
        .position(|a| matches!(a.as_str(), "--supervised" | "--full-test-no-laser"))
    {
        anyhow::ensure!(
            cfg!(feature = "companion-video")
                && !args
                    .iter()
                    .any(|a| a == "--no-head" || a.starts_with("--vision")),
            "full test requires companion-video and a head"
        );
        let supervised = args.remove(i) == "--supervised";
        CompanionRun::prepare_demo(&mut config)?;
        config.laser.enabled = supervised;
        if supervised && config.laser.calibration.is_none() {
            println!("The laser is not calibrated. This run goes on without it.");
            config.laser.enabled = false;
        }
    }
    let neck = config
        .neck
        .clone()
        .context("companion_test needs the measured [neck] calibration")?;
    let base_identity = format!("{}:{:?}:{:?}", config.live.base_id, neck.pan, neck.tilt);
    let CompanionRun {
        time,
        no_head,
        vision,
        local_only,
        neck,
    } = CompanionRun::parse(args.into_iter(), neck)?;
    if no_head {
        config.laser.enabled = false;
    }
    if vision {
        config.live.video = !local_only;
        config.live.look = !local_only;
        config.live.watch = kepler_core::WatchMode::Off;
        config.live.watch_speak = false;
        if local_only {
            config.live.owner_recognition = false;
        }
    }
    if no_head {
        println!("Stationary run. Neck and laser serial ports disabled.");
    } else {
        println!(
            "Active pan range {} to {} degrees.",
            neck.pan.min_deg, neck.pan.max_deg
        );
    }
    let base = if config.live.instructions.trim().is_empty() {
        voice::default_instructions(&config.name)
    } else {
        config.live.instructions.clone()
    };
    let mut instructions = format!("{}{CAMERA}", base.trim_end());
    if !config.live.look {
        instructions.push_str(" Fresh picture requests are disabled. Use only current text notes and ask for missing details.");
    }
    if config.live.backend == kepler_core::LiveBackend::Gemini {
        kepler_openai::gemini::ready()?;
    }
    let config = Arc::new(config);
    println!(
        "Companion demo {}: follow-me (gain {}, dead band {} deg, at most {} deg and {} updates/s, speed {}, acceleration {}) and live voice ({} voice {}, barge_in {}, idle close {} s). Say \"Hey {}\". Ctrl-C to stop.",
        time.map_or("until stopped".into(), |t| format!("for {} s", t.as_secs())),
        neck::GAIN,
        neck::DEADBAND_DEG,
        neck::MAX_STEP_DEG,
        1000 / neck::MIN_UPDATE.as_millis(),
        neck::FOLLOW_SPEED,
        neck::FOLLOW_ACCEL,
        config.live.model,
        config.live.voice,
        config.live.barge_in,
        config.live.idle_secs,
        config.name
    );

    let started = Instant::now();
    let bus = Bus::new(config.bus_capacity);
    let faces = kepler_core::faces::Faces::default();
    let (sight_tx, sight_rx) = sight_channel();
    #[cfg(feature = "owner")]
    let owner = config.live.owner_recognition.then(|| {
        eyes::owner::start_with(
            sight_rx.clone(),
            config.ears.onnxruntime.clone(),
            faces.clone(),
        )
    });
    #[cfg(not(feature = "owner"))]
    let owner = None;
    let mut agent = Agent::new(
        neck.clone(),
        owner.clone(),
        if local_only {
            memory::Store::default()
        } else {
            memory::Store::open(std::path::Path::new("private/companion"))?
        },
    );
    agent.base = base_identity;
    if !local_only {
        agent.lessons =
            kepler::agent::lessons::Lessons::open(std::path::Path::new("private/companion"));
    }
    agent.faces = faces;
    if !local_only {
        agent.profile = kepler_core::faces::Owner::load().ok();
    }
    agent.frame_hands = config.live.frame_hands;
    eyes::camera::enable_scene_depth();
    #[cfg(feature = "owner")]
    {
        let start = Instant::now();
        match eyes::pose::Worker::start(&config.ears.onnxruntime) {
            Ok(worker) => {
                agent.joints = Some(worker);
                println!(
                    "FEATURE pose_model ok {} loaded",
                    start.elapsed().as_millis()
                );
            }
            Err(_) => eprintln!(
                "FEATURE pose failed {} model-load",
                start.elapsed().as_millis()
            ),
        }
    }
    let public = agent.faces.public_stream(sight_rx.clone());
    let camera = kepler_openai::look::LookCamera::new(&config.live, public.clone(), owner.clone())
        .map(|c| c.with_pose(agent.awareness.landmarks()));
    println!("FEATURE perception start 0 awaiting-first-view");
    let mut scene =
        Room::new(config.follow.multi_person).with_camera_notes(config.live.object_notes);
    if let Some(owner) = owner.clone() {
        scene.set_owner_source(owner);
    }
    let stop = agent.stopping.clone();
    let requested = Arc::new(AtomicBool::new(false));
    watch_signals(Arc::clone(&stop), requested.clone(), bus.clone())?;
    if !demo && config.laser.enabled {
        eprintln!("Automatic pointing disabled outside supervised demo.");
    }
    if no_head {
        agent = agent.stationary();
    } else if config.laser.enabled && demo {
        println!("LASER connection attempt");
        let device = laser::connect(&config)?;
        agent.enable_pointer(device, sight_rx.clone(), stop.clone(), &config.laser)?;
        println!("FEATURE laser_id ok 0 verified");
    }
    let shutdown = LaserShutdown(agent.clone());
    if let Some(dir) = &run_dir {
        let a = agent.clone();
        let b = bus.clone();
        let stopping = stop.clone();
        screen::preview::start(
            dir.join("view"),
            public.clone(),
            move |f| a.overlay(f, b.target()),
            move || stopping.load(Ordering::Acquire),
        )?;
        println!("FEATURE preview ok 0 available-on-demand");
    }
    let video_sight = Some(public);
    let (note_tx, note_rx) = watch::channel(kepler_openai::live::CameraNote::default());
    if vision {
        kepler::markers::start(stop.clone());
    }
    let mut parts = Supervisor::new(bus.clone());
    // A companion run must never rebuild TensorRT engines. This is the
    // same aligned camera and detector path with engine creation inhibited.
    parts.spawn(
        eyes::NAME,
        eyes::preview(bus.clone(), config.clone(), sight_tx),
    );
    let metrics = tokio::spawn(async move {
        let mut rates = kepler_core::rates::Rates::default();
        loop {
            let at = Instant::now();
            tokio::time::sleep(Duration::from_secs(5)).await;
            rates.report(at.elapsed().as_secs_f64());
        }
    });
    let room_stats = Arc::new(std::sync::Mutex::new(RoomStats::default()));
    parts.spawn(
        "room",
        room(
            bus.clone(),
            sight_rx.clone(),
            scene,
            agent.clone(),
            room_stats.clone(),
            note_tx,
        ),
    );

    // Motion runs on its own thread so it can park slowly after the camera
    // and room parts have shut down.
    let (motion_tx, motion_rx) = tokio::sync::oneshot::channel();
    let motion = {
        let (bus, stop, agent) = (bus.clone(), stop.clone(), agent.clone());
        thread::spawn(move || {
            let mut stats = FollowStats::default();
            let result = if no_head {
                Ok(())
            } else {
                follow(time, neck, &bus, &sight_rx, &stop, &agent, &mut stats)
            };
            if result.is_err() {
                bus.inhibit_motion();
                stop.store(true, Ordering::Release);
            }
            let _ = motion_tx.send(());
            (result, stats)
        })
    };
    let motion = Motion {
        stop: stop.clone(),
        thread: Some(motion),
    };

    let searcher = agent.clone();
    // Voice errors are reported independently. Motion owns all release paths.
    let voice = {
        let (config, stop) = (config.clone(), stop.clone());
        let requested = requested.clone();
        let results_dir = run_dir.clone();
        tokio::spawn(async move {
            if local_only {
                println!("Local vision only. No audio, session, motion or pointer.");
                while !stop.load(Ordering::Acquire) && time.is_none_or(|t| started.elapsed() < t) {
                    tokio::time::sleep(Duration::from_millis(100)).await;
                }
                return (voice::Stats::default(), Ok(()));
            }
            let extras = voice::Extras {
                camera,
                sight: video_sight,
                stop: Some(stop),
                note: Some(note_rx),
                head_moved_ms: Some(agent.moved_ms.clone()),
                trace: agent.trace.clone(),
                agent: Some(agent),
                ..Default::default()
            };
            let mut stats = voice::Stats::default();
            let trace = extras.trace.clone();
            let dir = results_dir;
            let result = match &challenges {
                Some(list) => {
                    // The head is armed and the camera runs before the first one.
                    tokio::time::sleep(Duration::from_secs(8)).await;
                    println!("Live voice ready.");
                    let out = dir
                        .clone()
                        .unwrap_or_else(|| ".".into())
                        .join("challenges.jsonl");
                    voice::challenge::run(
                        &config,
                        &instructions,
                        list,
                        &out,
                        extras,
                        None,
                        &mut stats,
                        None,
                    )
                    .await
                }
                None => voice::listen(&config, &instructions, time, extras, &mut stats).await,
            };
            if let Some(dir) = dir
                && let Err(e) =
                    voice::challenge::write_pointing(&config, &trace, &dir.join("pointing.jsonl"))
            {
                eprintln!("pointing log failed: {e:#}");
            }
            if let Err(e) = &result
                && !requested.load(Ordering::Acquire)
            {
                println!("FEATURE voice failed 0 listener-stopped");
                println!("VOICE STOPPED: {e:#}");
            }
            (stats, result)
        })
    };
    let search = (!no_head).then(|| tokio::spawn(searcher.watch()));
    let voice_done = Arc::new(tokio::sync::Notify::new());
    let voice = {
        let done = voice_done.clone();
        let stop = stop.clone();
        let bus = bus.clone();
        tokio::spawn(async move {
            let stats = voice.await;
            bus.inhibit_motion();
            stop.store(true, Ordering::Release);
            done.notify_one();
            stats
        })
    };

    let parts_result = parts
        .run(async {
            if no_head {
                voice_done.notified().await;
            } else {
                // A failed worker (including a panic) must wake the other one.
                tokio::select! { _=motion_rx=>{}, _=voice_done.notified()=>{} }
                bus.inhibit_motion();
                stop.store(true, Ordering::Release);
            }
            Ok(())
        })
        .await;
    // A failed part (the camera, say) ends the run: stop the voice too.
    // Nothing from another task can return through ? before this join.
    let motion_result = motion.finish();
    drop(shutdown);
    if demo && motion_result.is_ok() {
        println!("COMPANION cleanup complete");
    }
    let (motion_result, follow_stats) = motion_result?;
    let (voice_stats, voice_result) = voice
        .await
        .map_err(|_| anyhow!("voice task failed"))?
        .map_err(|_| anyhow!("voice task panicked"))?;

    metrics.abort();
    if let Some(search) = search {
        search.abort();
    }
    kepler::markers::report();
    println!("\n=== Voice ===");
    voice_stats.print(&config);
    voice_stats.narrator.report(started.elapsed().as_secs_f64());
    println!(
        "Idle clips without the wake phrase: {}, of them while the head moved: {}",
        voice_stats.ignored, voice_stats.ignored_while_moving
    );
    println!(
        "Wake-ups while the head moved: {}",
        voice_stats.wakes_while_moving
    );
    println!("Camera notes sent: {}", voice_stats.notes_sent);
    if let Some(rx) = owner {
        let state = *rx.borrow();
        let status = if state.failures == 0 && state.available && state.positive_samples > 0 {
            "ok"
        } else {
            "failed"
        };
        println!(
            "FEATURE owner {status} {} positive={} failures={}",
            started.elapsed().as_millis(),
            state.positive_samples,
            state.failures
        );
        if state.failures > 0 || !state.available {
            println!(
                "OWNER MATCHER FAILED {} times, available now {}",
                state.failures, state.available
            );
        }
        println!(
            "Owner matches: {} positive samples, failures: {}, available: {}",
            state.positive_samples, state.failures, state.available
        );
    } else {
        println!("Owner matches: 0, failures: 0 (disabled)");
    }
    println!("\n=== Follow-me ===");
    println!("Several people in view: {:?}", config.follow.multi_person);
    if !no_head {
        follow_stats.report();
    }
    let room = *room_stats.lock().unwrap();
    println!(
        "Crowded frames (more than one person): {}, estimated target switches: {}",
        room.crowded_frames, room.jumps
    );
    if room.crowded_frames > 0 {
        let status = if room.jumps == 0 { "ok" } else { "failed" };
        println!(
            "FEATURE two_people {status} {} frames={} estimated_switches={}",
            started.elapsed().as_millis(),
            room.crowded_frames,
            room.jumps
        );
    }
    // Closing a conversation in the middle is not a fault when it was asked for.
    if requested.load(Ordering::Acquire) {
        if let Err(e) = voice_result {
            println!("The voice ended with the stop: {e:#}");
        }
        return motion_result.and(parts_result);
    }
    motion_result.and(parts_result).and(voice_result)
}

struct LaserShutdown(Agent);
impl Drop for LaserShutdown {
    fn drop(&mut self) {
        if !self.0.has_pointer() {
            return;
        }
        use std::io::Write;
        self.0.stopping.store(true, Ordering::Release);
        let line = if self.0.verify_off().is_ok() {
            "LASER controller verified OFF"
        } else {
            "LASER OFF unconfirmed. Disconnect ESP32 USB power NOW."
        };
        let _ = writeln!(std::io::stdout().lock(), "{line}");
    }
}

// A plain JoinHandle detaches on drop. Cancellation or unwinding of the
// supervisor must instead keep the process alive through Head::release.
struct Motion<T> {
    stop: Arc<AtomicBool>,
    thread: Option<thread::JoinHandle<T>>,
}
impl<T> Motion<T> {
    fn finish(mut self) -> Result<T> {
        self.stop.store(true, Ordering::Release);
        self.thread
            .take()
            .unwrap()
            .join()
            .map_err(|_| anyhow!("motion thread panicked"))
    }
}
impl<T> Drop for Motion<T> {
    fn drop(&mut self) {
        if let Some(thread) = self.thread.take() {
            self.stop.store(true, Ordering::Release);
            let _ = thread.join();
        }
    }
}

fn watch_signals(stop: Arc<AtomicBool>, requested: Arc<AtomicBool>, bus: Bus) -> Result<()> {
    use tokio::signal::unix::{SignalKind, signal};
    // Register synchronously before the motion thread may arm.
    let mut term = signal(SignalKind::terminate())?;
    let mut hup = signal(SignalKind::hangup())?;
    let mut interrupt = signal(SignalKind::interrupt())?;
    tokio::spawn(async move {
        tokio::select! {
            _ = interrupt.recv() => {}
            _ = term.recv() => {}
            _ = hup.recv() => {}
        }
        println!("STOP requested: closing the session and parking the head.");
        requested.store(true, Ordering::Release);
        bus.inhibit_motion();
        stop.store(true, Ordering::Release);
    });
    Ok(())
}

#[cfg(test)]
#[test]
fn losing_the_supervisor_waits_for_motion_cleanup() {
    for unwind in [true, false] {
        let stop = Arc::new(AtomicBool::new(false));
        let released = Arc::new(AtomicBool::new(false));
        let (s, r) = (stop.clone(), released.clone());
        let result = std::panic::catch_unwind(move || {
            let handle = thread::spawn(move || {
                while !s.load(Ordering::Acquire) {
                    thread::yield_now();
                }
                thread::sleep(Duration::from_millis(20));
                r.store(true, Ordering::Release);
            });
            let guard = Motion {
                stop,
                thread: Some(handle),
            };
            assert!(!unwind, "simulated supervisor failure");
            guard.finish().unwrap();
        });
        assert_eq!(unwind, result.is_err());
        assert!(released.load(Ordering::Acquire));
    }
}

/// Keep motion and conversation in sync with the same fresh detections.
async fn room(
    bus: Bus,
    mut sight: SightReceiver,
    mut room: Room,
    agent: Agent,
    stats: Arc<std::sync::Mutex<RoomStats>>,
    note: watch::Sender<kepler_openai::live::CameraNote>,
) -> Result<()> {
    let mut track = None;
    let start = Instant::now();
    let mut observed = false;
    let gate =
        std::env::var_os("KEPLER_RUN_DIR").map(|d| std::path::PathBuf::from(d).join("ready"));
    let mut start_gate = kepler::view::StartGate::default();
    let mut ready = false;
    #[cfg(feature = "owner")]
    let mut healthy = true;
    while !bus.is_stopped() {
        room.update_selected(&bus, &mut sight, |s, t| {
            let target = agent.select(s, t);
            if !observed
                && let Sight::Frame(f) = s
                && agent.awareness.timestamp() == f.detections.captured_at_ms
                && kepler::view::integrated_frame(f, kepler_core::unix_ms())
            {
                observed = true;
                println!(
                    "FEATURE perception ok {} fresh-colour-depth-scene",
                    start.elapsed().as_millis()
                );
            }
            ready |= observed && gate.as_ref().is_none_or(|path| path.is_file());
            agent.armable.store(ready, Ordering::Release);
            #[cfg(feature = "owner")]
            if healthy && !agent.joints.as_ref().is_some_and(|j| j.healthy()) {
                healthy = false;
                println!(
                    "FEATURE pose failed 0 worker-stopped, hands and gestures are unavailable"
                );
            }
            if gate.is_some() {
                let now = kepler_core::unix_ms();
                let capture = target.map_or(now, |t| t.captured_at_ms);
                if !start_gate.allow(ready, true, now, capture)
                    || !matches!(s,Sight::Frame(f) if f.detections.captured_at_ms>=capture
                         && (agent.motion_started() || kepler::view::integrated_frame(f,now)))
                {
                    return None;
                }
            }
            target
        })
        .await?;
        *stats.lock().unwrap() = room.stats();
        if room.track_id() != track {
            track = room.track_id();
            tracing::info!(?track, "room: follow track changed");
        }
        if !bus.is_stopped() {
            note.send_if_modified(|latest| latest.update(room.camera_note(), Instant::now()));
        }
    }
    Ok(())
}

fn follow(
    time: Option<Duration>,
    neck: NeckConfig,
    bus: &Bus,
    sight: &SightReceiver,
    stop: &AtomicBool,
    agent: &Agent,
    stats: &mut FollowStats,
) -> Result<()> {
    let port = neck::open(&neck.device)?;
    let mut head = Head::new(port, neck)?;
    let start = head.centre_and_check(|| stop.load(Ordering::Acquire) || bus.is_stopped())?;
    println!(
        "Head start: pan {} tilt {}, {:.1} V, both within 3 deg of centre",
        start[0].position,
        start[1].position,
        f32::from(start[0].voltage_tenths) / 10.0
    );
    let result = run(&mut head, bus, sight, stop, agent, time, stats);
    let interrupted = stop.load(Ordering::Acquire) || bus.is_stopped();
    bus.inhibit_motion();
    stop.store(true, Ordering::Release);
    let armed = head.armed();
    match result {
        Err(Stop::Safety(e)) => {
            let off = head.release();
            agent.neck_unavailable();
            println!("SAFETY STOP: {e:#}");
            if let Err(off) = off {
                stop.store(true, Ordering::Relaxed);
                return Err(off);
            }
            if armed {
                println!("Torque off confirmed on both servos.");
            }
            Err(e)
        }
        other => {
            agent.neck_unavailable();
            // Never park across the room while a pulse may still be active.
            let deadline = Instant::now() + Duration::from_secs(1);
            while !matches!(agent.dark(), Ok(true)) {
                if Instant::now() >= deadline {
                    head.release()?;
                    println!("Torque off confirmed on both servos.");
                    bail!("Laser shutdown unconfirmed. Disconnect ESP32 USB power.")
                }
                thread::sleep(Duration::from_millis(5));
            }
            if !armed {
                println!("Head inactive at shutdown.");
                return match other {
                    Err(Stop::Other(e)) if !interrupted => Err(e),
                    _ => Ok(()),
                };
            }
            use std::io::Write;
            let _ = writeln!(
                std::io::stdout(),
                "Parking: both axes slowly back to centre, then torque off..."
            );
            let f = head.park()?;
            println!(
                "Parked: pan {} tilt {}, torque off on both servos.",
                f[0].position, f[1].position
            );
            match other {
                Err(Stop::Other(e)) if !interrupted => Err(e),
                _ => Ok(()),
            }
        }
    }
}

fn run(
    head: &mut Head<impl neck::Link>,
    bus: &Bus,
    sight: &SightReceiver,
    stop: &AtomicBool,
    agent: &Agent,
    time: Option<Duration>,
    stats: &mut FollowStats,
) -> Result<(), Stop> {
    let start = Instant::now();
    let mut last = start;
    let mut next_print = PRINT_EVERY;
    let mut waiting = true;
    println!("Head: waiting for the camera before powering up.");
    while time.is_none_or(|t| start.elapsed() < t) {
        if stop.load(Ordering::Relaxed) || bus.is_stopped() {
            return Err(Stop::Other(anyhow!("interrupted")));
        }
        let now = Instant::now();
        // The head holds its place until there is something to turn to.
        if !head.armed() && agent.armable.load(Ordering::Acquire) {
            safety(head.arm_checked(now, || {
                anyhow::ensure!(
                    !stop.load(Ordering::Acquire) && !bus.motion_inhibited(),
                    "stopped while powering up"
                );
                Ok(())
            }))?;
        }
        let r = safety(head.step(bus, now))?;
        if r.skipped {
            agent.neck_unavailable();
        } else {
            agent.feedback(
                [r.feedback[0].position, r.feedback[1].position],
                r.feedback.iter().any(|f| f.moving),
                head.armed(),
            );
        }
        if r.feedback.iter().any(|f| f.moving) {
            agent
                .moved_ms
                .store(kepler_core::unix_ms(), Ordering::Relaxed);
        }
        if head.armed() {
            if waiting {
                println!("Head armed: following.");
                waiting = false;
            }
            stats.add(&r, now - last);
        }
        last = now;
        stats.secs = start.elapsed().as_secs_f64();
        if start.elapsed() >= next_print {
            let err = r.error_deg.map_or("lost".to_string(), |e| {
                format!("err {:+.1}/{:+.1} deg", e[0], e[1])
            });
            let fps = match &*sight.borrow() {
                Sight::Frame(f) => f.fps,
                Sight::NoPicture(_) => 0.0,
            };
            println!(
                "[head {:4} s] {err}, read {}/{}, load {:+.1}/{:+.1} %, {}/{} C, {fps:.1} fps, bad reads {}",
                next_print.as_secs(),
                r.feedback[0].position,
                r.feedback[1].position,
                f32::from(r.feedback[0].load_tenths_percent) / 10.0,
                f32::from(r.feedback[1].load_tenths_percent) / 10.0,
                r.feedback[0].temperature_c,
                r.feedback[1].temperature_c,
                r.bad_reads
            );
            next_print += PRINT_EVERY;
        }
        thread::sleep(TICK);
    }
    Ok(())
}

#[derive(Default)]
struct FollowStats {
    secs: f64,
    armed: Duration,
    tracked: Duration,
    errors: kepler_core::FollowErrors,
    lost: Duration,
    longest_lost: Duration,
    lost_now: Duration,
    max_load: [i16; 2],
    bad_reads: u32,
    /// Highest single temperature reading and highest median of five, per axis.
    max_temp: [u8; 2],
    max_temp_median: [u8; 2],
    recent_temps: [Vec<u8>; 2],
}

impl FollowStats {
    fn add(&mut self, r: &Report, dt: Duration) {
        self.bad_reads = r.bad_reads;
        self.armed += dt;
        if r.skipped {
            return;
        }
        for i in 0..2 {
            let f = r.feedback[i];
            self.max_load[i] = self.max_load[i].max(f.load_tenths_percent.abs());
            self.max_temp[i] = self.max_temp[i].max(f.temperature_c);
            let recent = &mut self.recent_temps[i];
            recent.push(f.temperature_c);
            if recent.len() > 5 {
                recent.remove(0);
            }
            if recent.len() == 5 {
                let mut sorted = recent.clone();
                sorted.sort_unstable();
                self.max_temp_median[i] = self.max_temp_median[i].max(sorted[2]);
            }
        }
        match r.error_deg {
            Some(e) => {
                self.tracked += dt;
                self.errors.record(e);
                self.lost_now = Duration::ZERO;
            }
            None => {
                self.lost += dt;
                self.lost_now += dt;
                self.longest_lost = self.longest_lost.max(self.lost_now);
            }
        }
    }

    fn report(&self) {
        if let Some(summary) = self.errors.summary() {
            for (name, (mean, worst)) in ["pan", "tilt"].into_iter().zip(summary) {
                println!("Error {name:<4}  mean {mean:.1} deg, worst {worst:.1} deg");
            }
        } else {
            println!("No tracking error samples.");
        }
        let armed = self.armed.as_secs_f64();
        println!(
            "Target:      {:.1} s of {armed:.1} s armed ({:.0} %)",
            self.tracked.as_secs_f64(),
            100.0 * self.tracked.as_secs_f64() / armed.max(0.001)
        );
        println!(
            "Lost:        {:.1} s while armed (run {:.1} s), longest {:.1} s",
            self.lost.as_secs_f64(),
            self.secs,
            self.longest_lost.as_secs_f64()
        );
        println!(
            "Max load:    pan {:.1} %, tilt {:.1} %",
            f32::from(self.max_load[0]) / 10.0,
            f32::from(self.max_load[1]) / 10.0
        );
        println!(
            "Temperature: highest reading pan {} C, tilt {} C; highest median of 5 pan {} C, tilt {} C",
            self.max_temp[0], self.max_temp[1], self.max_temp_median[0], self.max_temp_median[1]
        );
        println!(
            "Bad reads:   {} (logged with raw replies, skipped)",
            self.bad_reads
        );
    }
}
