//! The Blitter: copies, combines and fills blocks of memory and draws lines.

use crate::agnus::{dma, LINE_CLOCKS};
use crate::saved::saved;
use crate::Hardware;

const USE_A: u16 = 0x800;
const USE_B: u16 = 0x400;
const USE_C: u16 = 0x200;
const USE_D: u16 = 0x100;

const LINE: u16 = 0x01;
const DESCENDING: u16 = 0x02;
const FILL_CARRY: u16 = 0x04;
const FILL_INCLUSIVE: u16 = 0x08;
const FILL_EXCLUSIVE: u16 = 0x10;

// The same bits of BLTCON1 in line mode.
const LINE_ONE_DOT: u16 = 0x02;
const LINE_ALWAYS_BACK: u16 = 0x04;
const LINE_SOMETIMES_BACK: u16 = 0x08;
const LINE_X_MAJOR: u16 = 0x10;
const LINE_SIGN: u16 = 0x40;

pub(crate) const A: usize = 0;
pub(crate) const B: usize = 1;
pub(crate) const C: usize = 2;
pub(crate) const D: usize = 3;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Slot {
    Read(usize),
    Write,
    /// The bus is free for others.
    Idle,
    /// Occupies the bus without a transfer that matters.
    Lost,
}

const RA: Slot = Slot::Read(A);
const RB: Slot = Slot::Read(B);
const RC: Slot = Slot::Read(C);
const WD: Slot = Slot::Write;
const NO: Slot = Slot::Idle;

/// Slots per word for each combination of channels, as bits A, B, C, D. The
/// write is the result of the word before, so the first one is a free slot.
const SEQUENCES: [&[Slot]; 16] = [
    &[NO, NO],
    &[NO, WD],
    &[NO, RC],
    &[NO, RC, WD],
    &[NO, RB, NO],
    &[NO, RB, WD],
    &[NO, RB, RC],
    &[NO, RB, RC, WD],
    &[RA, NO],
    &[RA, WD],
    &[RA, RC],
    &[RA, RC, WD],
    &[RA, RB, NO],
    &[RA, RB, WD],
    &[RA, RB, RC],
    &[RA, RB, RC, WD],
];
const FILL_SEQUENCES: [&[Slot]; 4] = [&[NO, WD, NO], &[NO, RB, WD, NO], &[RA, WD, NO], &[RA, RB, WD, NO]];
const LINE_SEQUENCE: &[Slot] = &[NO, RC, NO, WD];
const LINE_SEQUENCE_WITH_B: &[Slot] = &[NO, RB, NO, RC, Slot::Lost, WD];
/// Slots between a write to BLTSIZE and the first word, by the CPU and by the
/// Copper, whose own slot counts too. The last two of them have to be free.
const START_SLOTS: u8 = 3;
const COPPER_START_SLOTS: u8 = 5;
/// Slots that the CPU waits before a Blitter without priority lets it in.
const CPU_PATIENCE: u8 = 3;
/// Clocks from the end of `busy` to the interrupt.
const INTERRUPT_DELAY: u8 = 2;

#[derive(Clone)]
pub(crate) struct Blitter {
    pub con0: u16,
    pub con1: u16,
    pub first_mask: u16,
    pub last_mask: u16,
    /// Pointers, modulos and data registers of A, B, C and D.
    pub pointers: [u32; 4],
    pub modulos: [i16; 4],
    pub data: [u16; 3],
    /// What programs see. It ends with the last slot of the last word.
    pub busy: bool,
    /// What the Copper sees, a clock late.
    pub busy_for_copper: bool,
    pub zero: bool,

    width: u16,
    height: u16,
    column: u16,
    row: u16,
    slot: usize,
    /// Slots to go before the first word.
    delay: u8,
    /// Clocks to go before the interrupt.
    interrupt_delay: u8,
    /// There are slots left, although `busy` may have ended.
    working: bool,
    /// Only the result of the last word is left to write.
    finishing: bool,
    /// Previous words of A and B, for the shifters.
    previous: [u16; 2],
    b_shifted: u16,
    fill_carry: bool,
    pending: Option<(u32, u16)>,
    /// Line mode has already drawn a dot in this row.
    dot_drawn: bool,
    /// Slots in a row that the CPU has been waiting.
    cpu_waits: u8,
}

saved!(struct Blitter {
    con0, con1, first_mask, last_mask, pointers, modulos, data, busy, busy_for_copper, zero, width,
    height, column, row, slot, delay, interrupt_delay, working, finishing, previous, b_shifted,
    fill_carry, pending, dot_drawn, cpu_waits,
});

fn shift(previous: u16, word: u16, count: u16, descending: bool) -> u16 {
    if descending {
        (((word as u32) << 16 | previous as u32) >> (16 - count)) as u16
    } else {
        (((previous as u32) << 16 | word as u32) >> count) as u16
    }
}

/// Combines three words with any logic function of three inputs.
fn minterm(function: u8, a: u16, b: u16, c: u16) -> u16 {
    (0..8)
        .filter(|i| function >> i & 1 == 1)
        .map(|i| {
            (if i & 4 != 0 { a } else { !a }) & (if i & 2 != 0 { b } else { !b }) & if i & 1 != 0 { c } else { !c }
        })
        .fold(0, |sum, term| sum | term)
}

/// Fills from right to left, toggling at each set bit.
fn fill(word: u16, carry: &mut bool, inclusive: bool) -> u16 {
    (0..16).fold(0, |result, bit| {
        let edge = word >> bit & 1 == 1;
        let out = if inclusive { edge | *carry } else { edge ^ *carry };
        *carry ^= edge;
        result | (out as u16) << bit
    })
}

impl Blitter {
    pub fn new() -> Blitter {
        Blitter {
            con0: 0,
            con1: 0,
            first_mask: 0,
            last_mask: 0,
            pointers: [0; 4],
            modulos: [0; 4],
            data: [0; 3],
            busy: false,
            busy_for_copper: false,
            zero: true,
            width: 0,
            height: 0,
            column: 0,
            row: 0,
            slot: 0,
            delay: 0,
            interrupt_delay: 0,
            working: false,
            finishing: false,
            previous: [0; 2],
            b_shifted: 0,
            fill_carry: false,
            pending: None,
            dot_drawn: false,
            cpu_waits: 0,
        }
    }

    fn descending(&self) -> bool {
        self.con1 & (LINE | DESCENDING) == DESCENDING
    }

    /// Loads the B data register, which is shifted at once.
    pub fn set_b(&mut self, value: u16) {
        self.b_shifted = shift(self.previous[B], value, self.con1 >> 12, self.descending());
        self.previous[B] = value;
        self.data[B] = value;
    }

    /// A write to BLTSIZE starts the Blitter. Zero means the maximum size.
    pub fn start(&mut self, size: u16) {
        self.height = if size >> 6 == 0 { 1024 } else { size >> 6 };
        self.width = if size & 63 == 0 { 64 } else { size & 63 };
        (self.column, self.row, self.slot) = (0, 0, 0);
        self.delay = START_SLOTS;
        self.finishing = false;
        self.previous[A] = 0;
        if self.con0 & USE_B != 0 {
            self.previous[B] = 0;
        }
        self.fill_carry = self.con1 & FILL_CARRY != 0;
        self.pending = None;
        self.dot_drawn = false;
        self.zero = true;
        self.busy = true;
        self.working = true;
    }

    fn sequence(&self) -> &'static [Slot] {
        let line = self.con1 & LINE != 0;
        let fill = self.con1 & (FILL_INCLUSIVE | FILL_EXCLUSIVE) != 0;
        match line {
            true if self.con0 & USE_B != 0 => LINE_SEQUENCE_WITH_B,
            true => LINE_SEQUENCE,
            _ if fill && self.con0 & (USE_C | USE_D) == USE_D => FILL_SEQUENCES[(self.con0 >> 10 & 3) as usize],
            _ => SEQUENCES[(self.con0 >> 8 & 0xf) as usize],
        }
    }

    /// Moves a pointer past one word, and past the modulo at the end of a row.
    fn advance_pointer(&mut self, channel: usize) {
        let mut offset = 2;
        if self.column + 1 == self.width {
            offset += self.modulos[channel] as i32;
        }
        if self.descending() {
            offset = -offset;
        }
        self.pointers[channel] = self.pointers[channel].wrapping_add_signed(offset);
    }

    /// Works out the result of a word whose sources have been read.
    fn compute(&mut self) {
        let mut a = self.data[A];
        if self.column == 0 {
            a &= self.first_mask;
        }
        if self.column + 1 == self.width {
            a &= self.last_mask;
        }
        let shifted = shift(self.previous[A], a, self.con0 >> 12, self.descending());
        self.previous[A] = a;
        let mut result = minterm(self.con0 as u8, shifted, self.b_shifted, self.data[C]);
        if self.con1 & (FILL_INCLUSIVE | FILL_EXCLUSIVE) != 0 {
            result = fill(result, &mut self.fill_carry, self.con1 & FILL_INCLUSIVE != 0);
        }
        self.zero &= result == 0;
        if self.con0 & USE_D != 0 {
            self.pending = Some((self.pointers[D], result));
            self.advance_pointer(D);
        }
    }

    /// Moves on after a word. Returns true when there are no more.
    fn next_word(&mut self) -> bool {
        self.column += 1;
        if self.column < self.width {
            return false;
        }
        self.column = 0;
        self.fill_carry = self.con1 & FILL_CARRY != 0;
        self.row += 1;
        self.row == self.height
    }

    /// Works out one dot of a line. A holds the dot, B the pattern, and the
    /// low word of pointer A is the error term of the Bresenham algorithm.
    fn compute_dot(&mut self) {
        let mut a = (self.data[A] & self.first_mask) >> (self.con0 >> 12);
        if self.con1 & LINE_ONE_DOT != 0 && self.dot_drawn {
            a = 0;
        }
        self.dot_drawn = true;
        let pattern = self.data[B].rotate_right((self.con1 >> 12) as u32) & 1;
        let b = if pattern == 1 { 0xffff } else { 0 };
        let result = minterm(self.con0 as u8, a, b, self.data[C]);
        self.zero &= result == 0;
        if self.con0 & USE_C != 0 {
            self.pending = Some((self.pointers[D], result));
        }

        let x_major = self.con1 & LINE_X_MAJOR != 0;
        let negative = self.con1 & LINE_SIGN != 0;
        if !negative {
            self.step_line(!x_major, self.con1 & LINE_SOMETIMES_BACK != 0);
        }
        self.step_line(x_major, self.con1 & LINE_ALWAYS_BACK != 0);
        self.pointers[D] = self.pointers[C];

        if self.con0 & USE_A != 0 {
            let step = self.modulos[if negative { B } else { A }];
            let error = (self.pointers[A] as i16).wrapping_add(step);
            self.pointers[A] = self.pointers[A] & 0xffff_0000 | error as u16 as u32;
            self.con1 = self.con1 & !LINE_SIGN | if error < 0 { LINE_SIGN } else { 0 };
        }
        // The next dot uses the next bit of the pattern.
        self.con1 = self.con1 & 0x0fff | (self.con1 >> 12).wrapping_sub(1) << 12;
    }

    fn step_line(&mut self, horizontal: bool, back: bool) {
        let offset = if horizontal {
            let x = self.con0 >> 12;
            let (next, wraps) = if back {
                (x.wrapping_sub(1) & 15, x == 0)
            } else {
                ((x + 1) & 15, x == 15)
            };
            self.con0 = self.con0 & 0x0fff | next << 12;
            match (wraps, back) {
                (false, _) => 0,
                (true, true) => -2,
                (true, false) => 2,
            }
        } else {
            self.dot_drawn = false;
            let modulo = self.modulos[C] as i32;
            if back {
                -modulo
            } else {
                modulo
            }
        };
        self.pointers[C] = self.pointers[C].wrapping_add_signed(offset);
    }
}

impl Hardware {
    /// The write to BLTSIZE came from the Copper.
    pub(crate) fn started_by_copper(&mut self) {
        self.blitter.delay = COPPER_START_SLOTS;
    }

    /// Runs the Blitter for one slot. Returns whether it took the bus.
    pub(crate) fn blitter_slot(&mut self, taken: bool, cpu_waiting: bool) -> bool {
        self.blitter.busy_for_copper = self.blitter.busy;
        if self.blitter.interrupt_delay > 0 {
            self.blitter.interrupt_delay -= 1;
            if self.blitter.interrupt_delay == 0 {
                self.paula.intreq |= crate::paula::irq::BLIT;
            }
        }
        if !self.blitter.working {
            return false;
        }
        let enabled = self.agnus.dma_enabled(dma::BLITTER);
        match self.blitter.delay {
            0 => {}
            1 if !enabled || taken => return false,
            2 if taken => return false,
            _ => {
                self.blitter.delay -= 1;
                return false;
            }
        }
        if !enabled {
            return false;
        }
        if self.blitter.finishing {
            return self.last_write(taken);
        }
        // A program may have changed the channels, which makes the sequence shorter.
        let sequence = self.blitter.sequence();
        let slot = sequence.get(self.blitter.slot).copied().unwrap_or(Slot::Idle);
        if taken {
            if cpu_waiting {
                self.count_other_dma(slot);
            }
            return false;
        }
        let free = match slot {
            Slot::Idle => true,
            Slot::Write => self.blitter.pending.is_none(),
            Slot::Read(C) => self.blitter.con0 & USE_C == 0,
            _ => false,
        };
        if free {
            self.blitter.cpu_waits = 0;
            self.finish_slot();
            return false;
        }
        // Unless it has priority, the Blitter lets the CPU in after three slots.
        if cpu_waiting {
            if self.agnus.dmacon & dma::BLITTER_NASTY == 0 && self.blitter.cpu_waits == CPU_PATIENCE {
                self.blitter.cpu_waits = 0;
                return false;
            }
            self.blitter.cpu_waits += 1;
        } else {
            self.blitter.cpu_waits = 0;
        }
        match slot {
            Slot::Read(channel) => self.blitter_read(channel),
            Slot::Write => self.write_pending(),
            Slot::Idle | Slot::Lost => {}
        }
        self.finish_slot();
        true
    }

    /// Other DMA makes the CPU wait too. If that comes first, the CPU is next,
    /// but not after the last slot of a line, unless the Blitter wants to write.
    /// This follows from tests; the reason is not known.
    fn count_other_dma(&mut self, slot: Slot) {
        let writes = slot == Slot::Write && self.blitter.pending.is_some();
        let last = self.agnus.h == LINE_CLOCKS - 1;
        self.blitter.cpu_waits = match self.blitter.cpu_waits {
            0 if last && !writes => 0,
            0 => CPU_PATIENCE,
            waits => CPU_PATIENCE.min(waits + 1),
        };
    }

    /// The result of the last word is written in the first free slot, but not in
    /// the very next one.
    fn last_write(&mut self, taken: bool) -> bool {
        let first = std::mem::replace(&mut self.blitter.slot, 1) == 0;
        if first || taken {
            return false;
        }
        self.write_pending();
        self.blitter.working = false;
        true
    }

    fn write_pending(&mut self) {
        if let Some((addr, value)) = self.blitter.pending.take() {
            *self.memory.chip_mut(addr) = value;
        }
    }

    fn blitter_read(&mut self, channel: usize) {
        let word = self.memory.chip(self.blitter.pointers[channel]);
        if channel == B {
            self.blitter.set_b(word);
        } else {
            self.blitter.data[channel] = word;
        }
        if self.blitter.con1 & LINE == 0 {
            self.blitter.advance_pointer(channel);
        }
    }

    fn finish_slot(&mut self) {
        let blitter = &mut self.blitter;
        let line = blitter.con1 & LINE != 0;
        blitter.slot += 1;
        // A line is worked out between its read and its write.
        if line && blitter.slot + 1 == blitter.sequence().len() {
            blitter.compute_dot();
        }
        if blitter.slot < blitter.sequence().len() {
            return;
        }
        blitter.slot = 0;
        let last = if line {
            blitter.row += 1;
            blitter.row == blitter.height
        } else {
            blitter.compute();
            blitter.next_word()
        };
        if last {
            blitter.finishing = blitter.pending.is_some();
            blitter.working = blitter.finishing;
            blitter.busy = false;
            blitter.interrupt_delay = INTERRUPT_DELAY;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn minterms_match_their_truth_table() {
        let (a, b, c) = (0b1111_0000, 0b1100_1100, 0b1010_1010);
        for function in 0..=255 {
            assert_eq!(minterm(function, a, b, c) & 0xff, function as u16);
        }
    }

    #[test]
    fn fills_between_edges() {
        let mut carry = false;
        assert_eq!(fill(0b0001_0000_0100_0000, &mut carry, true), 0b0001_1111_1100_0000);
        assert!(!carry);
        assert_eq!(fill(0b0001_0000_0100_0000, &mut carry, false), 0b0000_1111_1100_0000);
        assert_eq!(fill(0b0000_0001_0000_0000, &mut carry, true), 0b1111_1111_0000_0000);
        assert!(carry, "an open edge continues in the next word");
    }

    #[test]
    fn shifts_across_words() {
        assert_eq!(shift(0x000f, 0x1230, 4, false), 0xf123);
        assert_eq!(shift(0xf000, 0x0123, 4, true), 0x123f);
        assert_eq!(shift(0xaaaa, 0x1234, 0, false), 0x1234);
        assert_eq!(shift(0xaaaa, 0x1234, 0, true), 0x1234);
    }
}
