//! The complete computer.

use crate::bus::Bus;
use crate::cpu::Cpu;
use crate::hardware::Hardware;
use crate::memory::RomError;
use crate::saved::{pack, saved, unpack, StateError};

#[derive(Clone)]
pub struct Machine {
    pub cpu: Cpu,
    pub hardware: Hardware,
}

saved!(struct Machine { cpu, hardware });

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

    /// Presses or releases a key, by its Amiga key code. Control and both Amiga
    /// keys together reset the computer.
    pub fn key(&mut self, code: u8, down: bool) {
        if self.hardware.keyboard.key(code, down) {
            self.reset();
        }
    }

    /// Resets the computer. Memory keeps its contents.
    pub fn reset(&mut self) {
        self.hardware.reset_devices();
        self.cpu.reset(&mut self.hardware);
    }

    /// Everything about the machine at this moment, except for the ROM. This
    /// includes the disk in the drive.
    pub fn save_state(&self) -> Vec<u8> {
        pack(self, self.hardware.memory.rom_hash())
    }

    /// Goes back to a saved moment. After an error nothing has changed.
    pub fn load_state(&mut self, state: &[u8]) -> Result<(), StateError> {
        let mut machine: Machine = unpack(state, self.hardware.memory.rom_hash())?;
        machine.hardware.memory.take_rom(&mut self.hardware.memory);
        *self = machine;
        Ok(())
    }

    /// The state of the CPU and its next instruction, for debugging.
    pub fn trace_line(&self) -> String {
        self.cpu.trace_line(|addr| self.hardware.peek(addr))
    }
}
