//! The Copper: a small processor in Agnus that writes registers in step with
//! the beam.

use crate::agnus::dma;
use crate::Hardware;

/// The Copper gets every other slot, but never this one.
const FORBIDDEN_SLOT: u16 = 0xe0;
const LAST_SLOT: u16 = 0xe2;
/// Slots that pass before the Copper reads its new list, if the CPU or the
/// start of a picture sends it there.
const JUMP_SLOTS: u8 = 1;
const FRAME_JUMP_SLOTS: u8 = 2;
/// The position that the Copper compares, relative to its slot.
const COMPARE_AHEAD: u16 = 2;

/// What the Copper does with its next slot.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum State {
    /// After a jump, some slots pass and two words are read and thrown away.
    Jump {
        slots: u8,
    },
    /// After a jump of its own, the Copper throws away two slots.
    OwnJumpFirst,
    OwnJumpSecond,
    /// Read the first word of an instruction.
    Fetch,
    /// Read the second word.
    Operand,
    /// WAIT and SKIP first let a slot pass.
    PrepareWait,
    PrepareSkip,
    /// Compare the beam. This too needs a slot that is free.
    Wait,
    Skip,
    /// Stopped by a write to a protected register, until the next restart.
    Stopped,
}

#[derive(Clone)]
pub(crate) struct Copper {
    pub locations: [u32; 2],
    /// COPCON: may write the registers from $40 up to $7e.
    pub danger: bool,
    pc: u32,
    ir: [u16; 2],
    state: State,
    skip_next: bool,
    /// Has to use the slot after the forbidden one.
    late: bool,
}

impl Copper {
    pub fn new() -> Copper {
        Copper {
            locations: [0; 2],
            danger: false,
            pc: 0,
            ir: [0; 2],
            state: State::Stopped,
            skip_next: false,
            late: false,
        }
    }

    /// Restarts from list 0 or 1.
    pub fn jump(&mut self, list: usize) {
        self.pc = self.locations[list];
        self.state = State::Jump { slots: JUMP_SLOTS };
        self.skip_next = false;
    }

    /// Restarts from list 0 at the start of a picture.
    pub fn start_frame(&mut self) {
        self.jump(0);
        self.state = State::Jump {
            slots: FRAME_JUMP_SLOTS,
        };
    }

    /// Compares the beam with the position of a WAIT or SKIP.
    fn beam_reached(&self, v: u16, h: u16) -> bool {
        // The top bit of the vertical position cannot be masked.
        let mask = self.ir[1] & 0x7ffe | 0x8000;
        let beam = v << 8 | h & 0xfe;
        beam & mask >= self.ir[0] & mask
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
        // A read that wanted the forbidden slot gets the one after it.
        let late = std::mem::take(&mut self.copper.late);
        if h & 1 != 0 && !late {
            return false;
        }
        match self.copper.state {
            State::Stopped => return false,
            // The first slot after a jump does not need the bus, except that the
            // last slot of a line comes too soon after a late read. The second
            // waits for others, but not for the refresh in that last slot.
            State::OwnJumpFirst if h != LAST_SLOT => {}
            State::OwnJumpSecond if h == LAST_SLOT => {}
            _ if taken => return false,
            State::Jump { .. } | State::Fetch | State::Operand if h == FORBIDDEN_SLOT => {
                self.copper.late = true;
                return true;
            }
            _ if h == FORBIDDEN_SLOT => return false,
            _ => {}
        }
        match self.copper.state {
            State::Jump { slots } => {
                self.copper.state = match slots {
                    1 => State::Fetch,
                    _ => State::Jump { slots: slots - 1 },
                };
                slots <= 2
            }
            State::OwnJumpFirst => {
                self.copper.state = State::OwnJumpSecond;
                true
            }
            State::OwnJumpSecond => {
                self.copper.state = State::Fetch;
                true
            }
            State::Fetch => {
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
                }
                false
            }
            State::Skip => {
                self.copper.skip_next = self.copper_condition();
                self.copper.state = State::Fetch;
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
        let (v, h) = self.agnus.beam(COMPARE_AHEAD);
        self.copper.beam_reached(v, h) && !(self.copper.waits_for_blitter() && self.blitter.busy)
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
                if let State::Jump { .. } = self.copper.state {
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
