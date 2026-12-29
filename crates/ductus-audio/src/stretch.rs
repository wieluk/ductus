//! Faster or slower at the same pitch: pieces of the sound are laid over each other where they
//! match best.

/// Half a piece: 15 ms.
const HOP: usize = 720;
/// How far a piece may move to match.
const REACH: usize = 480;

pub(crate) struct Stretcher {
    input: Vec<f32>,
    /// Where the next piece is wanted in `input`.
    at: f64,
    /// Where it would go on seamlessly.
    follow: Option<usize>,
    /// The fading half of the piece before.
    tail: Vec<f32>,
}

impl Stretcher {
    pub fn new() -> Self {
        Self {
            input: Vec::new(),
            at: 0.0,
            follow: None,
            tail: vec![0.0; HOP],
        }
    }

    pub fn push(&mut self, samples: &[f32]) {
        self.input.extend_from_slice(samples);
    }

    /// Samples pushed that the next piece doesn't start behind.
    pub fn waiting(&self) -> f64 {
        self.input.len() as f64 - self.at
    }

    /// The next piece at `speed`; false if it needs more input.
    pub fn pull(&mut self, speed: f64, out: &mut Vec<f32>) -> bool {
        let wanted = self.at as usize;
        if wanted + REACH + 2 * HOP > self.input.len() {
            return false;
        }
        let start = self
            .follow
            .filter(|f| f + HOP <= self.input.len())
            .map_or(wanted, |follow| self.best(wanted, follow));
        for i in 0..HOP {
            let fade = i as f32 / HOP as f32;
            out.push(self.tail[i] + self.input[start + i] * fade);
            self.tail[i] = self.input[start + HOP + i] * (1.0 - fade);
        }
        self.at += HOP as f64 * speed;
        let used = (self.at as usize)
            .min(start + HOP)
            .saturating_sub(REACH)
            .min(self.input.len());
        self.input.drain(..used);
        self.at -= used as f64;
        self.follow = Some(start + HOP - used);
        true
    }

    /// The start near `wanted` that sounds most like going on at `follow`.
    fn best(&self, wanted: usize, follow: usize) -> usize {
        let like = |start: usize, step: usize| {
            let (mut product, mut power) = (0.0, 1e-9);
            for i in (0..HOP).step_by(step) {
                let sample = self.input[start + i];
                product += sample * self.input[follow + i];
                power += sample * sample;
            }
            product / f32::sqrt(power)
        };
        let most = |starts: &mut dyn Iterator<Item = usize>, step: usize| {
            starts
                .map(|s| (s, like(s, step)))
                .max_by(|a, b| a.1.total_cmp(&b.1))
                .map_or(wanted, |(s, _)| s)
        };
        let (first, last) = (wanted.saturating_sub(REACH), wanted + REACH);
        let about = most(&mut (first..=last).step_by(6), 6);
        most(
            &mut (about.saturating_sub(5).max(first)..=(about + 5).min(last)),
            1,
        )
    }
}
