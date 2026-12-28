//! Memory accesses, the prefetch queue and effective addresses.

use super::decode::{Ea, Size};
use super::{sign_extend, Cpu, Fault, Result};
use crate::bus::{Bus, FunctionCode, Lanes};

const ADDRESS_MASK: u32 = 0xff_ffff;

/// Where an operand is, once its effective address has been worked out.
#[derive(Clone, Copy, Debug)]
pub(super) enum Loc {
    Dn(u8),
    An(u8),
    Mem { addr: u32, program: bool },
    Imm(u32),
}

impl Cpu {
    pub(super) fn function_code(&self, program: bool) -> FunctionCode {
        match (self.supervisor, program) {
            (false, false) => FunctionCode::UserData,
            (false, true) => FunctionCode::UserProgram,
            (true, false) => FunctionCode::SupervisorData,
            (true, true) => FunctionCode::SupervisorProgram,
        }
    }

    pub(super) fn read_word<B: Bus>(&mut self, bus: &mut B, addr: u32, program: bool) -> Result<u16> {
        let fc = self.function_code(program);
        if addr & 1 != 0 {
            bus.misaligned(addr & ADDRESS_MASK, false, fc);
            return Err(Fault {
                addr,
                write: false,
                program,
            });
        }
        Ok(bus.read(addr & ADDRESS_MASK, Lanes::Word, fc))
    }

    pub(super) fn write_word<B: Bus>(&mut self, bus: &mut B, addr: u32, value: u16) -> Result {
        let fc = self.function_code(false);
        if addr & 1 != 0 {
            bus.misaligned(addr & ADDRESS_MASK, true, fc);
            return Err(Fault {
                addr,
                write: true,
                program: false,
            });
        }
        bus.write(addr & ADDRESS_MASK, value, Lanes::Word, fc);
        Ok(())
    }

    pub(super) fn read_byte<B: Bus>(&mut self, bus: &mut B, addr: u32, program: bool) -> u8 {
        let fc = self.function_code(program);
        let even = addr & ADDRESS_MASK & !1;
        if addr & 1 == 0 {
            (bus.read(even, Lanes::Upper, fc) >> 8) as u8
        } else {
            bus.read(even, Lanes::Lower, fc) as u8
        }
    }

    pub(super) fn write_byte<B: Bus>(&mut self, bus: &mut B, addr: u32, value: u8) {
        let lanes = if addr & 1 == 0 { Lanes::Upper } else { Lanes::Lower };
        let fc = self.function_code(false);
        bus.write(addr & ADDRESS_MASK & !1, u16::from_be_bytes([value, value]), lanes, fc);
    }

    /// Reads a value, high word first.
    pub(super) fn read<B: Bus>(&mut self, bus: &mut B, addr: u32, size: Size, program: bool) -> Result<u32> {
        Ok(match size {
            Size::Byte => self.read_byte(bus, addr, program) as u32,
            Size::Word => self.read_word(bus, addr, program)? as u32,
            Size::Long => {
                let high = self.read_word(bus, addr, program)? as u32;
                high << 16 | self.read_word(bus, addr.wrapping_add(2), program)? as u32
            }
        })
    }

    /// Writes a value, high word first.
    pub(super) fn write<B: Bus>(&mut self, bus: &mut B, addr: u32, value: u32, size: Size) -> Result {
        match size {
            Size::Byte => self.write_byte(bus, addr, value as u8),
            Size::Word => self.write_word(bus, addr, value as u16)?,
            Size::Long => {
                self.write_word(bus, addr, (value >> 16) as u16)?;
                self.write_word(bus, addr.wrapping_add(2), value as u16)?;
            }
        }
        Ok(())
    }

    /// Writes a value, low word first, as read-modify-write instructions do.
    pub(super) fn write_low_first<B: Bus>(&mut self, bus: &mut B, addr: u32, value: u32, size: Size) -> Result {
        if size != Size::Long {
            return self.write(bus, addr, value, size);
        }
        self.write_word(bus, addr.wrapping_add(2), value as u16)?;
        self.write_word(bus, addr, (value >> 16) as u16)
    }

    pub(super) fn push_long<B: Bus>(&mut self, bus: &mut B, value: u32) -> Result {
        self.a[7] = self.a[7].wrapping_sub(4);
        self.write(bus, self.a[7], value, Size::Long)
    }

    pub(super) fn pop_long<B: Bus>(&mut self, bus: &mut B) -> Result<u32> {
        let value = self.read(bus, self.a[7], Size::Long, false)?;
        self.a[7] = self.a[7].wrapping_add(4);
        Ok(value)
    }

    /// Fetches the word at `pc` into the second half of the queue.
    pub(super) fn fetch<B: Bus>(&mut self, bus: &mut B) -> Result {
        self.prefetch[1] = self.read_word(bus, self.pc, true)?;
        self.pc = self.pc.wrapping_add(2);
        Ok(())
    }

    /// Moves the queue on to the next instruction. This is the last prefetch of
    /// each instruction, where the CPU also looks at the interrupt lines.
    pub(super) fn next<B: Bus>(&mut self, bus: &mut B) -> Result {
        self.sample_interrupts(bus);
        self.prefetch[0] = self.prefetch[1];
        self.fetch(bus)
    }

    /// Takes an extension word from the queue and refills it.
    pub(super) fn extension<B: Bus>(&mut self, bus: &mut B) -> Result<u16> {
        let word = self.prefetch[1];
        self.fetch(bus)?;
        Ok(word)
    }

    pub(super) fn immediate<B: Bus>(&mut self, bus: &mut B, size: Size) -> Result<u32> {
        let first = self.extension(bus)? as u32;
        Ok(match size {
            Size::Byte => first & 0xff,
            Size::Word => first,
            Size::Long => first << 16 | self.extension(bus)? as u32,
        })
    }

    /// Fills the whole queue from a new address.
    pub(super) fn jump<B: Bus>(&mut self, bus: &mut B, target: u32) -> Result {
        self.pc = target;
        self.fetch(bus)?;
        self.next(bus)
    }

    /// Adds the index register and displacement of a brief extension word.
    pub(super) fn indexed(&self, base: u32, extension: u16) -> u32 {
        let n = (extension >> 12 & 7) as usize;
        let reg = if extension & 0x8000 != 0 { self.a[n] } else { self.d[n] };
        let index = if extension & 0x800 != 0 { reg } else { reg as i16 as u32 };
        base.wrapping_add(index).wrapping_add(extension as i8 as u32)
    }

    /// Step for (An)+ and -(An). The stack pointer always stays even.
    pub(super) fn increment(reg: u8, size: Size) -> u32 {
        if reg == 7 && size == Size::Byte {
            2
        } else {
            size.bytes()
        }
    }

    /// Works out an effective address. -(An) is updated here; (An)+ is updated
    /// by [`Cpu::post_increment`] once the operand has been read.
    ///
    /// Also sets the program counter an address error would stack, which depends
    /// on how far the microcode has got.
    pub(super) fn locate<B: Bus>(&mut self, bus: &mut B, ea: Ea, size: Size) -> Result<Loc> {
        let data = |addr| Loc::Mem { addr, program: false };
        let loc = match ea {
            Ea::Dn(r) => Loc::Dn(r),
            Ea::An(r) => Loc::An(r),
            Ea::Ind(r) | Ea::PostInc(r) => data(self.a[r as usize]),
            Ea::PreDec(r) => {
                bus.idle(2);
                let addr = self.a[r as usize].wrapping_sub(Cpu::increment(r, size));
                self.a[r as usize] = addr;
                data(addr)
            }
            Ea::Disp(r) => {
                let base = self.a[r as usize];
                data(base.wrapping_add(self.extension(bus)? as i16 as u32))
            }
            Ea::Index(r) => {
                bus.idle(2);
                let ext = self.extension(bus)?;
                data(self.indexed(self.a[r as usize], ext))
            }
            Ea::AbsW => data(self.extension(bus)? as i16 as u32),
            Ea::AbsL => data(self.immediate(bus, Size::Long)?),
            Ea::PcDisp => {
                let base = self.pc.wrapping_sub(2);
                let addr = base.wrapping_add(self.extension(bus)? as i16 as u32);
                Loc::Mem { addr, program: true }
            }
            Ea::PcIndex => {
                bus.idle(2);
                let base = self.pc.wrapping_sub(2);
                let ext = self.extension(bus)?;
                Loc::Mem {
                    addr: self.indexed(base, ext),
                    program: true,
                }
            }
            Ea::Imm => Loc::Imm(self.immediate(bus, size)?),
        };
        self.fault_pc = self.pc.wrapping_sub(match ea {
            Ea::PreDec(_) if size != Size::Long => 0,
            Ea::Disp(_) | Ea::Index(_) | Ea::PcDisp | Ea::PcIndex => 4,
            _ => 2,
        });
        Ok(loc)
    }

    pub(super) fn post_increment(&mut self, ea: Ea, size: Size) {
        if let Ea::PostInc(r) = ea {
            self.a[r as usize] = self.a[r as usize].wrapping_add(Cpu::increment(r, size));
        }
    }

    pub(super) fn load<B: Bus>(&mut self, bus: &mut B, loc: Loc, size: Size) -> Result<u32> {
        Ok(match loc {
            Loc::Dn(r) => self.d[r as usize] & size.mask(),
            Loc::An(r) => self.a[r as usize] & size.mask(),
            Loc::Imm(value) => value,
            Loc::Mem { addr, program } => self.read(bus, addr, size, program)?,
        })
    }

    /// Locates and reads a source operand.
    pub(super) fn operand<B: Bus>(&mut self, bus: &mut B, ea: Ea, size: Size) -> Result<u32> {
        Ok(self.operand_at(bus, ea, size)?.1)
    }

    pub(super) fn operand_at<B: Bus>(&mut self, bus: &mut B, ea: Ea, size: Size) -> Result<(Loc, u32)> {
        let loc = self.locate(bus, ea, size)?;
        let value = self.load(bus, loc, size);
        // A long access that faults leaves (An)+ alone, a word access does not.
        if value.is_ok() || size == Size::Word {
            self.post_increment(ea, size);
        }
        Ok((loc, value?))
    }

    /// Sign-extended operand for instructions that work on address registers.
    pub(super) fn address_operand<B: Bus>(&mut self, bus: &mut B, ea: Ea, size: Size) -> Result<u32> {
        Ok(sign_extend(self.operand(bus, ea, size)?, size))
    }
}
