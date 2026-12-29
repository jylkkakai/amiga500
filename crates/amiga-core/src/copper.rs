//! The Copper: a small processor in Agnus that writes registers in step with
//! the beam.

use crate::agnus::dma;
use crate::saved::saved;
use crate::Hardware;

/// The Copper gets every other slot, but never this one.
const FORBIDDEN_SLOT: u16 = 0xe0;
const LAST_SLOT: u16 = 0xe2;
/// The position that the Copper compares, relative to its slot.
const COMPARE_AHEAD: u16 = 2;

/// What the Copper does with its next slot.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum State {
    /// After a jump by the CPU or the start of a picture, a word is read and
    /// thrown away.
    Jump,
    /// After a jump of its own, the Copper throws away two slots.
    OwnJumpFirst,
    OwnJumpSecond,
    /// Read the first word of an instruction.
    Fetch,
    /// The same, and compare the beam for the SKIP before it.
    FetchAfterSkip,
    /// Read the second word.
    Operand,
    /// WAIT and SKIP first let a slot pass.
    PrepareWait,
    PrepareSkip,
    /// Compare the beam. This too needs a slot that is free. SKIP uses one as
    /// well, but compares later.
    Wait,
    Skip,
    /// Stopped by a write to a protected register, until the next restart.
    Stopped,
}

saved!(
    enum State {
        Jump,
        OwnJumpFirst,
        OwnJumpSecond,
        Fetch,
        FetchAfterSkip,
        Operand,
        PrepareWait,
        PrepareSkip,
        Wait,
        Skip,
        Stopped,
    }
);

#[derive(Clone)]
pub(crate) struct Copper {
    pub locations: [u32; 2],
    /// COPCON: may write the registers from $40 up to $7e.
    pub danger: bool,
    pc: u32,
    /// The list that a jump goes to.
    list: usize,
    ir: [u16; 2],
    state: State,
    skip_next: bool,
    /// Has to use the slot after the forbidden one.
    late: bool,
    /// Used that slot in the last clock.
    after_late: bool,
    /// Waits for a line that does not come before the end of this one.
    asleep: bool,
}

saved!(struct Copper {
    locations, danger, pc, list, ir, state, skip_next, late, after_late, asleep,
});

impl Copper {
    pub fn new() -> Copper {
        Copper {
            locations: [0; 2],
            danger: false,
            pc: 0,
            list: 0,
            ir: [0; 2],
            state: State::Stopped,
            skip_next: false,
            late: false,
            after_late: false,
            asleep: false,
        }
    }

    /// Restarts from list 0 or 1. The Copper takes the address only when it gets
    /// a slot, so it can still change while DMA is off.
    pub fn jump(&mut self, list: usize) {
        self.list = list;
        self.state = State::Jump;
        self.skip_next = false;
        self.asleep = false;
    }

    /// The beam has been moved.
    pub fn wake(&mut self) {
        self.asleep = false;
    }

    /// Restarts from list 0 at the start of a picture.
    pub fn start_frame(&mut self) {
        self.jump(0);
    }

    /// Compares the beam with the position of a WAIT or SKIP.
    fn beam_reached(&self, v: u16, h: u16) -> bool {
        // The top bit of the vertical position cannot be masked.
        let mask = self.ir[1] & 0x7ffe | 0x8000;
        let beam = v << 8 | h & 0xfe;
        beam & mask >= self.ir[0] & mask
    }

    /// Whether a WAIT is for a line after this one, whatever the column.
    fn line_is_later(&self, v: u16) -> bool {
        self.ir[1] & 0x7f00 == 0x7f00 && v & 0xff < self.ir[0] >> 8
    }

    /// Bit 15 of the second word is clear if the Blitter must be done too.
    fn waits_for_blitter(&self) -> bool {
        self.ir[1] & 0x8000 == 0
    }
}

impl Hardware {
    /// Runs the Copper. Returns whether it kept others from using the slot,
    /// which may be taken already.
    pub(crate) fn copper_slot(&mut self, taken: bool) -> bool {
        if !self.agnus.dma_enabled(dma::COPPER) {
            return false;
        }
        let h = self.agnus.h;
        if self.copper.asleep {
            if h < LAST_SLOT - 1 {
                return false;
            }
            self.copper.asleep = false;
        }
        // A read that wanted the forbidden slot gets the one after it.
        let late = std::mem::take(&mut self.copper.late);
        let after_late = std::mem::replace(&mut self.copper.after_late, late);
        if h & 1 != 0 && !late {
            return false;
        }
        match self.copper.state {
            State::Stopped => return false,
            // In the last slot these wait neither for the bus nor for the
            // refresh, but it comes too soon after a late read.
            State::OwnJumpFirst
            | State::OwnJumpSecond
            | State::PrepareWait
            | State::PrepareSkip
            | State::Wait
            | State::Skip
                if h == LAST_SLOT && !after_late => {}
            // The first slot after a jump never needs the bus.
            State::OwnJumpFirst if h != LAST_SLOT => {}
            _ if taken => return false,
            State::Jump | State::Fetch | State::FetchAfterSkip | State::Operand if h == FORBIDDEN_SLOT => {
                self.copper.late = true;
                return true;
            }
            _ if h == FORBIDDEN_SLOT => return false,
            _ => {}
        }
        match self.copper.state {
            State::Jump => {
                self.copper.pc = self.copper.locations[self.copper.list];
                self.copper.state = State::Fetch;
                true
            }
            State::OwnJumpFirst => {
                self.copper.state = State::OwnJumpSecond;
                true
            }
            State::OwnJumpSecond => {
                self.copper.pc = self.copper.locations[self.copper.list];
                self.copper.state = State::Fetch;
                true
            }
            State::Fetch | State::FetchAfterSkip => {
                if self.copper.state == State::FetchAfterSkip {
                    self.copper.skip_next = self.copper_condition();
                }
                self.copper.ir[0] = self.copper_read();
                self.copper.state = State::Operand;
                true
            }
            State::Operand => {
                self.copper.ir[1] = self.copper_read();
                self.copper_execute();
                true
            }
            State::PrepareWait => {
                self.copper.state = State::Wait;
                false
            }
            State::PrepareSkip => {
                self.copper.state = State::Skip;
                false
            }
            State::Wait => {
                if self.copper_condition() {
                    self.copper.state = State::Fetch;
                } else if (COMPARE_AHEAD..LAST_SLOT).contains(&h) {
                    self.copper.asleep = self.copper.line_is_later(self.agnus.v);
                }
                false
            }
            State::Skip => {
                self.copper.state = State::FetchAfterSkip;
                false
            }
            State::Stopped => false,
        }
    }

    fn copper_read(&mut self) -> u16 {
        let word = self.memory.chip(self.copper.pc);
        self.copper.pc = self.copper.pc.wrapping_add(2);
        word
    }

    fn copper_condition(&self) -> bool {
        let (v, h) = self.agnus.seen_beam(COMPARE_AHEAD);
        self.copper.beam_reached(v, h) && !(self.copper.waits_for_blitter() && self.blitter.busy_for_copper)
    }

    fn copper_execute(&mut self) {
        let [first, second] = self.copper.ir;
        self.copper.state = State::Fetch;
        let skipped = std::mem::take(&mut self.copper.skip_next);
        if first & 1 == 0 {
            let reg = first & 0x1fe;
            if reg < if self.copper.danger { 0x40 } else { 0x80 } {
                self.copper.state = State::Stopped;
            } else if !skipped {
                self.write_custom(reg, second);
                if reg == 0x058 {
                    self.started_by_copper();
                }
                if self.copper.state == State::Jump {
                    self.copper.state = State::OwnJumpFirst;
                }
            }
        } else if second & 1 == 0 {
            self.copper.state = State::PrepareWait;
        } else {
            self.copper.state = State::PrepareSkip;
        }
    }
}
