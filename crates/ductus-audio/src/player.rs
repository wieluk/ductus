use crate::file::OpusFile;
use crate::improve::{BLOCK, Improver, WARM_UP};
use crate::resample::Resampler;
use crate::stretch::Stretcher;
use crate::{Error, RATE, codec, millis};
use ropus::{Channels, DecodeMode, Decoder};
use std::collections::VecDeque;
use std::path::Path;

/// The codec needs this much before a place to sound right there: 80 ms.
const PRE_ROLL: u64 = 3840;
/// The longest packet there is: 120 ms.
const MAX_PACKET: usize = 5760;

/// Plays a recording from any place, at any speed.
pub struct Player {
    file: OpusFile,
    decoder: Decoder,
    /// Decoded and not yet worked on.
    decoded: VecDeque<f32>,
    /// Of what is decoded next, counted in sound; before 0 there is none.
    next: i64,
    improver: Option<Improver>,
    speed: f64,
    stretcher: Stretcher,
    rate: u32,
    resampler: Resampler,
    out: VecDeque<f32>,
    ended: bool,
}

impl Player {
    /// `rate`: of what `read` gives.
    pub fn open(path: &Path, rate: u32) -> Result<Self, Error> {
        let mut player = Self {
            file: OpusFile::open(path)?,
            decoder: decoder()?,
            decoded: VecDeque::new(),
            next: 0,
            improver: Some(Improver::new()),
            speed: 1.0,
            stretcher: Stretcher::new(),
            rate: rate.max(1),
            resampler: Resampler::new(RATE, rate.max(1)),
            out: VecDeque::new(),
            ended: false,
        };
        player.seek(0)?;
        Ok(player)
    }

    pub fn length(&self) -> u64 {
        millis(self.file.length)
    }

    pub fn seek(&mut self, ms: u64) -> Result<(), Error> {
        let sample = ms.saturating_mul(u64::from(RATE)) / 1000;
        self.start_at(sample.min(self.file.length))
    }

    fn start_at(&mut self, sample: u64) -> Result<(), Error> {
        let before = match self.improver {
            Some(_) => WARM_UP,
            None => 0,
        };
        let warm = sample.saturating_sub(before);
        let raw = (warm + self.file.skip).saturating_sub(PRE_ROLL);
        self.next = self.file.seek(raw) as i64 - self.file.skip as i64;
        self.decoder = decoder()?;
        self.decoded.clear();
        self.out.clear();
        self.stretcher = Stretcher::new();
        self.resampler = Resampler::new(RATE, self.rate);
        self.ended = false;
        // Whatever the codec gives until it has settled.
        while self.next + (self.decoded.len() as i64) < warm as i64 && self.decode()? {}
        let unsettled = (warm as i64 - self.next).max(0) as usize;
        self.skip(unsettled);
        if let Some(improver) = &mut self.improver {
            *improver = Improver::new();
        }
        while self.next + BLOCK as i64 <= sample as i64 {
            if self.block()?.is_none() {
                break;
            }
        }
        Ok(())
    }

    fn skip(&mut self, samples: usize) {
        let samples = samples.min(self.decoded.len());
        self.decoded.drain(..samples);
        self.next += samples as i64;
    }

    /// Takes effect where the playing is.
    pub fn set_improved(&mut self, on: bool) -> Result<(), Error> {
        if on == self.improver.is_some() {
            return Ok(());
        }
        let at = self.at();
        self.improver = on.then(Improver::new);
        self.start_at(at)
    }

    pub fn set_speed(&mut self, speed: f64) -> Result<(), Error> {
        let speed = speed.clamp(0.5, 3.0);
        if speed == self.speed {
            return Ok(());
        }
        let at = self.at();
        self.speed = speed;
        self.start_at(at)
    }

    /// Decodes a page more; false at the end.
    fn decode(&mut self) -> Result<bool, Error> {
        let Some(packets) = self.file.packets()? else {
            return Ok(false);
        };
        let mut sound = vec![0.0; MAX_PACKET];
        for packet in packets {
            // A damaged one is silence as long as the usual.
            let samples = self
                .decoder
                .decode_float(&packet, &mut sound, DecodeMode::Normal)
                .unwrap_or_else(|_| {
                    sound[..crate::FRAME].fill(0.0);
                    crate::FRAME
                });
            self.decoded.extend(&sound[..samples]);
        }
        Ok(true)
    }

    /// The next samples, improved if they should be, and how many of them are sound.
    fn block(&mut self) -> Result<Option<([f32; BLOCK], usize)>, Error> {
        while self.decoded.len() < BLOCK {
            if !self.decode()? {
                break;
            }
        }
        let left = (self.file.length as i64 - self.next).max(0) as usize;
        let samples = self.decoded.len().min(BLOCK).min(left);
        if samples == 0 {
            return Ok(None);
        }
        let mut block = [0.0; BLOCK];
        for (to, from) in block.iter_mut().zip(self.decoded.drain(..samples)) {
            *to = from;
        }
        self.next += samples as i64;
        if let Some(improver) = &mut self.improver {
            improver.process(&mut block);
        }
        Ok(Some((block, samples)))
    }

    /// Fills `out` with one channel; less at the end, and nothing after it.
    pub fn read(&mut self, out: &mut [f32]) -> Result<usize, Error> {
        let mut made = Vec::new();
        while self.out.len() < out.len() && !self.ended {
            made.clear();
            let block = self.block()?;
            self.ended = block.is_none();
            // Silence pushes the rest out of the stretcher.
            let (block, samples) = block.unwrap_or(([0.0; BLOCK], 0));
            if self.speed == 1.0 {
                made.extend(&block[..samples]);
            } else {
                self.stretcher.push(&block);
                while self.stretcher.pull(self.speed, &mut made) {}
            }
            let mut resampled = Vec::with_capacity(made.len() * 2);
            self.resampler.push(&made, &mut resampled);
            self.out.extend(resampled);
        }
        let samples = self.out.len().min(out.len());
        for (to, from) in out.iter_mut().zip(self.out.drain(..samples)) {
            *to = from;
        }
        Ok(samples)
    }

    /// The place `read` got to, in samples of the recording.
    fn at(&self) -> u64 {
        let unread = self.out.len() as f64 * f64::from(RATE) / f64::from(self.rate) * self.speed;
        let waiting = match self.speed {
            1.0 => 0.0,
            _ => self.stretcher.waiting(),
        };
        (self.next as f64 - unread - waiting).max(0.0) as u64
    }

    /// The place `read` got to.
    pub fn position(&self) -> u64 {
        millis(self.at())
    }
}

fn decoder() -> Result<Decoder, Error> {
    Decoder::new(RATE, Channels::Mono).map_err(codec)
}
