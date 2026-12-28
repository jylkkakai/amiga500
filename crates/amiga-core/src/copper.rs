//! The Copper: a small processor in Agnus that writes registers in step with
//! the beam.

use crate::agnus::dma;
use crate::Hardware;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum State {
    /// After a jump, two words are read and thrown away.
    Jump,
    Jumped,
    /// About to read the first word of an instruction.
    Fetch,
    /// About to read the second word.
    Operand,
    Waiting,
    /// One more cycle passes after a wait is over.
    WakeUp,
    /// Stopped by a write to a protected register, until the next restart.
    Stopped,
}

pub(crate) struct Copper {
    pub locations: [u32; 2],
    /// COPCON: may write the registers from $40 up to $7e.
    pub danger: bool,
    pc: u32,
    ir: [u16; 2],
    state: State,
    skip_next: bool,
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
        }
    }

    /// Restarts from list 0 or 1.
    pub fn jump(&mut self, list: usize) {
        self.pc = self.locations[list];
        self.state = State::Jump;
        self.skip_next = false;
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
    /// Runs the Copper in a slot that is free. Returns whether it used the bus.
    pub(crate) fn copper_slot(&mut self) -> bool {
        // The Copper only gets every other slot.
        if self.agnus.h & 1 != 0 || !self.agnus.dma_enabled(dma::COPPER) {
            return false;
        }
        match self.copper.state {
            State::Stopped => false,
            State::Jump => {
                self.copper.state = State::Jumped;
                true
            }
            State::Jumped => {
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
            State::Waiting => {
                if self.copper_condition() {
                    self.copper.state = State::WakeUp;
                }
                false
            }
            State::WakeUp => {
                self.copper.state = State::Fetch;
                false
            }
        }
    }

    fn copper_read(&mut self) -> u16 {
        let word = self.memory.chip(self.copper.pc);
        self.copper.pc = self.copper.pc.wrapping_add(2);
        word
    }

    fn copper_condition(&self) -> bool {
        self.copper.beam_reached(self.agnus.v, self.agnus.h) && !(self.copper.waits_for_blitter() && self.blitter.busy)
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
            }
        } else if second & 1 == 0 {
            self.copper.state = State::Waiting;
        } else {
            self.copper.skip_next = self.copper_condition();
        }
    }
}
