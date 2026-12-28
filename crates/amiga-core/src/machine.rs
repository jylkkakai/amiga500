//! The complete computer.

use crate::cpu::Cpu;
use crate::hardware::Hardware;
use crate::memory::RomError;

pub struct Machine {
    pub cpu: Cpu,
    pub hardware: Hardware,
}

impl Machine {
    /// Turns on an Amiga 500 with the given Kickstart ROM.
    pub fn new(rom: &[u8]) -> Result<Machine, RomError> {
        let mut machine = Machine {
            cpu: Cpu::new(),
            hardware: Hardware::new(rom)?,
        };
        machine.cpu.reset(&mut machine.hardware);
        Ok(machine)
    }

    /// Runs one CPU instruction.
    pub fn step(&mut self) {
        self.cpu.step(&mut self.hardware);
    }

    /// Runs until the next picture is complete.
    pub fn run_frame(&mut self) {
        let frames = self.hardware.frames();
        while self.hardware.frames() == frames {
            self.step();
        }
    }

    /// The state of the CPU and its next instruction, for debugging.
    pub fn trace_line(&self) -> String {
        self.cpu.trace_line(|addr| self.hardware.peek(addr))
    }
}
