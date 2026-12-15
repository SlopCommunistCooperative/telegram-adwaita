use std::fs;
use std::io::BufRead;
use std::io::BufReader;
use std::path::Path;
use std::path::PathBuf;
use std::process::Child;
use std::process::Command;
use std::process::Stdio;
use std::sync::atomic::AtomicU64;
use std::sync::atomic::Ordering;
use std::sync::Arc;
use std::sync::Mutex;
use std::thread::JoinHandle;
use std::time::Duration;
use std::time::Instant;

use gtk::glib;
use thiserror::Error;

use crate::utils;

const MAX_WAVEFORM_SAMPLES: usize = 100;
const MIN_DB: f64 = -60.0;
const EOS_WAIT_TIMEOUT: Duration = Duration::from_secs(3);

#[cfg(unix)]
const SIGINT: i32 = 2;

#[cfg(unix)]
extern "C" {
    fn kill(pid: i32, sig: i32) -> i32;
}

static RECORDING_COUNTER: AtomicU64 = AtomicU64::new(1);

#[derive(Debug, Error)]
pub(crate) enum VoiceRecorderError {
    #[error("Failed to start gst-launch-1.0 audio recorder: {0}")]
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

/// Manages a `gst-launch-1.0` child process recording a mono Opus/OGG voice note
/// while collecting live amplitude levels for TDLib's 5-bit waveform representation.
pub(crate) struct VoiceRecorder {
    child: Option<Child>,
    reader_handle: Option<JoinHandle<()>>,
    samples: Arc<Mutex<Vec<f64>>>,
    output_path: PathBuf,
    started_at: Instant,
    keep_file: bool,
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
        let sources = ["pipewiresrc", "autoaudiosrc"];
        let mut last_err = None;

        for source in sources {
            match Self::spawn_with_source(source, &output_path) {
                Ok(mut child) => {
                    // Brief startup check so immediate pipeline failures (e.g. missing PipeWire
                    // session) trigger the automatic `autoaudiosrc` fallback cleanly.
                    std::thread::sleep(Duration::from_millis(80));
                    match child.try_wait() {
                        Ok(Some(status)) => {
                            let _ = fs::remove_file(&output_path);
                            last_err =
                                Some(format!("{source} exited immediately with status {status}"));
                            log::info!(
                                "VoiceRecorder source '{source}' exited early ({status}), trying fallback"
                            );
                            continue;
                        }
                        Ok(None) => {
                            let samples = Arc::new(Mutex::new(Vec::new()));
                            let reader_handle = child.stdout.take().map(|stdout| {
                                let samples_ref = Arc::clone(&samples);
                                std::thread::spawn(move || {
                                    let reader = BufReader::new(stdout);
                                    for line in reader.lines().map_while(Result::ok) {
                                        if let Some(level) = parse_level_line(&line) {
                                            if let Ok(mut guard) = samples_ref.lock() {
                                                guard.push(level);
                                            }
                                        }
                                    }
                                })
                            });

                            return Ok(Self {
                                child: Some(child),
                                reader_handle,
                                samples,
                                output_path,
                                started_at: Instant::now(),
                                keep_file: false,
                            });
                        }
                        Err(e) => {
                            let _ = child.kill();
                            let _ = child.wait();
                            let _ = fs::remove_file(&output_path);
                            last_err = Some(format!("failed checking {source} status: {e}"));
                        }
                    }
                }
                Err(e) => {
                    last_err = Some(format!("{source}: {e}"));
                }
            }
        }

        Err(VoiceRecorderError::SpawnFailed(last_err.unwrap_or_else(
            || "no working audio source found".to_string(),
        )))
    }

    fn spawn_with_source(source: &str, output_path: &Path) -> std::io::Result<Child> {
        let location_arg = format!("location={}", output_path.display());
        Command::new("gst-launch-1.0")
            .env("LC_ALL", "C")
            .args([
                "-e",
                "-m",
                source,
                "!",
                "audioconvert",
                "!",
                "audioresample",
                "!",
                "audio/x-raw,channels=1",
                "!",
                "level",
                "interval=100000000",
                "!",
                "opusenc",
                "!",
                "oggmux",
                "!",
                "filesink",
                &location_arg,
            ])
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
    }

    pub(crate) fn elapsed_secs(&self) -> u64 {
        self.started_at.elapsed().as_secs()
    }

    /// Returns the most recently observed normalized amplitude level in `[0.0, 1.0]`.
    pub(crate) fn latest_level(&self) -> f64 {
        self.samples
            .lock()
            .ok()
            .and_then(|s| s.last().copied())
            .unwrap_or(0.0)
    }

    /// Stops recording gracefully with `SIGINT` so `gst-launch-1.0 -e` sends EOS
    /// and finalizes the OGG/Opus headers and duration.
    pub(crate) fn stop(mut self) -> Result<RecordedVoiceNote, VoiceRecorderError> {
        let elapsed = self.started_at.elapsed();
        self.stop_child(true);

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

    /// Cancels recording immediately and removes the temporary file.
    pub(crate) fn cancel(mut self) {
        self.keep_file = false;
        self.stop_child(false);
        let _ = fs::remove_file(&self.output_path);
    }

    fn stop_child(&mut self, graceful_eos: bool) {
        if let Some(mut child) = self.child.take() {
            if graceful_eos {
                send_sigint(&child);
                let deadline = Instant::now() + EOS_WAIT_TIMEOUT;
                loop {
                    match child.try_wait() {
                        Ok(Some(_)) => break,
                        Ok(None) => {
                            if Instant::now() >= deadline {
                                let _ = child.kill();
                                let _ = child.wait();
                                break;
                            }
                            std::thread::sleep(Duration::from_millis(25));
                        }
                        Err(_) => {
                            let _ = child.kill();
                            let _ = child.wait();
                            break;
                        }
                    }
                }
            } else {
                let _ = child.kill();
                let _ = child.wait();
            }
        }

        if let Some(handle) = self.reader_handle.take() {
            let _ = handle.join();
        }
    }
}

impl Drop for VoiceRecorder {
    fn drop(&mut self) {
        self.stop_child(false);
        if !self.keep_file {
            let _ = fs::remove_file(&self.output_path);
        }
    }
}

fn next_recording_path() -> PathBuf {
    let base_dir = utils::temp_dir()
        .cloned()
        .unwrap_or_else(std::env::temp_dir);
    let seq = RECORDING_COUNTER.fetch_add(1, Ordering::Relaxed);
    let pid = std::process::id();
    base_dir.join(format!("voice-note-{pid}-{seq}.ogg"))
}

#[cfg(unix)]
fn send_sigint(child: &Child) {
    let pid = child.id() as i32;
    if pid > 0 {
        unsafe {
            let _ = kill(pid, SIGINT);
        }
    }
}

#[cfg(not(unix))]
fn send_sigint(_child: &Child) {}

/// Parses a `gst-launch-1.0 -m` stdout line from the `level` element and returns
/// a normalized `[0.0, 1.0]` amplitude sample.
///
/// Example line:
/// `Got message #52 from element "level0" (element): level, ..., rms=(GValueArray)< -14.25 >, peak=(GValueArray)< -8.12 >, decay=(GValueArray)< -8.12 >;`
pub(crate) fn parse_level_line(line: &str) -> Option<f64> {
    if !line.contains("level,") && !line.contains("level ") {
        return None;
    }

    let db = extract_gvalue_array_max(line, "rms=")
        .or_else(|| extract_gvalue_array_max(line, "peak="))?;
    Some(db_to_normalized(db))
}

fn extract_gvalue_array_max(line: &str, field_prefix: &str) -> Option<f64> {
    let start = line.find(field_prefix)?;
    let rest = &line[start + field_prefix.len()..];
    let open = rest.find('<')?;
    let after_open = &rest[open + 1..];
    let close = after_open.find('>')?;
    let inside = &after_open[..close];

    let mut max_db: Option<f64> = None;
    for token in inside.split(',') {
        let trimmed = token.trim();
        if trimmed.is_empty() {
            continue;
        }
        let parsed = match trimmed.to_ascii_lowercase().as_str() {
            "-inf" | "-infinity" => f64::NEG_INFINITY,
            "inf" | "+inf" | "infinity" => 0.0,
            _ => match trimmed.parse::<f64>() {
                Ok(v) if !v.is_nan() => v,
                _ => continue,
            },
        };
        max_db = Some(match max_db {
            Some(prev) => prev.max(parsed),
            None => parsed,
        });
    }
    max_db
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

/// Resamples amplitude samples down to at most `max_samples` by taking per-bucket peak values.
fn resample_samples(samples: &[f64], max_samples: usize) -> Vec<f64> {
    if samples.len() <= max_samples || max_samples == 0 {
        return samples.to_vec();
    }

    let mut out = Vec::with_capacity(max_samples);
    for i in 0..max_samples {
        let start = (i * samples.len()) / max_samples;
        let end = (((i + 1) * samples.len()) / max_samples)
            .max(start + 1)
            .min(samples.len());
        let peak = samples[start..end].iter().copied().fold(0.0_f64, f64::max);
        out.push(peak);
    }
    out
}

/// Encodes normalized `[0.0, 1.0]` amplitude samples into TDLib's 5-bit packed waveform format
/// (at most 100 samples, packed LSB-first: sample `i` occupies bits `5*i .. 5*i+5`).
pub(crate) fn pack_waveform(samples: &[f64]) -> Vec<u8> {
    if samples.is_empty() {
        return Vec::new();
    }

    let normalized = resample_samples(samples, MAX_WAVEFORM_SAMPLES);
    let total_bits = normalized.len() * 5;
    let total_bytes = total_bits.div_ceil(8);
    let mut out = vec![0u8; total_bytes];

    for (i, &amp) in normalized.iter().enumerate() {
        let clamped = if amp.is_finite() {
            amp.clamp(0.0, 1.0)
        } else {
            0.0
        };
        let quantized = ((clamped * 31.0).round() as u16).min(31);
        let bit_offset = i * 5;
        let byte_idx = bit_offset / 8;
        let bit_in_byte = bit_offset % 8;
        let shifted = quantized << bit_in_byte;

        out[byte_idx] |= (shifted & 0xFF) as u8;
        let hi = (shifted >> 8) as u8;
        if hi != 0 && byte_idx + 1 < out.len() {
            out[byte_idx + 1] |= hi;
        }
    }

    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Pure inverse of [`pack_waveform`]: unpacks TDLib's LSB-first 5-bit waveform into
    /// normalized `[0.0, 1.0]` samples. Kept local so this service has no `crate::ui` dependency.
    fn unpack_waveform(bytes: &[u8]) -> Vec<f64> {
        let sample_count = (bytes.len() * 8) / 5;
        (0..sample_count)
            .map(|i| {
                let bit_offset = i * 5;
                let byte_idx = bit_offset / 8;
                let lo = u16::from(bytes[byte_idx]);
                let hi = u16::from(bytes.get(byte_idx + 1).copied().unwrap_or(0));
                let word = lo | (hi << 8);
                f64::from((word >> (bit_offset % 8)) & 0x1F) / 31.0
            })
            .collect()
    }

    fn decode_base64_waveform(base64_waveform: &str, sample_count: usize) -> Vec<f64> {
        let mut samples = unpack_waveform(&glib::base64_decode(base64_waveform));
        // Trailing padding bits may decode as an extra (zero) sample.
        samples.truncate(sample_count);
        samples
    }

    #[test]
    fn pack_waveform_matches_reference_5bit_layout() {
        // Two samples: 31 (1.0) and 15 (15/31) -> 0b11111 | (0b01111 << 5) = 0x01FF -> [0xFF, 0x01]
        let packed = pack_waveform(&[1.0, 15.0 / 31.0]);
        assert_eq!(packed, vec![0xFF, 0x01]);
        let unpacked = unpack_waveform(&packed);
        assert!((unpacked[0] - 1.0).abs() < 1e-9);
        assert!((unpacked[1] - 15.0 / 31.0).abs() < 1e-9);
    }

    #[test]
    fn pack_waveform_round_trips_with_local_unpacker() {
        let input: Vec<f64> = (0..40).map(|i| i as f64 / 39.0).collect();

        let packed = pack_waveform(&input);
        assert_eq!(packed.len(), (40 * 5usize).div_ceil(8));

        let b64 = glib::base64_encode(&packed);
        let decoded = decode_base64_waveform(&b64, input.len());
        assert_eq!(decoded.len(), input.len());

        // 5-bit quantization step is 1/31 (~0.0323), so round-trip error must stay within half a step (+epsilon).
        for (orig, dec) in input.iter().zip(decoded.iter()) {
            assert!(
                (orig - dec).abs() <= (0.5 / 31.0) + 1e-6,
                "mismatch: orig={orig}, decoded={dec}"
            );
        }
    }

    #[test]
    fn every_5bit_level_round_trips_exactly() {
        let levels: Vec<f64> = (0..=31).map(|q| f64::from(q) / 31.0).collect();
        let unpacked = unpack_waveform(&pack_waveform(&levels));
        for (q, (orig, dec)) in levels.iter().zip(unpacked.iter()).enumerate() {
            assert!((orig - dec).abs() < 1e-9, "level {q}: {orig} != {dec}");
        }
    }

    #[test]
    fn pack_waveform_downsamples_long_recordings_to_100_samples() {
        let long_input: Vec<f64> = (0..500).map(|i| (i % 10) as f64 / 9.0).collect();
        let packed = pack_waveform(&long_input);
        assert_eq!(packed.len(), (100 * 5usize).div_ceil(8)); // 63 bytes max
        assert_eq!(unpack_waveform(&packed).len(), 100);
    }

    #[test]
    fn pack_waveform_handles_empty_and_non_finite() {
        assert!(pack_waveform(&[]).is_empty());
        assert!(unpack_waveform(&[]).is_empty());
        let packed = pack_waveform(&[f64::NAN, f64::NEG_INFINITY, 2.0, -0.5]);
        let b64 = glib::base64_encode(&packed);
        let decoded = decode_base64_waveform(&b64, 4);
        assert_eq!(decoded, vec![0.0, 0.0, 1.0, 0.0]);
    }

    #[test]
    fn parse_level_line_extracts_mono_and_stereo_rms_and_peak() {
        let mono_line = r#"Got message #52 from element "level0" (element): level, endtime=(guint64)100000000, timestamp=(guint64)0, stream-time=(guint64)0, running-time=(guint64)0, duration=(guint64)100000000, rms=(GValueArray)< -30.0 >, peak=(GValueArray)< -12.0 >, decay=(GValueArray)< -12.0 >;"#;
        let val = parse_level_line(mono_line).expect("should parse mono level line");
        assert!((val - 0.5).abs() < 1e-6);

        let stereo_line = r#"Got message #53 from element "level0" (element): level, rms=(GValueArray)< -45.0, -15.0 >, peak=(GValueArray)< -10.0, -6.0 >;"#;
        let val_stereo = parse_level_line(stereo_line).expect("should parse stereo level line");
        // Max channel is -15 dB => (-15 + 60) / 60 = 0.75
        assert!((val_stereo - 0.75).abs() < 1e-6);

        let peak_only = r#"Got message #54 from element "level0" (element): level, peak=(GValueArray)< -6.0 >;"#;
        let val_peak = parse_level_line(peak_only).expect("should fall back to peak");
        assert!((val_peak - 0.9).abs() < 1e-6);

        let silence_line = r#"Got message #55 from element "level0" (element): level, rms=(GValueArray)< -inf >, peak=(GValueArray)< -inf >;"#;
        assert_eq!(parse_level_line(silence_line), Some(0.0));

        let unrelated = r#"Got message #14 from element "level0" (state-changed): GstMessageStateChanged, old-state=(GstState)null;"#;
        assert_eq!(parse_level_line(unrelated), None);
    }
}
