use std::fs::File;
use std::io::{BufReader, Read};

use crate::{Error, Result, check};

/// All child elements are constrained by their immediate parent. Keep a logical
/// cursor so skips inside the read-ahead buffer don't issue a seek per packet.
pub(crate) struct Reader<'a> {
    input: BufReader<File>,
    pub end: u64,
    position: u64,
    remaining: usize,
    elements: usize,
    cancelled: &'a dyn Fn() -> bool,
}

impl<'a> Reader<'a> {
    pub fn new(file: File, cancelled: &'a dyn Fn() -> bool) -> Result<Self> {
        let end = file.metadata()?.len();
        if end > i64::MAX as u64 {
            return Err(Error::Limit);
        }
        Ok(Self {
            input: BufReader::with_capacity(128 * 1024, file),
            end,
            position: 0,
            remaining: 64 * 1024 * 1024,
            elements: 0,
            cancelled,
        })
    }

    pub fn tick(&mut self) -> Result<()> {
        self.elements += 1;
        if self.elements > 4_000_000 {
            return Err(Error::Limit);
        }
        if self.elements % 128 == 1 {
            check(self.cancelled)?;
        }
        Ok(())
    }

    pub fn read(&mut self, offset: u64, end: u64, buf: &mut [u8]) -> Result<()> {
        if end > self.end || offset > end || buf.len() as u64 > end - offset {
            return Err(Error::Invalid);
        }
        self.remaining = self.remaining.checked_sub(buf.len()).ok_or(Error::Limit)?;
        if offset != self.position {
            self.input
                .seek_relative(offset as i64 - self.position as i64)?;
        }
        self.input.read_exact(buf)?;
        self.position = offset + buf.len() as u64;
        Ok(())
    }

    pub fn uint(&mut self, offset: u64, end: u64, width: usize) -> Result<u64> {
        if !(1..=8).contains(&width) {
            return Err(Error::Invalid);
        }
        let mut bytes = [0; 8];
        self.read(offset, end, &mut bytes[8 - width..])?;
        Ok(u64::from_be_bytes(bytes))
    }

    pub fn bytes(&mut self, offset: u64, end: u64, max: usize) -> Result<Vec<u8>> {
        let n = end.checked_sub(offset).ok_or(Error::Invalid)?;
        if n > max as u64 {
            return Err(Error::Limit);
        }
        let mut bytes = vec![0; n as usize];
        self.read(offset, end, &mut bytes)?;
        Ok(bytes)
    }
}
