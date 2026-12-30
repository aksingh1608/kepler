# Kepler

Kepler is a stationary robot that turns its camera head to follow a person while speaking English or German. An NVIDIA Jetson Orin Nano Super runs the Rust software, processes colour and depth images, and controls the head. Cloud services provide speech transcription and conversation.

[![MIT licence](docs/images/mit.svg)](LICENSE) ![Rust](docs/images/rust.svg) ![Jetson Orin Nano](docs/images/jetson.svg) ![Work in progress](docs/images/wip.svg)

<p>
  <img src="docs/images/photos/aryan-with-kepler.jpg" width="49%" alt="Aryan with Kepler">
  <img src="docs/images/photos/kepler-assembled.jpg" width="49%" alt="Assembled Kepler with its black case, orange lid and camera">
</p>

[![Explore Kepler in 3D](docs/images/explore.svg)](https://aksingh1608.github.io/kepler/)

[Capabilities](#capabilities) · [Architecture](#architecture) · [Status](#status) · [Hardware](#hardware) · [Quick start](#quick-start) · [Safety and privacy](#safety-and-privacy) · [Guides](#guides) · [Research](#research) · [Credits](#credits)

## Capabilities

- **Visual tracking.** Detect a person, estimate their distance from depth data and pan or tilt the camera to keep them in view.
- **Conversation.** Say “Hey Kepler” or “Hallo Kepler” to start a session. Switch languages during the conversation or ask for a short German correction.
- **Scene questions.** Ask about the live view, request a closer look at an object or scan the room. The number of views depends on the allowed pan range. A full sweep from −90° to +90° covers five views.

## Architecture

Kepler can track a person without an active conversation. The Jetson uses camera observations to steer the two neck servos. A conversational model can request an action, but the Rust software on the robot checks the request and controls the hardware. The operator uses a laptop for supervision and a live preview over SSH.

![Signal paths for local tracking, cloud transcription, live conversation and tool requests](docs/images/architecture.svg)

### On the Jetson

The Rust application integrates the camera SDK, third-party models and hardware drivers. Model weights are installed separately.

| Component | Responsibility |
|---|---|
| Computer vision · `eyes` | Aligns Orbbec depth and colour frames, runs D-FINE-S with TensorRT and associates detections with distance estimates. MediaPipe Pose estimates body landmarks. Optional face matching uses YuNet and SFace with local references. |
| Tracking and motion · `kepler-core`, `neck` | Tracks the selected person and converts camera observations into bounded pan and tilt commands. The neck driver monitors servo feedback. |
| Audio · `ears`, `mouth` | Captures processed microphone audio, detects speech with Silero VAD and plays spoken replies through the speaker. |
| Coordination · `kepler`, `kepler-openai` | Runs the companion, connects to the configured services and handles requests such as taking a picture or turning the head. |
| Pointer · `laser` | Checks pointing requests and communicates with a separate ESP32-S3 controller. Its [Rust firmware](firmware/laser) limits how long the output can stay on. |

### Cloud services and data flow

**Before wake-up**, Silero detects speech locally. Kepler sends speech clips to OpenAI for transcription, **including clips without the wake word**. The Jetson checks whether “Kepler” appears among the first three words of the returned text.

**During a conversation**, OpenAI handles live audio by default. Sessions can also send video, still images for detailed questions, local context and tool results. The optional Gemini Live backend sends audio and images to Google. OpenAI still handles wake transcription and can receive separate picture requests. Kepler sends images to an OpenAI vision model for these requests.

**After a session**, Kepler can send transcript excerpts and saved notes to OpenAI. See [conversation and local storage](docs/assistant.md) for details.

## Status

The December 2026 build demonstrated the following behaviours on the robot. These observations describe individual runs and do not establish accuracy or reliability across environments.

| On the robot | Observed behaviour | Limitation |
|---|---|---|
| Person tracking | The head followed a person during a voice conversation. | Fast motion or occlusion can break a track. A nearby standing person can exceed the tilt range. |
| Speech | Kepler conversed in English and German. | Speaker audio triggered the microphone and cut off replies. The supervised demo disables interruptions. |
| Camera and video | Kepler streamed 640 × 360 video and completed a five-view room scan. | Video can fall back to audio only. Fine details such as finger counts can be wrong. |
| Face matching | The local matcher reported matches against stored references. | False matches remain unmeasured. A face match cannot establish who spoke. |
| Pointer | The operator calibrated the pointer and observed a visible dot. | Some requests produced no light. Low targets can be outside the head’s travel. |

**Software checks only.** Two-person tracking has been tested with simulated observations. Spoken enrolment and hand following still need physical validation. The boot service was installed and left disabled.
Kepler kept “orange” or accepted “ball” depending on what a simulated second view showed.
A lamp’s saved name survived a restart, but its location was dropped when the conversation expired.

**Work in progress.** Tests of the dispute check and conversation notes have been limited to still images and software. The robot test has not run yet.

## Hardware

[![Rotate the printed assembly and explore the parts](docs/images/kepler.gif)](https://aksingh1608.github.io/kepler/)

| Part | Build | Reference |
|---|---|---|
| Body | Black case, orange lid and printed mounts | [Nine STL files](hardware/stl) · [STEP files](hardware/step) · [Parts list](hardware/README.md) |
| Computer | NVIDIA Jetson Orin Nano Super developer kit, 8 GB | [Inside the case](docs/images/photos/inside-case.jpg) |
| Camera | Orbbec Gemini 335 (colour and depth) | [Camera mount](docs/images/assembly/camera-head.png) |
| Motion | Two 12 V Waveshare ST3215 servos and a Bus Servo Adapter (A) | [Servo board](docs/images/wiring/servo-board.png) · [Tilt coupling](docs/images/renders/tilt-coupling.png) |
| Audio | ReSpeaker Mic Array v2.0, PAM8403 amplifier and 27 mm speaker | [Microphone mount](docs/images/assembly/mic.png) |
| Pointer | Laserfuchs LFD650-0.4-12, ESP32-S3 and XY-MOS | [Tested wiring](docs/guides/laser.md) |
| Assembly | Mounts, fasteners and cables | [Part 1](docs/guides/Kepler_Part1_Assembly.pdf) · [Part 2](docs/guides/Kepler_Part2_Wiring.pdf) · [Wiring overview](docs/images/wiring/wiring-overview.png) |

![Design views showing the case, microphone mount and head](docs/images/renders/overview.png)

## Quick start

### Laptop diagnostics

From the repository root on Linux, use a Rust toolchain with Cargo and Rust 2024 support. The default build needs no robot, GPU, camera, model weights or cloud account.

```sh
cargo build --locked
cargo test --locked
cp -n config/kepler.example.toml config/kepler.toml
cargo run --locked -p kepler
```

With the example configuration, open `http://127.0.0.1:8080` to see the diagnostic page and camera placeholder. Press Ctrl-C to stop. This mode does not start the voice companion.

### Jetson setup and camera check

Use matching clean checkouts at `~/Kepler` on both machines. Follow [Jetson setup](docs/jetson.md) for SDKs, cached dependencies, model files, device registration and calibration. Keep the boot service inactive, **12 V motor power off and pointer USB disconnected**.

On the idle Jetson, build the hardware-enabled binaries with the existing offline wrapper.

```sh
scripts/demo-build.sh
```

On the laptop, set the SSH destination in `config/jetson.local`. Check the software and files without opening devices.

```sh
scripts/companion-demo.sh --check
```

After the check passes and everyone in view consents, start the Jetson camera with local processing only. This check uses no microphone, cloud session or serial devices. Type `end` and press Enter to finish early.

```sh
scripts/full-test.sh --vision-local 420
```

Read the [supervised procedure](docs/guides/companion-demo.md) before powered use. Running `scripts/companion-demo.sh` without options enables motion and can light the laser.

## Safety and privacy

> **On unexpected motion or light, or if shutdown is unconfirmed, switch off 12 V and disconnect pointer USB immediately.** The two supplies are independent. Do not wait for SSH or software cleanup.

- **Travel.** This build limits pan to ±90° and tilt to 13° down and 39° up. Measure limits on each build. The head can move with nobody in view.
- **Servo protection.** The tracking controller stops if voltage falls outside 11.0–12.6 V or the median of five temperature readings reaches 60 °C. It also stops if reported load reaches 70% or exceeds 40% for more than one second.
- **Shutdown.** A safety stop skips parking and attempts to release torque. Verify release on both axes using the [shutdown checklist](docs/guides/shutdown-review.md).
- **Pointer.** The [manufacturer’s rating](https://media.picotronic.de/datasheets/LFD650-0.4-12%289x20%29.pdf) of Class 1 and up to 0.4 mW applies to the module alone. Keep the beam away from people and animals. Camera checks can miss hazards. Review the [as-built wiring and safety limits](docs/guides/laser.md) before use.
- **Consent.** Obtain permission before capturing or sharing audio, images or face references. Keep credentials, logs, personal records and model files outside Git. Keep the preview private.
- **Service costs.** Cloud usage can incur charges for transcription, live sessions, image requests and additional model calls.

## Guides

| Guide | Contents |
|---|---|
| [Assembly PDF](docs/guides/Kepler_Part1_Assembly.pdf) | Printed parts and fasteners |
| [Wiring PDF](docs/guides/Kepler_Part2_Wiring.pdf) | Cable routes and first power checks |
| [Companion demo](docs/guides/companion-demo.md) | Supervised start and stop |
| [Jetson setup](docs/jetson.md) | Dependencies, configuration and commissioning |
| [Laser](docs/guides/laser.md) | Wiring, simulation and limits |
| [Shutdown review](docs/guides/shutdown-review.md) | Release evidence and failure cases |
| [Video dependencies](docs/guides/video-test-dependencies.md) | Archive inventory |
| [Archive checksums](docs/guides/video-test-archives.sha256) | SHA-256 values |

## Research

Kepler is an independent robotics research platform for exploring embodied perception, human–robot interaction, visual tracking and decision-making under uncertainty. It combines embedded computing, computer vision, physical actuation and conversational interaction. Research and evaluation are ongoing.

## Credits

**Project and development.** I built Kepler and tested the system on the hardware. AI coding agents wrote the code under my direction. — Aryan Kumar Singh

**Third-party models.** D-FINE-S, SFace and MediaPipe Pose use Apache-2.0. Silero VAD and YuNet use MIT. Model weights are separate. See [camera setup](crates/eyes/README.md).

**Software dependencies.** Tokio, Axum and the Orbbec and TensorRT Rust bindings use MIT. Serde, reqwest, ort, GStreamer Rust bindings, WebRTC and esp-hal offer MIT or Apache-2.0. Serialport and onnx-protobuf use MPL-2.0. The [vendored ICE library](vendor/webrtc-ice/KEPLER.md) retains its licences. See [dependency notices](docs/dependencies.md).

## Licence

[MIT](LICENSE) · [Contributing](CONTRIBUTING.md) · [Security](SECURITY.md) · [Citation](CITATION.cff)
