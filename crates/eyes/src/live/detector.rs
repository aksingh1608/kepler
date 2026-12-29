//! TensorRT runtime shared by live vision and the detector benchmark.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;
use std::time::Duration;

use crate::detector::{Detector, QUERIES};
use anyhow::{Context as _, Result, bail, ensure};
use kepler_core::{Detection, DetectorKind, EyesConfig};
use tensorrt_infer::{CudaBuffer, CudaStream, TrtContext, TrtDataType, TrtEngine};

/// Loads the selected TensorRT engine, building and caching it if needed.
pub fn load_engine(config: &EyesConfig, stop: &AtomicBool) -> Result<TrtEngine> {
    load(config, stop, true)
}
pub(super) fn load(config: &EyesConfig, stop: &AtomicBool, allow_build: bool) -> Result<TrtEngine> {
    let trt_version = loaded_tensorrt_version()?;
    let engine_path = engine_path(config, &trt_version, stop, allow_build)?;
    let engine = TrtEngine::from_file(
        engine_path
            .to_str()
            .context("engine path is not valid UTF-8")?,
    )
    .with_context(|| format!("loading {}", engine_path.display()))?;
    tracing::info!(
        "detector: TensorRT {trt_version} on the GPU, engine {}",
        engine_path.display()
    );
    Ok(engine)
}

/// An execution context for the engine, its GPU buffers and host copies of
/// its tensors. Borrows the engine so the engine outlives the context.
pub struct Model<'a> {
    detector: Detector,
    context: TrtContext,
    stream: CudaStream,
    buffers: Vec<CudaBuffer>,
    input_index: usize,
    logits_index: usize,
    boxes_index: usize,
    input: Vec<f32>,
    logits: Vec<f32>,
    boxes: Vec<f32>,
    _engine: &'a TrtEngine,
}

impl<'a> Model<'a> {
    pub fn new(engine: &'a TrtEngine, kind: DetectorKind) -> Result<Self> {
        let detector = Detector(kind);
        let side = detector.side();
        let bindings = engine.bindings();
        ensure!(bindings.len() == 3, "expected exactly three tensors");
        let find = |name: &str, dims: &[i32]| -> Result<usize> {
            let i = bindings
                .iter()
                .position(|b| b.name == name)
                .with_context(|| format!("engine has no tensor called {name}"))?;
            let b = &bindings[i];
            ensure!(
                b.is_input == (name == "pixel_values")
                    && b.dims == dims
                    && b.data_type == TrtDataType::Float,
                "tensor {name} is {:?} {:?}, expected {dims:?} f32",
                b.dims,
                b.data_type
            );
            Ok(i)
        };
        let input_index = find("pixel_values", &[1, 3, side as i32, side as i32])?;
        let logits_index = find("logits", &[1, QUERIES as i32, detector.classes() as i32])?;
        let boxes_index = find("pred_boxes", &[1, QUERIES as i32, 4])?;
        let buffers = bindings
            .iter()
            .map(|b| CudaBuffer::new(b.byte_size))
            .collect::<Result<_, _>>()?;
        Ok(Self {
            detector,
            context: engine.create_context()?,
            stream: CudaStream::new()?,
            buffers,
            input_index,
            logits_index,
            boxes_index,
            input: vec![0.0; 3 * side * side],
            logits: vec![0.0; QUERIES * detector.classes()],
            boxes: vec![0.0; QUERIES * 4],
            _engine: engine,
        })
    }

    /// Resizes a packed RGB image into the model's input.
    pub fn set_input(&mut self, rgb: &[u8], w: u32, h: u32) -> Result<()> {
        self.detector.preprocess(rgb, w, h, &mut self.input)
    }

    /// Uploads the input, runs the engine and downloads the outputs.
    pub fn infer(&mut self) -> Result<()> {
        let stream = &self.stream;
        self.buffers[self.input_index].copy_from_host(bytemuck::cast_slice(&self.input), stream)?;
        let mut pointers: Vec<_> = self.buffers.iter().map(CudaBuffer::as_ptr).collect();
        self.context.enqueue(&mut pointers, stream)?;
        self.buffers[self.logits_index]
            .copy_to_host(bytemuck::cast_slice_mut(&mut self.logits), stream)?;
        self.buffers[self.boxes_index]
            .copy_to_host(bytemuck::cast_slice_mut(&mut self.boxes), stream)?;
        stream.synchronize()?;
        Ok(())
    }

    /// Objects above `min_confidence`, in pixels of a `w`x`h` image, with no
    /// distance yet. May contain duplicates.
    pub fn detections(&self, w: u32, h: u32, min_confidence: f32) -> Result<Vec<Detection>> {
        self.detector
            .decode(&self.logits, &self.boxes, w, h, min_confidence)
    }
}

/// Returns the version of the TensorRT library this process loaded, such as
/// "10.16.2", read from the library's file name.
fn loaded_tensorrt_version() -> Result<String> {
    let maps = fs::read_to_string("/proc/self/maps")?;
    maps.lines()
        .filter_map(|line| line.split_once("/libnvinfer.so.").map(|(_, v)| v.trim()))
        .find(|v| v.split('.').count() == 3)
        .map(str::to_string)
        .context("libnvinfer.so is not loaded")
}

/// Metadata only. No CUDA context, deserialization or engine build.
pub fn check_cached(config: &EyesConfig) -> Result<String> {
    let version = loaded_tensorrt_version()?;
    ensure!(version == "10.16.2", "unexpected TensorRT runtime");
    let file = engine_path(config, &version, &AtomicBool::new(false), false)?;
    ensure!(file.metadata()?.len() > 0, "empty cached engine");
    Ok(version)
}

/// Returns the cached engine for this TensorRT version, building it with
/// `trtexec` first if needed. Engines only load in the TensorRT version that
/// built them, so the version is part of the file name.
fn engine_path(
    config: &EyesConfig,
    trt_version: &str,
    stop: &AtomicBool,
    allow_build: bool,
) -> Result<PathBuf> {
    let major_minor = trt_version
        .rsplit_once('.')
        .map_or(trt_version, |(mm, _)| mm);
    let onnx = config.model_path();
    let model_dir = onnx.parent().unwrap_or(Path::new("."));
    let name = config.detector.name();
    let stem = onnx
        .file_stem()
        .and_then(|s| s.to_str())
        .context("invalid model filename")?;
    let engine = model_dir.join(format!("{stem}_{name}_fixed_fp16_trt{trt_version}.engine"));
    if engine.is_file()
        && onnx.is_file()
        && engine.metadata()?.modified()? >= onnx.metadata()?.modified()?
    {
        return Ok(engine);
    }
    ensure!(
        allow_build,
        "read-only check requires an up-to-date cached TensorRT engine"
    );
    ensure!(
        onnx.exists(),
        "{} not found: see crates/eyes/README.md",
        onnx.display()
    );

    let help = Command::new("trtexec")
        .arg("--help")
        .output()
        .context("running trtexec (is libnvinfer-bin installed?)")?;
    let help = String::from_utf8_lossy(&help.stdout);
    let trtexec_version = help
        .split_once("[TensorRT v")
        .and_then(|(_, rest)| rest.split(']').next())
        .and_then(|v| v.parse::<u32>().ok())
        .map(|v| format!("{}.{}", v / 10000, v / 100 % 100))
        .context("could not read the trtexec version")?;
    ensure!(
        trtexec_version == major_minor,
        "trtexec is TensorRT {trtexec_version} but this program uses TensorRT {major_minor}; \
         an engine built by it would not load. Install the matching trtexec (see README.md)"
    );

    tracing::warn!(
        "building {} with trtexec, this can take several minutes",
        engine.display()
    );
    let log = engine.with_extension("build.log");
    let pid = std::process::id();
    let fixed = engine.with_extension(format!("{pid}.onnx"));
    let partial = engine.with_extension(format!("{pid}.partial"));
    fs::write(&fixed, Detector(config.detector).fixed_onnx(onnx)?)?;
    let _cleanup = BuildFiles([fixed.clone(), partial.clone()]);
    let mut child = Command::new("trtexec")
        .arg(format!("--onnx={}", fixed.display()))
        .arg("--fp16")
        .arg(format!("--saveEngine={}", partial.display()))
        .stdout(fs::File::create(&log)?)
        .stderr(fs::File::create(log.with_extension("err.log"))?)
        .spawn()
        .context("starting trtexec")?;
    let status = loop {
        if let Some(status) = child.try_wait()? {
            break status;
        }
        if stop.load(Ordering::Relaxed) {
            let _ = child.kill();
            let _ = child.wait();
            bail!("engine build cancelled");
        }
        thread::sleep(Duration::from_millis(200));
    };
    ensure!(status.success(), "trtexec failed, see {}", log.display());
    fs::rename(&partial, &engine)?;
    Ok(engine)
}

struct BuildFiles([PathBuf; 2]);

impl Drop for BuildFiles {
    fn drop(&mut self) {
        for file in &self.0 {
            let _ = fs::remove_file(file);
        }
    }
}
