//! Recording and playing for the frontend, which only talks to the microphone and the speaker.

use ductus_audio::{Error, Player, Recorder};
use std::path::Path;

type Result<T> = std::result::Result<T, Error>;

pub struct RecorderHandle(Recorder);

pub fn create_recorder(path: &str, rate: u32) -> Result<Box<RecorderHandle>> {
    Ok(Box::new(RecorderHandle(Recorder::create(
        Path::new(path),
        rate,
    )?)))
}

pub fn finish_recorder(recorder: Box<RecorderHandle>) -> Result<()> {
    recorder.0.finish()
}

impl RecorderHandle {
    pub fn push(&mut self, samples: &[f32]) -> Result<()> {
        self.0.push(samples)
    }

    pub fn millis(&self) -> u64 {
        self.0.millis()
    }

    pub fn level(&self) -> f32 {
        self.0.level()
    }
}

pub struct PlayerHandle(Player);

pub fn open_player(path: &str, rate: u32) -> Result<Box<PlayerHandle>> {
    Ok(Box::new(PlayerHandle(Player::open(Path::new(path), rate)?)))
}

impl PlayerHandle {
    pub fn length(&self) -> u64 {
        self.0.length()
    }

    pub fn position(&self) -> u64 {
        self.0.position()
    }

    pub fn seek(&mut self, ms: u64) -> Result<()> {
        self.0.seek(ms)
    }

    pub fn set_speed(&mut self, speed: f64) -> Result<()> {
        self.0.set_speed(speed)
    }

    pub fn set_improved(&mut self, on: bool) -> Result<()> {
        self.0.set_improved(on)
    }

    pub fn read(&mut self, out: &mut [f32]) -> Result<usize> {
        self.0.read(out)
    }
}
