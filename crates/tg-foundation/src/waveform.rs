const MAX_WAVEFORM_SAMPLES: usize = 100;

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
pub fn encode_waveform_5bit(samples: &[f64]) -> Vec<u8> {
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

/// Pure inverse of [`encode_waveform_5bit`]: unpacks TDLib's LSB-first 5-bit packed waveform
/// bytes into normalized `[0.0, 1.0]` samples.
pub fn decode_waveform_5bit(bytes: &[u8]) -> Vec<f64> {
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

/// Decodes TDLib's 5-bit packed waveform bytes into `target_bars` normalized `[0.12, 1.0]` bars
/// for UI rendering, returning `0.25` fallback bars when the input is empty.
pub fn decode_waveform_bars(bytes: &[u8], target_bars: usize) -> Vec<f64> {
    if target_bars == 0 {
        return Vec::new();
    }
    if bytes.is_empty() {
        return vec![0.25; target_bars];
    }

    let samples = decode_waveform_5bit(bytes);
    if samples.is_empty() {
        return vec![0.25; target_bars];
    }

    let mut resampled = Vec::with_capacity(target_bars);
    for b in 0..target_bars {
        let start = (b * samples.len()) / target_bars;
        let end = (((b + 1) * samples.len()) / target_bars)
            .max(start + 1)
            .min(samples.len());
        let peak = samples[start..end]
            .iter()
            .copied()
            .fold(0.0_f64, f64::max);
        resampled.push(peak.max(0.12));
    }
    resampled
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn encode_matches_reference_5bit_layout() {
        // Two samples: 31 (1.0) and 15 (15/31) -> 0b11111 | (0b01111 << 5) = 0x01FF -> [0xFF, 0x01]
        let packed = encode_waveform_5bit(&[1.0, 15.0 / 31.0]);
        assert_eq!(packed, vec![0xFF, 0x01]);
        let unpacked = decode_waveform_5bit(&packed);
        assert!((unpacked[0] - 1.0).abs() < 1e-9);
        assert!((unpacked[1] - 15.0 / 31.0).abs() < 1e-9);
    }

    #[test]
    fn encode_and_decode_round_trip() {
        let input: Vec<f64> = (0..40).map(|i| i as f64 / 39.0).collect();

        let packed = encode_waveform_5bit(&input);
        assert_eq!(packed.len(), (40 * 5usize).div_ceil(8));

        let mut decoded = decode_waveform_5bit(&packed);
        // Trailing padding bits may decode as an extra (zero) sample.
        decoded.truncate(input.len());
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
        let unpacked = decode_waveform_5bit(&encode_waveform_5bit(&levels));
        for (q, (orig, dec)) in levels.iter().zip(unpacked.iter()).enumerate() {
            assert!((orig - dec).abs() < 1e-9, "level {q}: {orig} != {dec}");
        }
    }

    #[test]
    fn encode_downsamples_long_recordings_to_100_samples() {
        let long_input: Vec<f64> = (0..500).map(|i| (i % 10) as f64 / 9.0).collect();
        let packed = encode_waveform_5bit(&long_input);
        assert_eq!(packed.len(), (100 * 5usize).div_ceil(8)); // 63 bytes max
        assert_eq!(decode_waveform_5bit(&packed).len(), 100);
    }

    #[test]
    fn encode_handles_empty_and_non_finite() {
        assert!(encode_waveform_5bit(&[]).is_empty());
        assert!(decode_waveform_5bit(&[]).is_empty());
        let packed = encode_waveform_5bit(&[f64::NAN, f64::NEG_INFINITY, 2.0, -0.5]);
        let mut decoded = decode_waveform_5bit(&packed);
        decoded.truncate(4);
        assert_eq!(decoded, vec![0.0, 0.0, 1.0, 0.0]);
    }

    #[test]
    fn decode_bars_unpacks_and_resamples() {
        let bars = decode_waveform_bars(&[0xFF, 0x01], 4);
        assert_eq!(bars.len(), 4);
        assert!((bars[0] - 1.0).abs() < 0.05);
        assert!((bars[2] - (15.0 / 31.0)).abs() < 0.05);
    }

    #[test]
    fn decode_bars_empty_returns_fallback() {
        let bars = decode_waveform_bars(&[], 16);
        assert_eq!(bars.len(), 16);
        assert!(bars.iter().all(|&v| v > 0.0 && v <= 1.0));
        assert!(decode_waveform_bars(&[0xFF], 0).is_empty());
    }
}
