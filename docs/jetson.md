# Jetson setup

The supervised run expects a commissioned robot. Start from the [parts and wiring](../hardware/README.md). Keep the service stopped and both supplies isolated during setup. Use matching clean checkouts of the public branch on the laptop and Jetson.

## Software and models

- Follow [camera setup](../crates/eyes/README.md) for the Orbbec SDK, CUDA, TensorRT and D-FINE-S. The build script expects Orbbec SDK 2.10.6 under ~/opt. The readiness check expects TensorRT 10.16.2 and a cached engine. Keep the matching wrapper. Never mix version 11 headers with version 10 libraries.
- Install ALSA utilities for arecord and aplay. The [video inventory](guides/video-test-dependencies.md) lists the GStreamer and WebRTC components. Build with the locked Rust dependencies cached. The build script works offline.
- Provide the Silero model and ONNX Runtime. Prepare YuNet, SFace and consenting owner references as described in the camera guide. The pose worker uses the OpenCV Zoo MediaPipe pose model. Model files stay local.
- Configure OpenAI credentials locally for wake transcription, live speech and picture tools. Keep credentials outside version control. The Gemini option also needs Google credentials.

## Local settings

Copy [the example](../config/kepler.example.toml) to config/kepler.toml only if the latter does not exist. Under ears, set the detector to silero, select the processed microphone channel and fill in the model and library paths. The tested array used six channels and channel zero. Use its playback device under mouth.

For the supervised build, enable video, owner_recognition and look under live only with consent. Keep a delegate model configured. Leave barge_in off. Record both USB serial numbers independently under devices. The camera serial is a reference. Set neck.device and laser.device to the matching full by-id paths. The USB product IDs alone cannot distinguish the adapters. See the [neck guide](../crates/neck/README.md) for commissioning. Never copy another build's travel limits.

On the laptop, copy config/jetson.example to config/jetson.local and replace the single line with your SSH destination, for example user@jetson-host. KEPLER_HOST overrides the file. The scripts use the existing SSH setup.

Run [the quick start](../README.md#quick-start). Check all reported failures before any powered operation. The supervised wrapper checks commit identity and binary hashes. Rebuild after source changes.
