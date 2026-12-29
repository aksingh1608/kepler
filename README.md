# Kepler

A Rust robot that turns its head to follow people and speaks English and German.

[![MIT licence](docs/images/mit.svg)](LICENSE) ![Rust](docs/images/rust.svg) ![Jetson Orin Nano](docs/images/jetson.svg) ![Work in progress](docs/images/wip.svg)

<p>
  <img src="docs/images/photos/aryan-with-kepler.jpg" width="49%" alt="Aryan with Kepler">
  <img src="docs/images/photos/kepler-assembled.jpg" width="49%" alt="Assembled Kepler with its black case, orange lid and camera">
</p>

[![Explore Kepler in 3D](docs/images/explore.svg)](https://aksingh1608.github.io/kepler/)

[Capabilities](#capabilities) · [Status](#status) · [Data](#data) · [Hardware](#hardware) · [Quick start](#quick-start) · [Safety and privacy](#safety-and-privacy) · [Limits](#limits) · [Guides](#guides) · [Research](#research) · [Credits](#credits)

## Capabilities

- Detect a person and measure distance with a colour and depth camera.
- Turn and tilt the head to follow a person while holding a conversation.
- Wake when “Kepler” is among the first three words.
- Switch between English and German and give short German corrections.
- Answer questions about the live camera view.
- Sweep the room in five views.

![Voice, vision, motion and tool requests on the Jetson and in the cloud](docs/images/architecture.svg)

## Status

These are observations from individual runs in December 2026. Timing varies by session.

| Feature | Observation | Evidence |
|---|---|---|
| Person detection | 28.7 frames/s over 30 s. The detector found a person in 664 of 862 frames. | measured on the robot |
| Tracking with voice | In a 135.8 s run with a 30° pan cap, a target was present 97% of the time. Mean pan and tilt errors were 1.3° and 1.4°. | measured on the robot |
| Voice | Tested in English and German. Median time from sentence end to first sound was 1.37 s for 13 replies in a voice-only run. | measured on the robot |
| Video | A 60 s test sent 300 frames at 640 × 360 and closed cleanly. Another run fell back to audio. | measured on the robot |
| Room scan | Five views took 19.7 s. | measured on the robot |
| Pointer | Four calibration dots in 31 s. Two of six requests produced light in a later run. | measured on the robot |
| Interruptions | The speaker triggered the microphone and cut off replies. Disabled for the demo. | measured on the robot |
| Local face matching | 81 positive samples in one run. False matches remain unmeasured. | measured on the robot |
| Two-person tracking | Simulated crossings and missed observations. | software check only |
| Spoken enrollment and hand following | Physical accuracy still needs testing. | software check only |
| Startup at boot | The user service was installed and left disabled. | software check only |

## Data

**On the Jetson** the microphone array supplies processed audio. Silero finds speech. Kepler checks the returned transcript for its name. The Jetson aligns depth to colour, runs D-FINE-S, tracks people and controls the neck. Optional face matching uses local references.

**In the cloud** OpenAI transcribes idle speech clips, including clips without the wake word. Live sessions exchange audio and can send video. A detailed look sends pictures. Tool requests can include local context and results. The optional Gemini Live backend sends sound and pictures to Google. [Conversation and memory](docs/assistant.md) covers stored data.

## Hardware

[![Rotate the printed assembly and explore the parts](docs/images/kepler.gif)](https://aksingh1608.github.io/kepler/)

| Part | Build | Reference |
|---|---|---|
| Body | Black case, orange lid and printed mounts | [Nine STL files](hardware/stl) · [STEP files](hardware/step) · [Parts list](hardware/README.md) |
| Computer | NVIDIA Jetson Orin Nano Super, 8 GB | [Inside the case](docs/images/photos/inside-case.jpg) |
| Camera | Orbbec Gemini 335 | [Camera mount](docs/images/assembly/camera-head.png) |
| Motion | Two Waveshare ST3215 servos and Bus Servo Adapter (A) | [Servo board](docs/images/wiring/servo-board.png) · [Tilt coupling](docs/images/renders/tilt-coupling.png) |
| Audio | ReSpeaker Mic Array v2.0, PAM8403 and 27 mm speaker | [Microphone mount](docs/images/assembly/mic.png) |
| Pointer | Laserfuchs LFD650-0.4-12, ESP32-S3 and XY-MOS | [Tested wiring](docs/guides/laser.md) |
| Assembly | Mounts, fasteners and cables | [Part 1](docs/guides/Kepler_Part1_Assembly.pdf) · [Part 2](docs/guides/Kepler_Part2_Wiring.pdf) · [Wiring overview](docs/images/wiring/wiring-overview.png) |

![Design views showing the case, microphone mount and head](docs/images/renders/overview.png)

## Quick start

On a Linux laptop with Rust and Cargo, run these from the project root. Default builds need no camera, GPU, robot or cloud account.

```sh
cargo build --locked
cargo test --locked
cp -n config/kepler.example.toml config/kepler.toml
cargo run --locked -p kepler
```

The diagnostic page listens on `127.0.0.1:8080`. The laptop shows a camera placeholder. Stop with Ctrl-C.

For the robot, use matching clean checkouts at `~/Kepler`. See [Jetson setup](docs/jetson.md) for SDKs, cached dependencies, device registration and calibration. Keep motor power off and the pointer USB disconnected for the first check.

```sh
# On the idle Jetson
scripts/demo-build.sh

# On the laptop, after setting config/jetson.local
scripts/companion-demo.sh --check
scripts/full-test.sh --vision-local 420
```

The last command starts the Jetson camera. Read the [supervised procedure](docs/guides/companion-demo.md) before powered use. Running the demo without options enables motion and can light the laser.

## Safety and privacy

- This build limits pan to ±90° and tilt to 13° down and 39° up. Measure limits on each build. The head can move with nobody in view.
- The controller stops for low voltage below 11 V, a five-reading median of at least 60 °C or load over 40% for more than a second. A safety stop releases torque without parking. Check the release record for both axes.
- The module is listed as Class 1, 0.4 mW. Keep the beam away from eyes and animals. Camera checks can miss hazards. USB powers the emitter independently of 12 V. On unexpected motion, light or unconfirmed release, cut both supplies immediately.
- Get everyone’s consent before recording or sending audio or pictures. Keep credentials, logs, personal records and model files outside Git. A face match cannot identify a speaker.
- One 5½-minute run cost about US$0.38. Time, backend, transcription, pictures and delegated work affect the bill.

## Limits

Fast movement and occlusion can break a track. A close standing person can exceed the upward tilt limit. Low objects can be out of reach. Finger counts have been wrong. Video can drop on a slow connection.

The [roadmap](docs/project.md) includes checking two-person tracking, testing interruptions and measuring how camera delay affects faster head movement.

## Guides

| Guide | Contents |
|---|---|
| [Assembly PDF](docs/guides/Kepler_Part1_Assembly.pdf) | Printed parts and fasteners |
| [Wiring PDF](docs/guides/Kepler_Part2_Wiring.pdf) | Cable routes and first power checks |
| [Companion demo](docs/guides/companion-demo.md) | Supervised start and stop |
| [Stationary companion](docs/guides/companion-v2.md) | Design and earlier checks |
| [Vision checks](docs/guides/full-test.md) | Local and live camera tests |
| [Laser](docs/guides/laser.md) | Wiring, simulation and limits |
| [Shutdown review](docs/guides/shutdown-review.md) | Release evidence and failure cases |
| [Video test](docs/guides/video-test.md) | Standalone WebRTC test |
| [Video dependencies](docs/guides/video-test-dependencies.md) | Archive inventory |
| [Archive checksums](docs/guides/video-test-archives.sha256) | SHA-256 values |

## Research

A study is in preparation.

## Credits

D-FINE-S, SFace and MediaPipe Pose use Apache-2.0. Silero VAD and YuNet use MIT. Model weights are separate. See [camera setup](crates/eyes/README.md).

Tokio, Axum and the Orbbec and TensorRT Rust bindings use MIT. Serde, reqwest, ort, GStreamer Rust bindings, WebRTC and esp-hal offer MIT or Apache-2.0. Serialport and onnx-protobuf use MPL-2.0. The [vendored ICE library](vendor/webrtc-ice/KEPLER.md) retains its licences. See [dependency notices](docs/dependencies.md).

AI coding agents wrote the code under my direction. I tested it on the hardware. — Aryan Kumar Singh

## Licence

[MIT](LICENSE) · [Contributing](CONTRIBUTING.md) · [Security](SECURITY.md) · [Citation](CITATION.cff)
