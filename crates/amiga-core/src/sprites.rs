//! Sprite DMA. Denise draws the sprites.

use crate::agnus::dma;
use crate::Hardware;

const FIRST_SLOT: u16 = 0x15;
const LAST_SLOT: u16 = 0x33;
/// The line where sprite DMA starts for a new picture.
const FIRST_LINE: u16 = 25;

#[derive(Clone, Copy, Default)]
pub(crate) struct SpriteDma {
    pub pointer: u32,
    start: u16,
    stop: u16,
    active: bool,
    /// This line reads the position words instead of image data.
    control: bool,
}

impl SpriteDma {
    pub fn set_position(&mut self, value: u16) {
        self.start = self.start & 0x100 | value >> 8;
    }

    pub fn set_control(&mut self, value: u16) {
        self.start = self.start & 0xff | (value & 4) << 6;
        self.stop = value >> 8 | (value & 2) << 7;
    }

    fn start_line(&mut self, v: u16) {
        self.control = v == FIRST_LINE || v == self.stop;
        if self.control {
            self.active = false;
        } else if v == self.start {
            self.active = true;
        }
    }
}

impl Hardware {
    /// Reads two words per line for each sprite. Returns whether it used the
    /// bus.
    pub(crate) fn sprite_slot(&mut self) -> bool {
        let (h, v) = (self.agnus.h, self.agnus.v);
        if !(FIRST_SLOT..=LAST_SLOT).contains(&h) || h & 1 == 0 || v < FIRST_LINE {
            return false;
        }
        let number = ((h - FIRST_SLOT) / 4) as usize;
        let second = (h - FIRST_SLOT) & 2 != 0;
        let sprite = &mut self.sprites[number];
        if !second {
            sprite.start_line(v);
        }
        let register = match (sprite.control, sprite.active, second) {
            (true, _, false) => 0x140,
            (true, _, true) => 0x142,
            (_, true, false) => 0x144,
            (_, true, true) => 0x146,
            _ => return false,
        };
        if !self.agnus.dma_enabled(dma::SPRITES) {
            return false;
        }
        let word = self.memory.chip(sprite.pointer);
        sprite.pointer = sprite.pointer.wrapping_add(2);
        self.write_custom(register + number as u16 * 8, word);
        true
    }
}
