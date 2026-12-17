//! Log-mel input for the supported Discogs-EffNet export.

use std::sync::Arc;

use anyhow::{Result, ensure};
use rustfft::{Fft, FftPlanner, num_complex::Complex32};

pub(super) const FRAMES: usize = 128;
pub(super) const BANDS: usize = 96;
pub(super) const RATE: usize = 16_000;
const FFT: usize = 512;
const HOP: usize = 256;
const PATCH: usize = FFT + (FRAMES - 1) * HOP;
pub(super) const SEGMENT_SECONDS: usize = 10;
const PATCHES: usize = 4;

/// Reusable transform and filter bank for a fixed model input shape.
pub(super) struct Mel {
    fft: Arc<dyn Fft<f32>>,
    window: [f32; FFT],
    filters: [Vec<(usize, f32)>; BANDS],
}

impl Mel {
    /// Plan the FFT and precompute the window and band weights once.
    pub(super) fn new() -> Self {
        let edges: Vec<_> = (0..BANDS + 2)
            .map(|band| {
                let top = 15.0 + 8.0_f32.ln() / mel_log_step();
                let mel = top * band as f32 / (BANDS + 1) as f32;
                if mel < 15.0 {
                    mel / 0.015
                } else {
                    1000.0 * ((mel - 15.0) * mel_log_step()).exp()
                }
            })
            .collect();
        Self {
            fft: FftPlanner::new().plan_fft_forward(FFT),
            window: std::array::from_fn(|i| {
                let phase =
                    std::f32::consts::TAU * i as f32 / (FFT - 1) as f32;
                (1.0 - phase.cos()) * 0.5
            }),
            filters: std::array::from_fn(|i| {
                let (lo, center, hi) = (edges[i], edges[i + 1], edges[i + 2]);
                (0..=FFT / 2)
                    .filter_map(|bin| {
                        let hz = bin as f32 * RATE as f32 / FFT as f32;
                        let weight = ((hz - lo) / (center - lo))
                            .min((hi - hz) / (hi - center));
                        (weight > 0.0)
                            .then_some((bin, weight * 2.0 / (hi - lo)))
                    })
                    .collect()
            }),
        }
    }

    /// Append frame-major log-mel data for one complete patch.
    fn append_patch(&self, pcm: &[f32], features: &mut Vec<f32>) {
        let mut frame = [Complex32::default(); FFT];
        let mut scratch =
            vec![Complex32::default(); self.fft.get_inplace_scratch_len()];
        for samples in pcm.windows(FFT).step_by(HOP) {
            for ((input, &sample), &window) in
                frame.iter_mut().zip(samples).zip(&self.window)
            {
                *input = Complex32::new(sample * window, 0.0);
            }
            self.fft.process_with_scratch(&mut frame, &mut scratch);
            let power: [f32; FFT / 2 + 1] =
                std::array::from_fn(|i| frame[i].norm_sqr());
            features.extend(self.filters.iter().map(|filter| {
                let energy: f32 =
                    filter.iter().map(|&(i, w)| w * power[i]).sum();
                (1.0 + 10_000.0 * energy).log10()
            }));
        }
    }

    /// Sample up to four evenly spaced patches from one decoded clip.
    pub(super) fn append_clip(
        &self,
        mut pcm: Vec<f32>,
        features: &mut Vec<f32>,
    ) -> Result<()> {
        ensure!(!pcm.is_empty(), "Missing PCM for neural analysis");
        pcm.resize(pcm.len().max(PATCH), 0.0);
        let count = (pcm.len() / PATCH).clamp(1, PATCHES);
        for patch in 0..count {
            let offset = evenly_spaced(pcm.len() - PATCH, patch, count - 1);
            self.append_patch(&pcm[offset..offset + PATCH], features);
        }
        Ok(())
    }
}

fn mel_log_step() -> f32 {
    6.4_f32.ln() / 27.0
}

/// Choose up to three windows in seconds. Center a single window for
/// short recordings and keep its start nonnegative.
pub(super) fn segment_starts(duration: f64) -> Vec<f64> {
    let length = SEGMENT_SECONDS as f64;
    let available = (duration - length).max(0.0);
    let fractions: &[f64] = match (duration / length) as usize {
        0 | 1 => &[0.5],
        2 => &[0.08, 0.92],
        _ => &[0.08, 0.5, 0.92],
    };
    fractions
        .iter()
        .map(|&fraction| fraction * available)
        .collect()
}

fn evenly_spaced(range: usize, index: usize, breaks: usize) -> usize {
    range * index / breaks.max(1)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn one_patch_has_the_expected_shape_and_silence_is_zero() {
        let mut features = Vec::new();
        Mel::new().append_patch(&[0.0; PATCH], &mut features);
        assert_eq!(features.len(), FRAMES * BANDS);
        assert!(features.iter().all(|&value| value == 0.0));
    }

    #[test]
    fn tone_activates_the_matching_band() {
        let samples: Vec<_> = (0..PATCH)
            .map(|i| {
                (i as f32 * std::f32::consts::TAU * 1000.0 / RATE as f32).sin()
            })
            .collect();
        let mut features = Vec::new();
        Mel::new().append_patch(&samples, &mut features);
        let peak = features[..BANDS]
            .iter()
            .enumerate()
            .max_by(|(_, a), (_, b)| a.total_cmp(b))
            .map(|(i, _)| i)
            .unwrap();
        assert!((29..=31).contains(&peak));
    }

    #[test]
    fn clips_are_inside_short_and_long_tracks() {
        assert_eq!(segment_starts(1.0), [0.0]);
        for duration in [10.0, 29.0, 30.0, 280.0] {
            let starts = segment_starts(duration);
            assert!(starts.windows(2).all(|pair| pair[0] < pair[1]));
            assert!(starts.iter().all(|&offset| offset + 10.0 <= duration));
        }
    }
}
