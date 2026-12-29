//! Makes someone speaking across a room easier to follow: rumble and noise go, what is quiet
//! becomes louder, and the consonants stand out a little.

use crate::RATE;
use nnnoiseless::DenoiseState;
use std::f32::consts::PI;

/// Samples worked on at once: 10 ms.
pub(crate) const BLOCK: usize = DenoiseState::FRAME_SIZE;
/// Sound the filters should have heard before what they give back is right: three seconds.
pub(crate) const WARM_UP: u64 = 3 * RATE as u64;
/// How much of the sound stays as it was, so a voice taken for noise isn't lost.
const KEPT: f32 = 0.15;
/// How loud speech should be.
const LOUDNESS: f32 = 0.1;
const MAX_GAIN: f32 = 16.0;
const PEAK: f32 = 0.9;

pub(crate) struct Improver {
    rumble: Biquad,
    clarity: Biquad,
    denoiser: Box<DenoiseState<'static>>,
    /// The block before, as the denoiser is one behind.
    before: [f32; BLOCK],
    /// How loud speech has been lately; 0 until there was any.
    speech: f32,
    gain: f32,
    peak: f32,
}

impl Improver {
    pub fn new() -> Self {
        Self {
            rumble: Biquad::high_pass(90.0),
            clarity: Biquad::peak(3000.0, 4.0),
            denoiser: DenoiseState::new(),
            before: [0.0; BLOCK],
            speech: 0.0,
            gain: 1.0,
            peak: 0.0,
        }
    }

    pub fn process(&mut self, block: &mut [f32; BLOCK]) {
        // The denoiser counts like 16-bit samples.
        let mut sound = [0.0; BLOCK];
        for (to, from) in sound.iter_mut().zip(block.iter()) {
            *to = self.rumble.next(*from) * 32768.0;
        }
        let mut quiet = [0.0; BLOCK];
        let speaking = self.denoiser.process_frame(&mut quiet, &sound);
        for ((out, clean), noisy) in block.iter_mut().zip(quiet).zip(self.before) {
            *out = (clean * (1.0 - KEPT) + noisy * KEPT) / 32768.0;
        }
        self.before = sound;

        let power = block.iter().map(|s| s * s).sum::<f32>() / BLOCK as f32;
        let loudness = power.sqrt();
        if speaking > 0.6 && loudness > 1e-4 {
            // Follows quickly at first and when it gets louder, slowly when it gets quieter.
            let share = match self.speech {
                0.0 => 1.0,
                speech if loudness > speech => 0.05,
                _ => 0.005,
            };
            self.speech += (loudness - self.speech) * share;
        }
        let wanted = match self.speech {
            0.0 => 1.0,
            speech => (LOUDNESS / speech).clamp(0.5, MAX_GAIN),
        };
        let step = (wanted - self.gain) * 0.05 / BLOCK as f32;
        for sample in block {
            self.gain += step;
            let louder = self.clarity.next(*sample) * self.gain;
            self.peak = louder.abs().max(self.peak * 0.9998);
            *sample = louder * (PEAK / self.peak.max(PEAK));
        }
    }
}

/// A filter of two poles and two zeros.
struct Biquad {
    b: [f32; 3],
    a: [f32; 2],
    state: [f32; 2],
}

impl Biquad {
    fn new(b: [f32; 3], a: [f32; 3]) -> Self {
        Self {
            b: b.map(|v| v / a[0]),
            a: [a[1] / a[0], a[2] / a[0]],
            state: [0.0; 2],
        }
    }

    fn high_pass(frequency: f32) -> Self {
        let (sin, cos) = (2.0 * PI * frequency / RATE as f32).sin_cos();
        let alpha = sin / std::f32::consts::SQRT_2;
        let edge = (1.0 + cos) / 2.0;
        Self::new(
            [edge, -2.0 * edge, edge],
            [1.0 + alpha, -2.0 * cos, 1.0 - alpha],
        )
    }

    fn peak(frequency: f32, decibels: f32) -> Self {
        let (sin, cos) = (2.0 * PI * frequency / RATE as f32).sin_cos();
        let amount = 10f32.powf(decibels / 40.0);
        let alpha = sin / 1.4;
        Self::new(
            [1.0 + alpha * amount, -2.0 * cos, 1.0 - alpha * amount],
            [1.0 + alpha / amount, -2.0 * cos, 1.0 - alpha / amount],
        )
    }

    fn next(&mut self, x: f32) -> f32 {
        let y = self.b[0] * x + self.state[0];
        self.state[0] = self.b[1] * x - self.a[0] * y + self.state[1];
        self.state[1] = self.b[2] * x - self.a[1] * y;
        y
    }
}
