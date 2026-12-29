//! Sprite DMA. Denise draws the sprites.

use crate::agnus::{dma, LINE_CLOCKS};
use crate::saved::saved;
use crate::Hardware;

const FIRST_SLOT: u16 = 0x15;
pub(crate) const LAST_SPRITE_SLOT: u16 = 0x33;
/// Where the comparison with the start and stop lines moves on to the next line.
pub(crate) const NEXT_LINE: u16 = 0xe1;
/// The line where sprite DMA starts for a new picture.
const FIRST_LINE: u16 = 25;

/// Sprite DMA takes its slot if it was on three clocks before, but only reads a
/// word if it was still on until a clock before. Bits of `Agnus::sprite_dma`.
const SLOT_TAKEN: u8 = 0b1000;
const WORD_READ: u8 = 0b1110;

#[derive(Clone, Copy, Default)]
pub(crate) struct SpriteDma {
    pub pointer: u32,
    start: u16,
    stop: u16,
    /// Between the start and the stop line.
    active: bool,
    /// This line reads the position words of the next image.
    control: bool,
    /// SPRxCTL was written in the clock before that is decided.
    just_written: bool,
}

saved!(struct SpriteDma { pointer, start, stop, active, control, just_written });

impl SpriteDma {
    pub fn set_position(&mut self, value: u16, v: u16) {
        self.start = self.start & 0x100 | value >> 8;
        self.compare(v);
    }

    pub fn set_control(&mut self, value: u16, v: u16) {
        self.start = self.start & 0xff | (value & 4) << 6;
        self.stop = value >> 8 | (value & 2) << 7;
        self.just_written = true;
        self.compare(v);
    }

    /// Starts or stops the sprite if this is the line for it. The chip does so
    /// at the start of a line and when a program changes the position, so a
    /// sprite that misses its stop line goes on.
    pub fn compare(&mut self, v: u16) {
        if v == self.start {
            self.active = true;
        }
        if v == self.stop || v == FIRST_LINE {
            self.active = false;
        }
    }
}

impl Hardware {
    pub(crate) fn remember_sprite_dma(&mut self) {
        self.agnus.sprite_dma = self.agnus.sprite_dma << 1 | self.agnus.dma_enabled(dma::SPRITES) as u8;
    }

    /// The line that sprites are compared with, which is early.
    pub(crate) fn sprite_line(&self) -> u16 {
        self.agnus.beam(LINE_CLOCKS - NEXT_LINE).0
    }

    /// What the sprites decide in each colour clock, after its DMA.
    pub(crate) fn sprite_clock(&mut self) {
        let h = self.agnus.h;
        if h == NEXT_LINE {
            let line = self.sprite_line();
            for sprite in &mut self.sprites {
                sprite.compare(line);
            }
        }
        // Two clocks before each slot, a sprite decides whether this is the stop
        // line, which has the position words of the next image. A write to
        // SPRxCTL just before the first decision hides the stop line.
        if (FIRST_SLOT - 3..=LAST_SPRITE_SLOT - 2).contains(&h) {
            let sprite = &mut self.sprites[((h + 3 - FIRST_SLOT) / 4) as usize];
            let stop = self.agnus.v == FIRST_LINE || self.agnus.v == sprite.stop;
            match (h + 3 - FIRST_SLOT) % 4 {
                0 => sprite.just_written = false,
                1 => sprite.control = stop && !sprite.just_written,
                3 => sprite.control &= stop,
                _ => {}
            }
        }
    }

    /// Reads two words per line for each sprite. Returns the sprite if it used
    /// the bus.
    pub(crate) fn sprite_slot(&mut self) -> Option<u16> {
        let (h, v) = (self.agnus.h, self.agnus.v);
        if !(FIRST_SLOT..=LAST_SPRITE_SLOT).contains(&h) || h & 1 == 0 || v < FIRST_LINE {
            return None;
        }
        let number = ((h - FIRST_SLOT) / 4) as usize;
        let second = (h - FIRST_SLOT) & 2 != 0;
        let sprite = &mut self.sprites[number];
        let register = match (sprite.control, sprite.active, second) {
            (true, _, false) => 0x140,
            (true, _, true) => 0x142,
            (_, true, false) => 0x144,
            (_, true, true) => 0x146,
            _ => return None,
        };
        let dma = self.agnus.sprite_dma;
        if dma & SLOT_TAKEN == 0 || !self.agnus.sprites_allowed() {
            return None;
        }
        if dma & WORD_READ != WORD_READ {
            return Some(number as u16);
        }
        let word = self.memory.chip(sprite.pointer);
        sprite.pointer = sprite.pointer.wrapping_add(2);
        self.write_custom(register + number as u16 * 8, word);
        Some(number as u16)
    }
}
