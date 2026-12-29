use crate::resample::Resampler;
use crate::{Error, FRAME, RATE, codec, millis};
use ogg::PacketWriter;
use ogg::writing::PacketWriteEndInfo;
use ropus::{Application, Bitrate, Channels, Encoder, Signal};
use std::fs::File;
use std::io::{BufWriter, Write as _};
use std::path::Path;

/// Speech in a room, 20 MB an hour.
const BITS_PER_SECOND: u32 = 48_000;
/// Frames written to the disk together: a crash loses at most the last second.
const PAGE_FRAMES: u64 = 50;
const MAX_PACKET: usize = 4000;

/// Writes a recording as it is spoken.
pub struct Recorder {
    encoder: Encoder,
    writer: PacketWriter<'static, BufWriter<File>>,
    serial: u32,
    resampler: Resampler,
    /// Less than a frame.
    pending: Vec<f32>,
    samples: u64,
    frames: u64,
    level: f32,
}

impl Recorder {
    /// `rate`: of what is pushed.
    pub fn create(path: &Path, rate: u32) -> Result<Self, Error> {
        let encoder = Encoder::builder(RATE, Channels::Mono, Application::Audio)
            .bitrate(Bitrate::Bits(BITS_PER_SECOND))
            .signal(Signal::Voice)
            .complexity(5)
            .vbr(true)
            .build()
            .map_err(codec)?;
        let mut writer = PacketWriter::new(BufWriter::new(File::create(path)?));
        let serial = 1;
        let mut head = b"OpusHead\x01\x01".to_vec();
        head.extend((encoder.lookahead() as u16).to_le_bytes());
        head.extend(RATE.to_le_bytes());
        head.extend([0; 3]);
        writer.write_packet(head, serial, PacketWriteEndInfo::EndPage, 0)?;
        let mut tags = b"OpusTags".to_vec();
        tags.extend(6u32.to_le_bytes());
        tags.extend(b"Ductus");
        tags.extend(0u32.to_le_bytes());
        writer.write_packet(tags, serial, PacketWriteEndInfo::EndPage, 0)?;
        writer.inner_mut().flush()?;
        Ok(Self {
            encoder,
            writer,
            serial,
            resampler: Resampler::new(rate.max(1), RATE),
            pending: Vec::with_capacity(FRAME * 2),
            samples: 0,
            frames: 0,
            level: 0.0,
        })
    }

    /// One channel, between -1 and 1.
    pub fn push(&mut self, samples: &[f32]) -> Result<(), Error> {
        self.level = samples.iter().fold(0.0, |max, s| max.max(s.abs()));
        let before = self.pending.len();
        self.resampler.push(samples, &mut self.pending);
        self.samples += (self.pending.len() - before) as u64;
        let pending = std::mem::take(&mut self.pending);
        let (frames, rest) = pending.as_chunks::<FRAME>();
        for frame in frames {
            let ends = (self.frames + 1).is_multiple_of(PAGE_FRAMES);
            let granule = (self.frames + 1) * FRAME as u64;
            self.write(frame, granule, ends.then_some(PacketWriteEndInfo::EndPage))?;
        }
        self.pending.extend(rest);
        Ok(())
    }

    fn write(
        &mut self,
        frame: &[f32],
        granule: u64,
        end: Option<PacketWriteEndInfo>,
    ) -> Result<(), Error> {
        let mut packet = vec![0; MAX_PACKET];
        let len = self
            .encoder
            .encode_float(frame, &mut packet)
            .map_err(codec)?;
        packet.truncate(len);
        let info = end.unwrap_or(PacketWriteEndInfo::NormalPacket);
        self.writer
            .write_packet(packet, self.serial, info, granule)?;
        self.frames += 1;
        if end.is_some() {
            self.writer.inner_mut().flush()?;
        }
        Ok(())
    }

    /// How long the recording is.
    pub fn millis(&self) -> u64 {
        millis(self.samples)
    }

    /// The loudest of what was pushed last, 0 to 1.
    pub fn level(&self) -> f32 {
        self.level.min(1.0)
    }

    pub fn finish(mut self) -> Result<(), Error> {
        // What the codec holds back has to come out too.
        let end = self.samples + u64::from(self.encoder.lookahead());
        let mut rest = std::mem::take(&mut self.pending);
        loop {
            let left = rest.split_off(rest.len().min(FRAME));
            rest.resize(FRAME, 0.0);
            let last = (self.frames + 1) * FRAME as u64 >= end;
            let granule = end.min((self.frames + 1) * FRAME as u64);
            self.write(
                &rest,
                granule,
                last.then_some(PacketWriteEndInfo::EndStream),
            )?;
            if last {
                break;
            }
            rest = left;
        }
        let file = self.writer.into_inner().into_inner();
        file.map_err(|e| e.into_error())?.sync_all()?;
        Ok(())
    }
}
