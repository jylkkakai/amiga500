//! RAM and ROM.

use std::fmt;

const CHIP_WORDS: usize = 512 * 1024 / 2;
const SLOW_WORDS: usize = 512 * 1024 / 2;
const KB: usize = 1024;

#[derive(Debug, PartialEq, Eq)]
pub enum RomError {
    Size(usize),
    Encoded,
}

impl fmt::Display for RomError {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        match self {
            RomError::Size(n) => write!(f, "a Kickstart ROM is 256 or 512 KB, but this file has {n} bytes"),
            RomError::Encoded => write!(f, "this is an encoded Amiga Forever ROM, which is not supported yet"),
        }
    }
}

impl std::error::Error for RomError {}

#[derive(Clone)]
pub(crate) struct Memory {
    chip: Box<[u16; CHIP_WORDS]>,
    slow: Box<[u16; SLOW_WORDS]>,
    rom: Vec<u16>,
}

/// Made on the heap at once, as it is too large for the stack.
fn zeros<const N: usize>() -> Box<[u16; N]> {
    vec![0; N].into_boxed_slice().try_into().expect("the size is right")
}

impl Memory {
    pub fn new(rom: &[u8]) -> Result<Memory, RomError> {
        if rom.starts_with(b"AMIROMTYPE1") {
            return Err(RomError::Encoded);
        }
        if rom.len() != 256 * KB && rom.len() != 512 * KB {
            return Err(RomError::Size(rom.len()));
        }
        let rom = rom
            .as_chunks()
            .0
            .iter()
            .map(|&bytes| u16::from_be_bytes(bytes))
            .collect();
        Ok(Memory {
            chip: zeros(),
            slow: zeros(),
            rom,
        })
    }

    /// Chip RAM repeats through its whole address range.
    pub fn chip(&self, addr: u32) -> u16 {
        self.chip[addr as usize / 2 % CHIP_WORDS]
    }

    pub fn chip_mut(&mut self, addr: u32) -> &mut u16 {
        &mut self.chip[addr as usize / 2 % CHIP_WORDS]
    }

    pub fn slow(&self, addr: u32) -> u16 {
        self.slow[addr as usize / 2 % SLOW_WORDS]
    }

    pub fn slow_mut(&mut self, addr: u32) -> &mut u16 {
        &mut self.slow[addr as usize / 2 % SLOW_WORDS]
    }

    pub fn rom(&self, addr: u32) -> u16 {
        self.rom[addr as usize / 2 % self.rom.len()]
    }
}
