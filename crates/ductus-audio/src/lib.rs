//! Sound recorded with a page. Files are Ogg Opus, which browsers and media players play too, and
//! hold what the microphone heard: speech is made easier to follow only while it is played.

mod file;
mod improve;
mod player;
mod recorder;
mod resample;
mod stretch;

pub use player::Player;
pub use recorder::Recorder;

/// Samples per second in the files and all work between.
pub const RATE: u32 = 48_000;
/// What is encoded at once: 20 ms.
const FRAME: usize = 960;

#[derive(Debug)]
pub enum Error {
    Io(std::io::Error),
    Codec(String),
    /// Not a recording, or nothing in it.
    Invalid,
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        match self {
            Error::Io(e) => e.fmt(f),
            Error::Codec(e) => f.write_str(e),
            Error::Invalid => f.write_str("This isn't a recording that can be played."),
        }
    }
}

impl std::error::Error for Error {}

impl From<std::io::Error> for Error {
    fn from(e: std::io::Error) -> Self {
        Error::Io(e)
    }
}

fn codec(e: impl std::fmt::Display) -> Error {
    Error::Codec(e.to_string())
}

fn millis(samples: u64) -> u64 {
    samples * 1000 / u64::from(RATE)
}

#[cfg(test)]
mod tests;
