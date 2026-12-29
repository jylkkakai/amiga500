//! Motorola 68000.
//!
//! Instructions run through [`Cpu::step`]. Every bus access happens in the
//! order of the real chip, including the two-word prefetch queue, so the
//! [`Bus`] sees each access at the right cycle.

mod access;
mod alu;
pub mod decode;
pub mod disasm;
mod exception;
mod execute;

pub use alu::Flags;

use crate::bus::Bus;
use crate::saved::saved;
use decode::{decode, Size};

/// What the CPU is doing between instructions.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum State {
    Running,
    /// After `STOP`, until an interrupt arrives.
    Stopped,
    /// After a double fault, until reset.
    Halted,
}

saved!(
    enum State {
        Running,
        Stopped,
        Halted,
    }
);

/// An access to an odd address, which ends the instruction early.
#[derive(Clone, Copy, Debug)]
struct Fault {
    addr: u32,
    write: bool,
    program: bool,
}

type Result<T = ()> = std::result::Result<T, Fault>;

#[derive(Clone, Debug)]
pub struct Cpu {
    pub d: [u32; 8],
    /// `a[7]` is the active stack pointer.
    pub a: [u32; 8],
    /// The stack pointer of the mode that is not active.
    pub other_sp: u32,
    /// Address of the next word to prefetch. Between instructions this is the
    /// address of the current instruction plus four.
    pub pc: u32,
    /// Prefetch queue: the next opcode, then the word after it.
    pub prefetch: [u16; 2],
    pub flags: Flags,
    pub trace: bool,
    pub supervisor: bool,
    pub interrupt_mask: u8,
    pub state: State,

    /// Opcode being executed, as stacked by an address error.
    opcode: u16,
    /// Program counter to stack if the current access faults.
    fault_pc: u32,
    /// Interrupt level sampled during the last prefetch.
    sampled_level: u8,
    /// Level at the previous sample. Level 7 triggers on its change.
    previous_level: u8,
    nmi_pending: bool,
    trace_pending: bool,
}

saved!(struct Cpu {
    d, a, other_sp, pc, prefetch, flags, trace, supervisor, interrupt_mask, state, opcode, fault_pc,
    sampled_level, previous_level, nmi_pending, trace_pending,
});

impl Default for Cpu {
    fn default() -> Self {
        Cpu::new()
    }
}

impl Cpu {
    /// A CPU that still needs [`Cpu::reset`].
    pub fn new() -> Cpu {
        Cpu {
            d: [0; 8],
            a: [0; 8],
            other_sp: 0,
            pc: 0,
            prefetch: [0; 2],
            flags: Flags::default(),
            trace: false,
            supervisor: true,
            interrupt_mask: 7,
            state: State::Running,
            opcode: 0,
            fault_pc: 0,
            sampled_level: 0,
            previous_level: 0,
            nmi_pending: false,
            trace_pending: false,
        }
    }

    /// Address of the instruction that runs next.
    pub fn instruction_address(&self) -> u32 {
        self.pc.wrapping_sub(4)
    }

    pub fn sr(&self) -> u16 {
        (self.trace as u16) << 15
            | (self.supervisor as u16) << 13
            | (self.interrupt_mask as u16) << 8
            | self.flags.to_bits()
    }

    /// Sets the status register and swaps stack pointers if the mode changes.
    pub fn set_sr(&mut self, value: u16) {
        self.trace = value & 0x8000 != 0;
        self.interrupt_mask = (value >> 8 & 7) as u8;
        self.flags = Flags::from_bits(value);
        self.set_supervisor(value & 0x2000 != 0);
    }

    fn set_supervisor(&mut self, supervisor: bool) {
        if supervisor != self.supervisor {
            std::mem::swap(&mut self.a[7], &mut self.other_sp);
            self.supervisor = supervisor;
        }
    }

    pub fn usp(&self) -> u32 {
        if self.supervisor {
            self.other_sp
        } else {
            self.a[7]
        }
    }

    pub fn ssp(&self) -> u32 {
        if self.supervisor {
            self.a[7]
        } else {
            self.other_sp
        }
    }

    /// Runs one instruction, or enters a pending interrupt or trace exception.
    /// A stopped or halted CPU lets time pass instead.
    pub fn step<B: Bus>(&mut self, bus: &mut B) {
        if self.state == State::Halted {
            bus.idle(4);
            return;
        }
        if self.trace_pending {
            self.trace_pending = false;
            self.enter_trace(bus);
            return;
        }
        if let Some(level) = self.pending_interrupt() {
            self.enter_interrupt(bus, level);
            return;
        }
        if self.state == State::Stopped {
            bus.idle(2);
            self.sample_interrupts(bus);
            return;
        }
        self.execute_instruction(bus);
    }

    /// Runs one instruction without looking at interrupts or trace first.
    pub fn execute_instruction<B: Bus>(&mut self, bus: &mut B) {
        self.trace_pending = self.trace;
        self.opcode = self.prefetch[0];
        self.fault_pc = self.pc.wrapping_sub(2);
        if let Err(fault) = self.execute(bus, decode(self.opcode)) {
            self.trace_pending = false;
            self.enter_address_error(bus, fault);
        }
    }

    fn sample_interrupts<B: Bus>(&mut self, bus: &mut B) {
        let level = bus.interrupt_level();
        if level == 7 && self.previous_level != 7 {
            self.nmi_pending = true;
        }
        self.previous_level = level;
        self.sampled_level = level;
    }

    fn pending_interrupt(&self) -> Option<u8> {
        if self.nmi_pending {
            return Some(7);
        }
        (self.sampled_level > self.interrupt_mask).then_some(self.sampled_level)
    }

    fn write_dn(&mut self, n: u8, value: u32, size: Size) {
        let reg = &mut self.d[n as usize];
        *reg = *reg & !size.mask() | value & size.mask();
    }
}

fn sign_extend(value: u32, size: Size) -> u32 {
    match size {
        Size::Byte => value as i8 as u32,
        Size::Word => value as i16 as u32,
        Size::Long => value,
    }
}
