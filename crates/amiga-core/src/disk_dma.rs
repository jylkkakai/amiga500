//! Paula's disk controller and its DMA.

use std::collections::VecDeque;

use crate::agnus::dma;
use crate::drive::Drive;
use crate::paula::irq;
use crate::saved::saved;
use crate::Hardware;

/// Colour clocks per bit on the disk.
pub(crate) const BIT_CLOCKS: u64 = 7;
/// Slots of a line reserved for disk DMA.
const SLOTS: [u16; 3] = [7, 9, 11];
const FIFO_WORDS: usize = 3;

const ENABLE: u16 = 0x8000;
const WRITE: u16 = 0x4000;
/// ADKCON: reading starts at the sync word.
const WORD_SYNC: u16 = 0x0400;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Mode {
    Off,
    Read,
    Write,
}

saved!(
    enum Mode {
        Off,
        Read,
        Write,
    }
);

#[derive(Clone)]
pub(crate) struct DiskController {
    pub pointer: u32,
    pub sync: u16,
    length: u16,
    mode: Mode,
    /// Words that DMA still has to move.
    remaining: u16,
    /// The sync word has been seen, or is not needed.
    synced: bool,
    fifo: VecDeque<u16>,
    shifter: u16,
    bits: u8,
    byte: u8,
    byte_ready: bool,
}

saved!(struct DiskController {
    pointer, sync, length, mode, remaining, synced, fifo, shifter, bits, byte, byte_ready,
});

impl DiskController {
    pub fn new() -> DiskController {
        DiskController {
            pointer: 0,
            sync: 0x4489,
            length: 0,
            mode: Mode::Off,
            remaining: 0,
            synced: false,
            fifo: VecDeque::new(),
            shifter: 0,
            bits: 0,
            byte: 0,
            byte_ready: false,
        }
    }

    /// DSKLEN. DMA starts when it is enabled twice in a row.
    pub fn set_length(&mut self, value: u16, adkcon: u16) {
        let armed = self.length & value & ENABLE != 0;
        self.length = value;
        if value & ENABLE == 0 {
            self.mode = Mode::Off;
            self.fifo.clear();
        } else if armed {
            self.mode = if value & WRITE != 0 { Mode::Write } else { Mode::Read };
            self.remaining = value & 0x3fff;
            self.synced = adkcon & WORD_SYNC == 0;
            self.fifo.clear();
            self.bits = 0;
        }
    }

    /// DSKBYTR. Reading it marks the byte as taken.
    pub fn read_byte(&mut self, dma_on: bool) -> u16 {
        let ready = std::mem::take(&mut self.byte_ready);
        (ready as u16) << 15
            | ((dma_on && self.mode != Mode::Off) as u16) << 14
            | (self.length & WRITE) >> 1
            | ((self.shifter == self.sync) as u16) << 12
            | self.byte as u16
    }

    /// Takes in one bit from the disk. Returns true on the sync word.
    fn read_bit(&mut self, bit: bool, word_sync: bool) -> bool {
        self.shifter = self.shifter << 1 | bit as u16;
        self.bits += 1;
        if self.bits.is_multiple_of(8) {
            self.byte = self.shifter as u8;
            self.byte_ready = true;
        }
        if self.bits == 16 {
            self.bits = 0;
            let wanted = self.mode == Mode::Read && self.synced && (self.remaining as usize) > self.fifo.len();
            if wanted && self.fifo.len() < FIFO_WORDS {
                self.fifo.push_back(self.shifter);
            }
        }
        let found = self.shifter == self.sync;
        if found && word_sync {
            self.bits = 0;
            self.synced = true;
        }
        found
    }

    /// The next bit to write, if there is one.
    fn next_bit(&mut self) -> Option<bool> {
        if self.bits == 0 {
            self.shifter = self.fifo.pop_front()?;
            self.bits = 16;
        }
        self.bits -= 1;
        Some(self.shifter >> self.bits & 1 == 1)
    }

    fn write_done(&self) -> bool {
        self.remaining == 0 && self.fifo.is_empty() && self.bits == 0
    }
}

impl Hardware {
    /// Moves the disk on by one bit.
    pub(crate) fn disk_bit(&mut self) {
        if self.disk.mode == Mode::Write {
            if let Some(bit) = self.disk.next_bit() {
                self.drives().for_each(|drive| drive.write_bit(bit));
            }
            if self.disk.write_done() {
                self.drives().for_each(Drive::finish_write);
                self.disk_block_done();
            }
        } else {
            // Every drive has to see it, so this must not stop early.
            let bit = self.drives().fold(false, |bit, drive| drive.read_bit() | bit);
            if self.disk.read_bit(bit, self.paula.adkcon & WORD_SYNC != 0) {
                self.paula.intreq |= irq::DSKSYN;
            }
        }
        if self.drives().fold(false, |index, drive| drive.rotate() | index) {
            self.cia_b.flag();
        }
    }

    fn disk_block_done(&mut self) {
        self.disk.mode = Mode::Off;
        self.paula.intreq |= irq::DSKBLK;
    }

    /// Moves a word between memory and Paula in the slots of the disk.
    /// Returns whether it used the bus.
    pub(crate) fn disk_slot(&mut self) -> bool {
        if self.disk.mode == Mode::Off || !SLOTS.contains(&self.agnus.h) || !self.agnus.dma_enabled(dma::DISK) {
            return false;
        }
        let addr = self.disk.pointer;
        if self.disk.mode == Mode::Read {
            let Some(word) = self.disk.fifo.pop_front() else {
                return false;
            };
            *self.memory.chip_mut(addr) = word;
        } else {
            if self.disk.fifo.len() == FIFO_WORDS || self.disk.remaining == 0 {
                return false;
            }
            self.disk.fifo.push_back(self.memory.chip(addr));
        }
        self.disk.pointer = addr.wrapping_add(2);
        self.disk.remaining -= 1;
        if self.disk.mode == Mode::Read && self.disk.remaining == 0 {
            self.disk_block_done();
        }
        true
    }
}
