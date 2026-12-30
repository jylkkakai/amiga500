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

/// A state with a second drive has that after the machine, then the bytes it
/// takes, and this. States without one are as they were before there was one.
const SECOND_DRIVE: &[u8; 8] = b"A500 DF1";

/// The state of the machine, and that of the second drive.
fn split_second_drive(state: &[u8]) -> Result<(&[u8], Option<&[u8]>), StateError> {
    let Some(state) = state.strip_suffix(SECOND_DRIVE) else {
        return Ok((state, None));
    };
    let split = || {
        let (state, len) = state.split_last_chunk()?;
        let start = state.len().checked_sub(u64::from_le_bytes(*len).try_into().ok()?)?;
        Some(state.split_at(start))
    };
    let (machine, second) = split().ok_or(StateError::Damaged)?;
    Ok((machine, Some(second)))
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
    /// includes the disks in the drives.
    pub fn save_state(&self) -> Vec<u8> {
        let rom = self.hardware.memory.rom_hash();
        let mut state = pack(self, rom);
        if let Some(second) = &self.hardware.second_drive {
            let second = pack(second, rom);
            state.extend(&second);
            state.extend((second.len() as u64).to_le_bytes());
            state.extend(SECOND_DRIVE);
        }
        state
    }

    /// Goes back to a saved moment. After an error nothing has changed.
    pub fn load_state(&mut self, state: &[u8]) -> Result<(), StateError> {
        let rom = self.hardware.memory.rom_hash();
        let (state, second) = split_second_drive(state)?;
        let mut machine: Machine = unpack(state, rom)?;
        machine.hardware.second_drive = second.map(|second| unpack(second, rom)).transpose()?;
        machine.hardware.memory.take_rom(&mut self.hardware.memory);
        *self = machine;
        Ok(())
    }

    /// The state of the CPU and its next instruction, for debugging.
    pub fn trace_line(&self) -> String {
        self.cpu.trace_line(|addr| self.hardware.peek(addr))
    }
}
