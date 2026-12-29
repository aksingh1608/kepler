# eyes

Kepler's vision part. The camera is an Orbbec Gemini 335 depth camera on USB 3.

Camera code sits behind the `orbbec` cargo feature, which is off by default, so
the laptop build doesn't need the Orbbec SDK. Only enable the feature on the Jetson.

## Local owner recognition for the companion demo

The optional `owner` feature uses two OpenCV Zoo ONNX models. Both belong in
`models/owner/`, outside Git. Check the SHA-256 digests before loading.

| Model | License | Bytes | SHA-256 |
|---|---|---:|---|
| [face_detection_yunet_2023mar.onnx](https://github.com/opencv/opencv_zoo/tree/main/models/face_detection_yunet) | [MIT](https://github.com/opencv/opencv_zoo/blob/main/models/face_detection_yunet/LICENSE) | 232589 | `8f2383e4dd3cfbb4553ea8718107fc0423210dc964f9f4280604804ed2552fa4` |
| [face_recognition_sface_2021dec.onnx](https://github.com/opencv/opencv_zoo/tree/main/models/face_recognition_sface) | [Apache-2.0](https://github.com/opencv/opencv_zoo/blob/main/models/face_recognition_sface/LICENSE) | 38696353 | `0ba9fbfa01b5270c96627c4ef784da859931e02f04419c829e83484087c34e79` |

Keep one to five JPG or PNG photos in `private/Aryan/` with directory mode
0700. Every file is trusted as a separate view of Aryan. Each must contain
one detectable face. Use only photos selected by Aryan. The worker reads
them at startup and keeps the reference vectors in memory. Restart after
changing the photos. Neither photos nor models travel with a Git pull.

From the repository root, set `ORT_DYLIB_PATH` to the installed ONNX Runtime
shared library. These checks do not activate the camera, microphone or neck.

```sh
cargo run --offline --locked -p eyes --features owner --example owner_check -- --self-test
cargo run --offline --locked -p eyes --features owner --example owner_check -- --check-reference
```

On the Jetson the companion uses the same ONNX Runtime path as Silero.
Build with `cargo build --release -p kepler --features jetson,silero,owner --example companion_test`.
Omit `owner` to disable face processing. The worker samples the newest frame
up to four times per second. It requires a single matching face in three
consecutive samples and expires evidence after one second. The initial cosine
threshold of 0.50 needs evaluation with fresh owner and non-owner views.
The resized reference check measures repeatability only. A printed photo
could fool the matcher. It grants no permissions and cannot identify the
speaker. Follow selection remains geometric.

During active conversations Kepler may send a text hint about Aryan's
likely presence, the number of people, and approximate object names and
directions to OpenAI. Reference photos and face vectors stay local.
Under `[live]`, `object_notes = false` omits objects from automatic notes.
Separately, `look = true` allows one fresh colour frame and scene facts
to go to OpenAI per delegated look. It defaults to false. Idle speech clips
still go to OpenAI for wake transcription. Guest introductions are
conversational prompts within a live session. They do not wake the robot.

## Jetson setup (Orbbec SDK v2)

Tested on a Jetson Orin Nano with JetPack 7 (Jetson Linux R39.2.1, Ubuntu 24.04,
aarch64), Orbbec SDK v2.10.6 and Gemini 335 firmware 1.4.60.

We use the [`orbbec`](https://crates.io/crates/orbbec) crate, a safe Rust wrapper
around the SDK's C API. Its `orbbec-sys` dependency links against the prebuilt SDK.

1. Build tools. bindgen needs libclang:

   ```sh
   sudo apt install -y clang libclang-dev
   ```

2. Download the prebuilt arm64 SDK from the
   [OrbbecSDK_v2 releases](https://github.com/orbbec/OrbbecSDK_v2/releases) and
   unpack it into your home folder. Do not put it in the repo.

   ```sh
   mkdir -p ~/opt && cd ~/opt
   curl -LO https://github.com/orbbec/OrbbecSDK_v2/releases/download/v2.10.6/OrbbecSDK_v2.10.6_202609291004_575347c_linux_arm64.tar.gz
   tar xzf OrbbecSDK_v2.10.6_202609291004_575347c_linux_arm64.tar.gz
   mv OrbbecSDK_v2.10.6_202609291004_575347c_linux_arm64 OrbbecSDK_v2.10.6
   rm OrbbecSDK_v2.10.6_202609291004_575347c_linux_arm64.tar.gz
   ```

3. udev rules, so the camera works without root. Skip this if
   `/etc/udev/rules.d/99-obsensor-libusb.rules` already exists. Then unplug the
   camera and plug it back in.

   ```sh
   sudo ~/opt/OrbbecSDK_v2.10.6/shared/install_udev_rules.sh
   sudo udevadm control --reload-rules && sudo udevadm trigger
   ```

4. Tell the build where the SDK is. Add this line to `~/.bashrc`:

   ```sh
   export OB_SDK_ROOT=$HOME/opt/OrbbecSDK_v2.10.6
   ```

   `build.rs` embeds `$OB_SDK_ROOT/lib` as an rpath, so the examples find
   `libOrbbecSDK.so` at run time without `LD_LIBRARY_PATH`. If you change
   `OB_SDK_ROOT`, the next build picks up the new path.

## Camera test

```sh
cargo run -p eyes --example camera_test --features orbbec
```

This prints the camera's name, serial number and firmware version, plus the colour
and depth modes it used. Colour runs at 1280x720 and depth at 848x480, or the
closest supported modes. It streams for 10 seconds, printing the centre-pixel depth
once per second and the frame rate of each stream at the end. It then saves these
files in `captures/`:

- `colour.png`: one colour frame
- `depth16.png`: the raw depth as a 16-bit greyscale PNG (millimetres)
- `depth_colour.png`: the depth as a colour map. Red is near, blue is far,
  black means no reading.

The SDK writes its log to `Log/` in the current folder. Both `captures/` and
`Log/` are gitignored.

## Choose a detector

Set `detector = "dfine_s"` (default) or `detector = "rf_detr_small"` under
`[eyes]` in `config/kepler.toml`. Restart Kepler to switch. Both models run
locally. Each uses a different output index for the same COCO labels.

| Export | Config path key | RGB input | Logits per query |
|---|---|---|---|
| [D-FINE-S](https://huggingface.co/onnx-community/dfine_s_coco-ONNX) | `model` | 640 × 640 | 80 contiguous classes |
| [RF-DETR Small](https://huggingface.co/onnx-community/rfdetr_small-ONNX) | `rf_detr_model` | 512 × 512 | 91 slots with gaps |

The following commands fetch pinned FP32 ONNX Community exports from the
repository root. These files are gitignored, so repeat on each target machine.
Both exports take `pixel_values` as planar RGB scaled to [0,1] and produce
`pred_boxes` and `logits` for 300 queries. Other exporters may normalize
differently or include postprocessing.

```sh
mkdir -p models/dfine_s_coco models/rfdetr_small_coco
curl -fL https://huggingface.co/onnx-community/dfine_s_coco-ONNX/resolve/a3cf03147a9b86c78475139115c8ac142577352d/onnx/model.onnx -o models/dfine_s_coco/model.onnx
curl -fL https://huggingface.co/onnx-community/rfdetr_small-ONNX/resolve/63463b68b200177d1fea7015f11f3cebb0ba4eeb/onnx/model.onnx -o models/rfdetr_small_coco/model.onnx
sha256sum -c <<'CHECKSUMS'
cd8a49a945feda6d28c6304ae8ae85c2759ba1d78a5a83a22c5ce8db82ef7238  models/dfine_s_coco/model.onnx
121cc1476a7b69d865ca4bdc2bca59a3239020d227e4c3f35a811bef81aeb7f1  models/rfdetr_small_coco/model.onnx
CHECKSUMS
```

### Compare identical photos

Put unannotated JPEGs of representative objects and people under `captures/`.
For the laptop check, set `ORT_DYLIB_PATH` to the absolute path of the
[ONNX Runtime 1.23.2](https://github.com/microsoft/onnxruntime/releases/tag/v1.23.2)
shared library. The optional example runs both detectors with four CPU threads.

```sh
cargo run --release -p eyes --features onnx-test --example compare_detectors -- captures/*.jpg
```

The example prints boxes in original pixels and inference times after warm-up.
Use the same files on Jetson after setup below. Replay includes no depth.
A larger number of detections or higher confidence alone does not establish
accuracy. Check missed objects, incorrect labels and duplicate boxes against
the known scene. Tune confidence per detector after a baseline at 0.5.

## Jetson TensorRT test

The `detect` feature includes the camera SDK and the
[`tensorrt-infer`](https://crates.io/crates/tensorrt-infer) bindings.
The original D-FINE setup used JetPack 7 with TensorRT 10.16.2 and CUDA 13.2.
Use the development packages matching your runtime. For that setup install

```sh
sudo apt install libnvinfer-dev=10.16.2.10-1+cuda13.2 \
  libnvinfer-headers-dev=10.16.2.10-1+cuda13.2 \
  libnvinfer-safe-headers-dev=10.16.2.10-1+cuda13.2 \
  cuda-cudart-dev-13-2 cuda-crt-13-2 libnvinfer-bin=10.16.2.10-1+cuda13.2
```

The first run sets batch size 1 and fixes input and output dimensions on a
temporary copy, then uses `trtexec --fp16`. Expect a new build even if an old
D-FINE engine exists. Engines and build logs live next to the ONNX file.
Cache names include the file stem, detector and full TensorRT version.
Replacing the model with a newer file triggers a rebuild.

Replay the same photos without opening the camera, then run both live tests
with a stationary scene and identical power settings.

```sh
cargo run --release -p eyes --features detect --example detect_test -- dfine_s captures/*.jpg
cargo run --release -p eyes --features detect --example detect_test -- rf_detr_small captures/*.jpg
cargo run --release -p eyes --features detect --example detect_test -- dfine_s
cargo run --release -p eyes --features detect --example detect_test -- rf_detr_small
```

The live test runs for 20 seconds using the configured camera modes and threshold.
Once per second it prints labels, confidence and distance. Distance is the median
of nonzero depth readings in a 9×9 patch at the box centre. The summary includes

- the average and 95th-percentile inference time (upload, TensorRT and download)
- the end-to-end frames per second, and how long each step takes per frame
- the GPU load, sampled from `/sys/devices/platform/gpu.0/load`

It fails if the average GPU load is below 5%. TensorRT runs only on the GPU, so it
can't silently fall back to the CPU, and the load check confirms the GPU did the
work. It saves the busiest frame, with boxes, labels and distances drawn on, as
`captures/detect_dfine_s.png` or `captures/detect_rf_detr_small.png`.

The root `Cargo.toml` builds the `eyes` crate with `opt-level = 3` even in dev
builds. Unoptimised, the per-pixel resize took 140 ms per frame instead of 14 ms.

## Person test (follow-me)

```sh
cargo run --release -p eyes --features detect --example person_test -- 30
```

Runs the detector on the live colour stream for the given seconds (default 30)
and keeps only people. Once per second it prints the number of people, the
largest person's box, its centre as a fraction of the picture width and height,
the depth there (median of a 9x9 patch) and the frame rate. It saves three
frames with the boxes drawn in as `captures/person_1.png` .. `person_3.png`.
No servos are used.

Depth is aligned to colour pixel for pixel. The camera does it in hardware when
it accepts the chosen modes; for 1280x720 colour with 848x480 depth it does not,
so `Camera::aligned` runs the SDK's `Align` filter on the host (about 8 ms a
frame). The pipeline's software align mode does nothing in this SDK build.

## Live eyes in Kepler

With the kepler binary's `jetson` feature (it turns on `detect`), the camera and
detector run all the time while Kepler runs:

```sh
cargo run -p kepler --release --features jetson
```

They run on their own thread, because the SDK and TensorRT calls block. For each
frame the thread removes duplicate boxes (a weaker box with the same label is
dropped if its IoU with a stronger one is at least 0.5, or if 85% of it lies
inside it). It then sends `Event::Detections` on the bus (label, confidence, box,
distance in mm, capture time) and puts the frame in the sight watch channel from
`kepler-core`. Frames never go on the bus. The `screen` part serves the live
picture on `http://127.0.0.1:8080/` by default (see the root README for SSH forwarding). Camera modes, the model path and the
confidence threshold are in the `[eyes]` section of `config/kepler.toml`.

Without the feature (the laptop build), the part logs "camera disabled" and the
page shows a placeholder.
