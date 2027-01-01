//! The custom chip registers at $DFF000.

use crate::agnus::{dma, Late};
use crate::blitter::{A, B, C, D};
use crate::paula::set_clear;
use crate::Hardware;

fn set_high(pointer: &mut u32, value: u16) {
    *pointer = *pointer & 0xffff | (value as u32 & 0x7) << 16;
}

fn set_low(pointer: &mut u32, value: u16) {
    *pointer = *pointer & !0xffff | value as u32 & 0xfffe;
}

/// Sets one half of a pointer that is spread over two registers.
pub(crate) fn set_pointer(pointer: &mut u32, reg: u16, value: u16) {
    if reg & 2 == 0 {
        set_high(pointer, value);
    } else {
        set_low(pointer, value);
    }
}

impl Hardware {
    pub(crate) fn read_custom(&mut self, reg: u16) -> u16 {
        match reg {
            0x002 => self.agnus.dmacon | (self.blitter.busy as u16) << 14 | (self.blitter.zero as u16) << 13,
            0x004 => self.agnus.vposr(),
            0x006 => self.agnus.vhposr(),
            0x00a => self.mouse.joydat(),
            0x00c => self.joystick.joydat(),
            0x00e => {
                self.draw();
                self.denise.take_collisions()
            }
            // Disk data and paddles.
            0x008 | 0x012 | 0x014 => 0,
            0x010 => self.paula.adkcon,
            // The button lines are pulled up. The right mouse button is bit 10.
            0x016 => 0x5500 & !((self.mouse.right as u16) << 10),
            0x018 => self.serial.status(),
            0x01a => self.disk.read_byte(self.agnus.dma_enabled(dma::DISK)),
            0x01c => self.paula.intena,
            0x01e => self.paula.intreq,
            _ => 0xffff,
        }
    }

    /// Lets a write to a bitplane or sprite pointer take effect. It comes one
    /// clock late: if DMA has just used the pointer, which writes it back
    /// incremented, the new value is lost.
    pub(crate) fn finish_pointer_write(&mut self, used: Option<u16>) {
        let Some((reg, value)) = self.pointer_write else {
            return;
        };
        self.pointer_write = None;
        if used == Some(reg & !2) {
            return;
        }
        let pointer = if reg < 0x120 {
            &mut self.agnus.bpl_pointers[(reg - 0x0e0) as usize / 4]
        } else {
            &mut self.sprites[(reg - 0x120) as usize / 4].pointer
        };
        set_pointer(pointer, reg, value);
    }

    pub(crate) fn write_custom(&mut self, reg: u16, value: u16) {
        // The registers of Denise.
        if matches!(reg, 0x08e | 0x090 | 0x098 | 0x100..=0x104 | 0x140..) {
            self.draw();
        }
        match reg {
            0x020 | 0x022 => set_pointer(&mut self.disk.pointer, reg - 0x020, value),
            0x024 => self.disk.set_length(value, self.paula.adkcon),
            0x02a => {
                self.agnus.long_frame = value & 0x8000 != 0;
                self.set_beam(self.agnus.v & 0xff | (value & 1) << 8, self.agnus.h);
            }
            0x02c => {
                let h = (value & 0xff).min(crate::agnus::LINE_CLOCKS - 1);
                self.set_beam(self.agnus.v & 0x100 | value >> 8, h);
            }
            0x02e => self.copper.danger = value & 2 != 0,
            0x030 => self.serial.write(value),
            0x032 => self.serial.period = value,
            0x040 => self.blitter.con0 = value,
            0x042 => self.blitter.con1 = value,
            0x044 => self.blitter.first_mask = value,
            0x046 => self.blitter.last_mask = value,
            0x048 | 0x04a => set_pointer(&mut self.blitter.pointers[C], reg - 0x048, value),
            0x04c | 0x04e => set_pointer(&mut self.blitter.pointers[B], reg - 0x04c, value),
            0x050 | 0x052 => set_pointer(&mut self.blitter.pointers[A], reg - 0x050, value),
            0x054 | 0x056 => set_pointer(&mut self.blitter.pointers[D], reg - 0x054, value),
            0x058 => self.blitter.start(value),
            0x060 => self.blitter.modulos[C] = value as i16 & !1,
            0x062 => self.blitter.modulos[B] = value as i16 & !1,
            0x064 => self.blitter.modulos[A] = value as i16 & !1,
            0x066 => self.blitter.modulos[D] = value as i16 & !1,
            0x070 => self.blitter.data[C] = value,
            0x072 => self.blitter.set_b(value),
            0x074 => self.blitter.data[A] = value,
            0x07e => self.disk.sync = value,
            0x080..=0x086 => {
                let list = (reg - 0x080) as usize / 4;
                set_pointer(&mut self.copper.locations[list], reg - 0x080, value);
            }
            0x088 => self.copper.jump(0),
            0x08a => self.copper.jump(1),
            0x08e => {
                self.denise.write_late(reg, value);
                self.agnus.write_late(Late::DiwStart, value);
            }
            0x090 => {
                self.denise.write_late(reg, value);
                self.agnus.write_late(Late::DiwStop, value);
            }
            0x092 => self.agnus.write_late(Late::DdfStart, value),
            0x094 => self.agnus.write_late(Late::DdfStop, value),
            0x096 => {
                set_clear(&mut self.agnus.dmacon, value);
                self.agnus.dmacon &= 0x07ff;
                self.agnus.write_late(Late::Dmacon, self.agnus.dmacon);
                self.update_audio_dma();
            }
            0x098 => self.denise.clxcon = value,
            0x09a => set_clear(&mut self.paula.intena, value),
            0x09c => set_clear(&mut self.paula.intreq, value),
            0x09e => self.write_adkcon(value),
            0x0a0..=0x0de => {
                let channel = (reg - 0x0a0) as usize / 16;
                self.write_audio(channel, reg & 14, value);
            }
            0x0e0..=0x0f6 | 0x120..=0x13e => self.pointer_write = Some((reg, value)),
            0x100 => {
                self.agnus.bplcon0 = value;
                self.agnus.write_late(Late::Bplcon0, value);
                self.denise.write_bplcon0(value);
            }
            0x102 => self.denise.write_bplcon1(value),
            0x104 => self.denise.bplcon2 = value,
            0x108 => self.agnus.write_late(Late::OddModulo, value & !1),
            0x10a => self.agnus.write_late(Late::EvenModulo, value & !1),
            0x110..=0x11a => {
                self.write_plane((reg - 0x110) as usize / 2, value);
            }
            0x140..=0x17e => {
                let sprite = (reg - 0x140) as usize / 8;
                match reg & 6 {
                    0 => self.sprites[sprite].set_position(value, self.sprite_line()),
                    2 => self.sprites[sprite].set_control(value, self.sprite_line()),
                    _ => {}
                }
                self.denise.write_late(reg, value);
            }
            0x180..=0x1be => self.denise.palette[(reg - 0x180) as usize / 2] = value & 0xfff,
            _ => {}
        }
    }
}
