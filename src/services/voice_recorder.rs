use std::fs;
use std::path::Path;
use std::path::PathBuf;
use std::sync::atomic::AtomicU64;
use std::sync::atomic::Ordering;
use std::sync::mpsc;
use std::sync::Arc;
use std::sync::Mutex;
use std::thread::JoinHandle;
use std::time::Duration;
use std::time::Instant;

use gst::prelude::*;
use gtk::glib;
use thiserror::Error;

use crate::utils;

pub(crate) use tg_foundation::waveform::encode_waveform_5bit as pack_waveform;

const MIN_DB: f64 = -60.0;
const EOS_WAIT_TIMEOUT: Duration = Duration::from_secs(3);
const BUS_POLL_INTERVAL: Duration = Duration::from_millis(50);
const STARTUP_CHECK_TIMEOUT: Duration = Duration::from_millis(120);

static RECORDING_COUNTER: AtomicU64 = AtomicU64::new(1);

#[derive(Debug, Error)]
pub(crate) enum VoiceRecorderError {
    #[error("Failed to start GStreamer audio recorder: {0}")]
    SpawnFailed(String),
    #[error("Recorded voice note file is missing or empty")]
    EmptyRecording,
}

#[derive(Debug, Clone)]
pub(crate) struct RecordedVoiceNote {
    pub path: PathBuf,
    pub duration_secs: i32,
    pub waveform_base64: String,
}

enum RecorderCommand {
    Stop {
        reply: mpsc::Sender<()>,
    },
    Cancel {
        remove_path: Option<PathBuf>,
    },
}

/// Manages an in-process GStreamer pipeline recording a mono Opus/OGG voice note
/// while collecting live amplitude levels for TDLib's 5-bit waveform representation.
pub(crate) struct VoiceRecorder {
    ctrl_tx: Option<mpsc::Sender<RecorderCommand>>,
    worker_handle: Option<JoinHandle<()>>,
    samples: Arc<Mutex<Vec<f64>>>,
    latest_level_bits: Arc<AtomicU64>,
    output_path: PathBuf,
    started_at: Instant,
    keep_file: bool,
    cleaned_up: bool,
}

impl std::fmt::Debug for VoiceRecorder {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("VoiceRecorder")
            .field("output_path", &self.output_path)
            .field("elapsed_secs", &self.elapsed_secs())
            .finish()
    }
}

impl VoiceRecorder {
    /// Starts recording using `pipewiresrc`, automatically falling back to `autoaudiosrc`
    /// if `pipewiresrc` fails to start.
    pub(crate) fn start() -> Result<Self, VoiceRecorderError> {
        let output_path = next_recording_path();
        Self::start_to_path(output_path)
    }

    pub(crate) fn start_to_path(output_path: PathBuf) -> Result<Self, VoiceRecorderError> {
        gst::init()
            .map_err(|e| VoiceRecorderError::SpawnFailed(format!("gst::init failed: {e}")))?;

        let sources = ["pipewiresrc", "autoaudiosrc"];
        let mut last_err = None;

        for source in sources {
            match start_pipeline_with_source(source, &output_path) {
                Ok((pipeline, bus)) => {
                    let samples = Arc::new(Mutex::new(Vec::new()));
                    let latest_level_bits = Arc::new(AtomicU64::new(0.0_f64.to_bits()));
                    let (ctrl_tx, ctrl_rx) = mpsc::channel();

                    let samples_ref = Arc::clone(&samples);
                    let level_bits_ref = Arc::clone(&latest_level_bits);
                    let worker_handle = std::thread::Builder::new()
                        .name("voice-recorder-gst".into())
                        .spawn(move || {
                            run_recorder_worker(
                                pipeline,
                                bus,
                                ctrl_rx,
                                samples_ref,
                                level_bits_ref,
                            );
                        })
                        .map_err(|e| {
                            let _ = fs::remove_file(&output_path);
                            VoiceRecorderError::SpawnFailed(format!(
                                "failed to spawn recorder worker thread: {e}"
                            ))
                        })?;

                    return Ok(Self {
                        ctrl_tx: Some(ctrl_tx),
                        worker_handle: Some(worker_handle),
                        samples,
                        latest_level_bits,
                        output_path,
                        started_at: Instant::now(),
                        keep_file: false,
                        cleaned_up: false,
                    });
                }
                Err(err) => {
                    log::info!("VoiceRecorder source '{source}' failed ({err}), trying fallback");
                    last_err = Some(err);
                }
            }
        }

        Err(VoiceRecorderError::SpawnFailed(last_err.unwrap_or_else(
            || "no working audio source found".to_string(),
        )))
    }

    pub(crate) fn elapsed_secs(&self) -> u64 {
        self.started_at.elapsed().as_secs()
    }

    /// Returns the most recently observed normalized amplitude level in `[0.0, 1.0]`.
    pub(crate) fn latest_level(&self) -> f64 {
        f64::from_bits(self.latest_level_bits.load(Ordering::Relaxed))
    }

    /// Stops recording gracefully by sending EOS to the pipeline, waiting on the
    /// worker thread for EOS/teardown, and finalizing the OGG/Opus file.
    pub(crate) fn stop(mut self) -> Result<RecordedVoiceNote, VoiceRecorderError> {
        let elapsed = self.started_at.elapsed();
        self.cleaned_up = true;

        if let Some(ctrl_tx) = self.ctrl_tx.take() {
            let (reply_tx, reply_rx) = mpsc::channel();
            if ctrl_tx.send(RecorderCommand::Stop { reply: reply_tx }).is_ok() {
                let _ = reply_rx.recv();
            }
        }
        if let Some(handle) = self.worker_handle.take() {
            let _ = handle.join();
        }

        let metadata = fs::metadata(&self.output_path).map_err(|_| {
            let _ = fs::remove_file(&self.output_path);
            VoiceRecorderError::EmptyRecording
        })?;
        if metadata.len() == 0 {
            let _ = fs::remove_file(&self.output_path);
            return Err(VoiceRecorderError::EmptyRecording);
        }

        let collected = self
            .samples
            .lock()
            .map(|guard| guard.clone())
            .unwrap_or_default();

        let duration_secs = elapsed.as_secs().max(1) as i32;
        let waveform = pack_waveform(&collected);
        let waveform_base64 = glib::base64_encode(&waveform).to_string();

        self.keep_file = true;
        Ok(RecordedVoiceNote {
            path: self.output_path.clone(),
            duration_secs,
            waveform_base64,
        })
    }

    /// Cancels recording asynchronously off the main thread and removes the temp file.
    pub(crate) fn cancel(mut self) {
        self.keep_file = false;
        self.cleaned_up = true;
        self.signal_async_cancel(true);
    }

    fn signal_async_cancel(&mut self, remove_file: bool) {
        let remove_path = remove_file.then(|| self.output_path.clone());
        if let Some(ctrl_tx) = self.ctrl_tx.take() {
            if let Err(mpsc::SendError(RecorderCommand::Cancel {
                remove_path: Some(path),
            })) = ctrl_tx.send(RecorderCommand::Cancel { remove_path })
            {
                spawn_file_removal(path);
            }
        } else if let Some(path) = remove_path {
            spawn_file_removal(path);
        }
        // Detach the worker thread so cancel()/Drop never blocks the GTK main thread.
        self.worker_handle.take();
    }
}

impl Drop for VoiceRecorder {
    fn drop(&mut self) {
        if !self.cleaned_up {
            self.cleaned_up = true;
            self.signal_async_cancel(!self.keep_file);
        }
    }
}

fn spawn_file_removal(path: PathBuf) {
    let _ = std::thread::Builder::new()
        .name("voice-recorder-cleanup".into())
        .spawn(move || {
            let _ = fs::remove_file(path);
        });
}

fn build_pipeline(source_name: &str, output_path: &Path) -> Result<gst::Pipeline, String> {
    let pipeline = gst::Pipeline::new();

    let source = gst::ElementFactory::make(source_name)
        .build()
        .map_err(|e| format!("missing element '{source_name}': {e}"))?;
    let audioconvert = gst::ElementFactory::make("audioconvert")
        .build()
        .map_err(|e| format!("missing element 'audioconvert': {e}"))?;
    let audioresample = gst::ElementFactory::make("audioresample")
        .build()
        .map_err(|e| format!("missing element 'audioresample': {e}"))?;
    let mono_caps = gst::Caps::builder("audio/x-raw")
        .field("channels", 1i32)
        .build();
    let capsfilter = gst::ElementFactory::make("capsfilter")
        .property("caps", &mono_caps)
        .build()
        .map_err(|e| format!("missing element 'capsfilter': {e}"))?;
    let level = gst::ElementFactory::make("level")
        .property("interval", 100_000_000u64)
        .property("post-messages", true)
        .build()
        .map_err(|e| format!("missing element 'level': {e}"))?;
    let opusenc = gst::ElementFactory::make("opusenc")
        .build()
        .map_err(|e| format!("missing element 'opusenc': {e}"))?;
    let oggmux = gst::ElementFactory::make("oggmux")
        .build()
        .map_err(|e| format!("missing element 'oggmux': {e}"))?;
    let location = output_path.to_string_lossy().into_owned();
    let filesink = gst::ElementFactory::make("filesink")
        .property("location", &location)
        .build()
        .map_err(|e| format!("missing element 'filesink': {e}"))?;

    pipeline
        .add_many([
            &source,
            &audioconvert,
            &audioresample,
            &capsfilter,
            &level,
            &opusenc,
            &oggmux,
            &filesink,
        ])
        .map_err(|e| format!("failed to add pipeline elements: {e}"))?;

    gst::Element::link_many([
        &source,
        &audioconvert,
        &audioresample,
        &capsfilter,
        &level,
        &opusenc,
        &oggmux,
        &filesink,
    ])
    .map_err(|e| format!("failed to link pipeline elements with '{source_name}': {e}"))?;

    Ok(pipeline)
}

fn start_pipeline_with_source(
    source_name: &str,
    output_path: &Path,
) -> Result<(gst::Pipeline, gst::Bus), String> {
    let pipeline = build_pipeline(source_name, output_path)?;
    let bus = pipeline
        .bus()
        .ok_or_else(|| format!("pipeline for '{source_name}' has no bus"))?;

    if let Err(err) = pipeline.set_state(gst::State::Ready) {
        let _ = pipeline.set_state(gst::State::Null);
        let _ = fs::remove_file(output_path);
        return Err(format!("{source_name} failed Ready transition: {err}"));
    }

    if let Err(err) = pipeline.set_state(gst::State::Playing) {
        let _ = pipeline.set_state(gst::State::Null);
        let _ = fs::remove_file(output_path);
        return Err(format!("{source_name} failed Playing transition: {err}"));
    }

    let (state_res, _cur, _pending) =
        pipeline.state(Some(gst::ClockTime::from_mseconds(STARTUP_CHECK_TIMEOUT.as_millis() as u64)));
    let bus_error = bus.pop_filtered(&[gst::MessageType::Error]);

    if state_res.is_err() || bus_error.is_some() {
        let detail = bus_error
            .and_then(|msg| match msg.view() {
                gst::MessageView::Error(err) => Some(err.error().to_string()),
                _ => None,
            })
            .unwrap_or_else(|| format!("state change returned {state_res:?}"));
        let _ = pipeline.set_state(gst::State::Null);
        let _ = fs::remove_file(output_path);
        return Err(format!("{source_name} startup error: {detail}"));
    }

    Ok((pipeline, bus))
}

fn run_recorder_worker(
    pipeline: gst::Pipeline,
    bus: gst::Bus,
    ctrl_rx: mpsc::Receiver<RecorderCommand>,
    samples: Arc<Mutex<Vec<f64>>>,
    latest_level_bits: Arc<AtomicU64>,
) {
    let poll_time = gst::ClockTime::from_mseconds(BUS_POLL_INTERVAL.as_millis() as u64);
    let mut errored = false;

    loop {
        let cmd = if errored {
            match ctrl_rx.recv() {
                Ok(cmd) => Some(cmd),
                Err(_) => Some(RecorderCommand::Cancel { remove_path: None }),
            }
        } else {
            match ctrl_rx.try_recv() {
                Ok(cmd) => Some(cmd),
                Err(mpsc::TryRecvError::Disconnected) => {
                    Some(RecorderCommand::Cancel { remove_path: None })
                }
                Err(mpsc::TryRecvError::Empty) => None,
            }
        };

        if let Some(cmd) = cmd {
            match cmd {
                RecorderCommand::Stop { reply } => {
                    if !errored {
                        let _ = pipeline.send_event(gst::event::Eos::new());
                        let deadline = Instant::now() + EOS_WAIT_TIMEOUT;
                        while Instant::now() < deadline {
                            let remaining = deadline.saturating_duration_since(Instant::now());
                            let step_ms = remaining.min(BUS_POLL_INTERVAL).as_millis().max(1) as u64;
                            let Some(msg) = bus.timed_pop(gst::ClockTime::from_mseconds(step_ms))
                            else {
                                continue;
                            };
                            match msg.view() {
                                gst::MessageView::Element(_) => {
                                    record_level_from_message(&msg, &samples, &latest_level_bits);
                                }
                                gst::MessageView::Eos(_) => break,
                                gst::MessageView::Error(err) => {
                                    log::warn!(
                                        "VoiceRecorder error during EOS flush: {} ({:?})",
                                        err.error(),
                                        err.debug()
                                    );
                                    break;
                                }
                                _ => {}
                            }
                        }
                    }
                    let _ = pipeline.set_state(gst::State::Null);
                    let _ = reply.send(());
                    return;
                }
                RecorderCommand::Cancel { remove_path } => {
                    let _ = pipeline.set_state(gst::State::Null);
                    if let Some(path) = remove_path {
                        let _ = fs::remove_file(path);
                    }
                    return;
                }
            }
        }

        if let Some(msg) = bus.timed_pop(poll_time) {
            match msg.view() {
                gst::MessageView::Element(_) => {
                    record_level_from_message(&msg, &samples, &latest_level_bits);
                }
                gst::MessageView::Error(err) => {
                    log::warn!(
                        "VoiceRecorder pipeline error: {} ({:?})",
                        err.error(),
                        err.debug()
                    );
                    errored = true;
                    let _ = pipeline.set_state(gst::State::Null);
                }
                gst::MessageView::Eos(_) => {
                    errored = true;
                }
                _ => {}
            }
        }
    }
}

fn record_level_from_message(
    msg: &gst::Message,
    samples: &Arc<Mutex<Vec<f64>>>,
    latest_level_bits: &Arc<AtomicU64>,
) {
    let Some(structure) = msg.structure() else {
        return;
    };
    if let Some(level) = extract_level_from_structure(structure) {
        latest_level_bits.store(level.to_bits(), Ordering::Relaxed);
        if let Ok(mut guard) = samples.lock() {
            guard.push(level);
        }
    }
}

pub(crate) fn extract_level_from_structure(structure: &gst::StructureRef) -> Option<f64> {
    if structure.name() != "level" {
        return None;
    }
    let db = extract_max_db_from_field(structure, "rms")
        .or_else(|| extract_max_db_from_field(structure, "peak"))?;
    Some(db_to_normalized(db))
}

fn extract_max_db_from_field(structure: &gst::StructureRef, field: &str) -> Option<f64> {
    if let Ok(Some(arr)) = structure.get::<Option<gst::glib::ValueArray>>(field) {
        return max_db_from_values(arr.iter());
    }
    if let Ok(arr) = structure.get::<gst::ArrayRef>(field) {
        return max_db_from_values(arr.iter().map(|v| &**v));
    }
    None
}

fn max_db_from_values<'a>(values: impl IntoIterator<Item = &'a gst::glib::Value>) -> Option<f64> {
    values
        .into_iter()
        .filter_map(|v| v.get::<f64>().ok())
        .filter(|v| !v.is_nan())
        .reduce(f64::max)
}

fn next_recording_path() -> PathBuf {
    let base_dir = utils::temp_dir()
        .cloned()
        .unwrap_or_else(std::env::temp_dir);
    let seq = RECORDING_COUNTER.fetch_add(1, Ordering::Relaxed);
    let pid = std::process::id();
    base_dir.join(format!("voice-note-{pid}-{seq}.ogg"))
}

/// Converts a dBFS level (typically `[-60.0, 0.0]`) to a perceptual `[0.0, 1.0]` amplitude.
pub(crate) fn db_to_normalized(db: f64) -> f64 {
    if !db.is_finite() || db <= MIN_DB {
        return 0.0;
    }
    if db >= 0.0 {
        return 1.0;
    }
    ((db - MIN_DB) / (-MIN_DB)).clamp(0.0, 1.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn db_to_normalized_clamps_range() {
        assert_eq!(db_to_normalized(f64::NEG_INFINITY), 0.0);
        assert_eq!(db_to_normalized(f64::NAN), 0.0);
        assert_eq!(db_to_normalized(-75.0), 0.0);
        assert_eq!(db_to_normalized(-60.0), 0.0);
        assert!((db_to_normalized(-30.0) - 0.5).abs() < 1e-6);
        assert!((db_to_normalized(-15.0) - 0.75).abs() < 1e-6);
        assert_eq!(db_to_normalized(0.0), 1.0);
        assert_eq!(db_to_normalized(3.5), 1.0);
    }

    #[test]
    fn extract_level_from_structure_handles_rms_and_peak_arrays() {
        gst::init().expect("gst::init in test");

        let mono = gst::Structure::builder("level")
            .field("rms", gst::Array::new([-30.0f64]))
            .field("peak", gst::Array::new([-12.0f64]))
            .build();
        let val = extract_level_from_structure(&mono).expect("mono rms");
        assert!((val - 0.5).abs() < 1e-6);

        let stereo = gst::Structure::builder("level")
            .field("rms", gst::Array::new([-45.0f64, -15.0f64]))
            .field("peak", gst::Array::new([-10.0f64, -6.0f64]))
            .build();
        let val_stereo = extract_level_from_structure(&stereo).expect("stereo rms");
        assert!((val_stereo - 0.75).abs() < 1e-6);

        let peak_only = gst::Structure::builder("level")
            .field("peak", gst::Array::new([-6.0f64]))
            .build();
        let val_peak = extract_level_from_structure(&peak_only).expect("peak fallback");
        assert!((val_peak - 0.9).abs() < 1e-6);

        let silence = gst::Structure::builder("level")
            .field("rms", gst::Array::new([f64::NEG_INFINITY]))
            .build();
        assert_eq!(extract_level_from_structure(&silence), Some(0.0));

        let unrelated = gst::Structure::builder("other")
            .field("rms", gst::Array::new([-10.0f64]))
            .build();
        assert_eq!(extract_level_from_structure(&unrelated), None);
    }
}
