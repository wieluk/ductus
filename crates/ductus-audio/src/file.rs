//! Finds its way in an Ogg Opus file.

use crate::Error;
use std::fs::File;
use std::io::{BufReader, ErrorKind, Read, Seek, SeekFrom};
use std::path::Path;

struct Page {
    offset: u64,
    /// Samples before it, those the codec needs at the start included.
    start: u64,
}

pub(crate) struct OpusFile {
    file: BufReader<File>,
    pages: Vec<Page>,
    /// Samples at the start that aren't sound yet.
    pub skip: u64,
    /// Samples of sound.
    pub length: u64,
    next: usize,
    /// The start of a packet that goes on on the next page.
    partial: Vec<u8>,
}

struct Header {
    granule: u64,
    lacing: Vec<u8>,
}

impl Header {
    /// None at the end, also of a file cut off there.
    fn read(file: &mut impl Read) -> Result<Option<Self>, Error> {
        let mut head = [0; 27];
        if !fill(file, &mut head)? || &head[..4] != b"OggS" {
            return Ok(None);
        }
        let mut lacing = vec![0; usize::from(head[26])];
        if !fill(file, &mut lacing)? {
            return Ok(None);
        }
        let granule = u64::from_le_bytes(head[6..14].try_into().expect("eight bytes"));
        Ok(Some(Self { granule, lacing }))
    }

    fn body(&self) -> usize {
        self.lacing.iter().map(|&l| usize::from(l)).sum()
    }
}

/// False if the file ends before.
fn fill(file: &mut impl Read, buffer: &mut [u8]) -> Result<bool, Error> {
    match file.read_exact(buffer) {
        Ok(()) => Ok(true),
        Err(e) if e.kind() == ErrorKind::UnexpectedEof => Ok(false),
        Err(e) => Err(e.into()),
    }
}

impl OpusFile {
    pub fn open(path: &Path) -> Result<Self, Error> {
        let file = File::open(path)?;
        let size = file.metadata()?.len();
        let mut file = BufReader::new(file);
        let head = Header::read(&mut file)?.ok_or(Error::Invalid)?;
        let mut body = vec![0; head.body()];
        if !fill(&mut file, &mut body)? || body.len() < 19 || !body.starts_with(b"OpusHead") {
            return Err(Error::Invalid);
        }
        let skip = u64::from(u16::from_le_bytes([body[10], body[11]]));
        let mut offset = file.stream_position()?;
        let mut pages = Vec::new();
        let mut end = 0;
        while let Some(page) = Header::read(&mut file)? {
            let body = page.body() as u64;
            let next = offset + 27 + page.lacing.len() as u64 + body;
            if next > size {
                break;
            }
            // Pages without sound have no place: the tags, or the middle of a long packet.
            if (1..u64::MAX).contains(&page.granule) {
                let start = end;
                end = page.granule.max(end);
                pages.push(Page { offset, start });
            }
            file.seek_relative(body as i64)?;
            offset = next;
        }
        if end <= skip {
            return Err(Error::Invalid);
        }
        Ok(Self {
            file,
            pages,
            skip,
            length: end - skip,
            next: 0,
            partial: Vec::new(),
        })
    }

    /// Goes to the page that holds a sample; returns the first sample of that page.
    pub fn seek(&mut self, sample: u64) -> u64 {
        let after = self.pages.partition_point(|p| p.start <= sample);
        self.next = after.saturating_sub(1);
        self.partial.clear();
        self.pages[self.next].start
    }

    /// The packets of the next page; None after the last.
    pub fn packets(&mut self) -> Result<Option<Vec<Vec<u8>>>, Error> {
        let Some(page) = self.pages.get(self.next) else {
            return Ok(None);
        };
        self.next += 1;
        self.file.seek(SeekFrom::Start(page.offset))?;
        let Some(header) = Header::read(&mut self.file)? else {
            return Ok(None);
        };
        let mut packets = Vec::new();
        for &lace in &header.lacing {
            let start = self.partial.len();
            self.partial.resize(start + usize::from(lace), 0);
            if !fill(&mut self.file, &mut self.partial[start..])? {
                return Ok(None);
            }
            if lace < 255 {
                packets.push(std::mem::take(&mut self.partial));
            }
        }
        Ok(Some(packets))
    }
}
