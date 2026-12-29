/// To another rate, keeping what it needs between calls. Speech only: a cubic curve through the
/// samples is enough.
pub(crate) struct Resampler {
    /// Input samples that become one, for microphones far above our rate.
    group: usize,
    grouped: (f32, usize),
    /// Input samples per output sample.
    step: f64,
    /// Where the next output lies between `last[1]` and `last[2]`.
    at: f64,
    last: [f32; 4],
}

impl Resampler {
    pub fn new(from: u32, to: u32) -> Self {
        let group = (from / to).max(1);
        Self {
            group: group as usize,
            grouped: (0.0, 0),
            step: f64::from(from) / f64::from(group) / f64::from(to),
            at: 0.0,
            last: [0.0; 4],
        }
    }

    pub fn push(&mut self, input: &[f32], out: &mut Vec<f32>) {
        for &sample in input {
            self.grouped.0 += sample;
            self.grouped.1 += 1;
            if self.grouped.1 < self.group {
                continue;
            }
            let sample = self.grouped.0 / self.group as f32;
            self.grouped = (0.0, 0);
            if self.step == 1.0 {
                out.push(sample);
                continue;
            }
            self.last.rotate_left(1);
            self.last[3] = sample;
            while self.at < 1.0 {
                out.push(between(self.last, self.at as f32));
                self.at += self.step;
            }
            self.at -= 1.0;
        }
    }
}

fn between([a, b, c, d]: [f32; 4], t: f32) -> f32 {
    let slope = (c - a) * 0.5;
    let curve = a - 2.5 * b + 2.0 * c - 0.5 * d;
    let twist = 1.5 * (b - c) + 0.5 * (d - a);
    ((twist * t + curve) * t + slope) * t + b
}
