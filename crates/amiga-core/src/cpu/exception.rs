//! Reset, interrupts, traps and address errors.

use super::{Cpu, Fault, Result, State};
use crate::bus::Bus;

pub(super) const ILLEGAL: u8 = 4;
pub(super) const DIVIDE_BY_ZERO: u8 = 5;
pub(super) const CHK: u8 = 6;
pub(super) const TRAPV: u8 = 7;
pub(super) const PRIVILEGE: u8 = 8;
const ADDRESS_ERROR: u8 = 3;
const TRACE: u8 = 9;
pub(super) const LINE_A: u8 = 10;
pub(super) const LINE_F: u8 = 11;
pub(super) const TRAP_0: u8 = 32;

impl Cpu {
    /// The reset sequence: loads the stack pointer and program counter from
    /// addresses 0 and 4, then fills the prefetch queue.
    pub fn reset<B: Bus>(&mut self, bus: &mut B) {
        self.set_supervisor(true);
        self.trace = false;
        self.trace_pending = false;
        self.nmi_pending = false;
        self.previous_level = 0;
        self.interrupt_mask = 7;
        self.state = State::Running;
        bus.idle(16);
        if self.load_reset_vectors(bus).is_err() {
            self.state = State::Halted;
        }
    }

    fn load_reset_vectors<B: Bus>(&mut self, bus: &mut B) -> Result {
        let mut words = [0u32; 4];
        for (i, word) in words.iter_mut().enumerate() {
            *word = self.read_word(bus, i as u32 * 2, true)? as u32;
        }
        self.a[7] = words[0] << 16 | words[1];
        self.jump(bus, words[2] << 16 | words[3])
    }

    /// Switches to supervisor mode without trace. Returns the old SR.
    fn begin_exception(&mut self) -> u16 {
        let sr = self.sr();
        self.set_supervisor(true);
        self.trace = false;
        self.state = State::Running;
        sr
    }

    /// Stacks PC and SR in the order of the real chip.
    fn stack_frame<B: Bus>(&mut self, bus: &mut B, sr: u16, return_pc: u32) -> Result {
        let sp = self.a[7].wrapping_sub(6);
        self.a[7] = sp;
        self.write_word(bus, sp.wrapping_add(4), return_pc as u16)?;
        self.write_word(bus, sp, sr)?;
        self.write_word(bus, sp.wrapping_add(2), (return_pc >> 16) as u16)
    }

    fn jump_to_vector<B: Bus>(&mut self, bus: &mut B, vector: u8) -> Result {
        let target = self.read(bus, vector as u32 * 4, super::Size::Long, false)?;
        self.pc = target;
        self.fault_pc = target.wrapping_sub(2);
        self.fetch(bus)?;
        bus.idle(2);
        self.next(bus)
    }

    /// Enters an exception caused by an instruction. The cycles before
    /// stacking differ, so the caller has already spent them.
    pub(super) fn exception<B: Bus>(&mut self, bus: &mut B, vector: u8, return_pc: u32) -> Result {
        let sr = self.begin_exception();
        self.stack_frame(bus, sr, return_pc)?;
        self.jump_to_vector(bus, vector)
    }

    /// Exceptions that replace the instruction instead of following it.
    pub(super) fn reject<B: Bus>(&mut self, bus: &mut B, vector: u8) -> Result {
        self.trace_pending = false;
        bus.idle(4);
        self.exception(bus, vector, self.instruction_address())
    }

    pub(super) fn enter_trace<B: Bus>(&mut self, bus: &mut B) {
        // A stopped CPU has not moved past the STOP instruction yet.
        self.leave_stop();
        bus.idle(4);
        let result = self.exception(bus, TRACE, self.instruction_address());
        self.finish(bus, result);
    }

    pub(super) fn enter_interrupt<B: Bus>(&mut self, bus: &mut B, level: u8) {
        self.leave_stop();
        if level == 7 {
            self.nmi_pending = false;
        }
        let result = self.interrupt(bus, level);
        self.finish(bus, result);
    }

    fn interrupt<B: Bus>(&mut self, bus: &mut B, level: u8) -> Result {
        let return_pc = self.instruction_address();
        let sr = self.begin_exception();
        self.interrupt_mask = level;
        bus.idle(6);
        let sp = self.a[7].wrapping_sub(6);
        self.a[7] = sp;
        self.write_word(bus, sp.wrapping_add(4), return_pc as u16)?;
        let vector = bus.acknowledge_interrupt(level);
        bus.idle(4);
        self.write_word(bus, sp, sr)?;
        self.write_word(bus, sp.wrapping_add(2), (return_pc >> 16) as u16)?;
        self.jump_to_vector(bus, vector)
    }

    fn leave_stop(&mut self) {
        if self.state == State::Stopped {
            self.pc = self.pc.wrapping_add(4);
            self.state = State::Running;
        }
    }

    fn finish<B: Bus>(&mut self, bus: &mut B, result: Result) {
        if let Err(fault) = result {
            self.enter_address_error(bus, fault);
        }
    }

    /// A second address error on the way halts the CPU.
    pub(super) fn enter_address_error<B: Bus>(&mut self, bus: &mut B, fault: Fault) {
        if self.address_error(bus, fault).is_err() {
            self.state = State::Halted;
        }
    }

    fn address_error<B: Bus>(&mut self, bus: &mut B, fault: Fault) -> Result {
        let status = self.opcode & 0xffe0 | (!fault.write as u16) << 4 | self.function_code(fault.program) as u16;
        let return_pc = self.fault_pc;
        let sr = self.begin_exception();
        bus.idle(8);
        self.stack_frame(bus, sr, return_pc)?;
        let sp = self.a[7].wrapping_sub(8);
        self.a[7] = sp;
        self.write_word(bus, sp.wrapping_add(6), self.opcode)?;
        self.write_word(bus, sp.wrapping_add(4), fault.addr as u16)?;
        self.write_word(bus, sp, status)?;
        self.write_word(bus, sp.wrapping_add(2), (fault.addr >> 16) as u16)?;
        self.jump_to_vector(bus, ADDRESS_ERROR)
    }
}
