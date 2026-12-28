//! Execution of each instruction.

use super::access::Loc;
use super::alu::{divs_cycles, divu_cycles, mul_cycles, Flags};
use super::decode::{Alu, BitOp, Count, Ea, Instr, Size, Unary};
use super::{exception, sign_extend, Cpu, Fault, Result, State};
use crate::bus::Bus;

impl Cpu {
    pub(super) fn execute<B: Bus>(&mut self, bus: &mut B, instr: Instr) -> Result {
        match instr {
            Instr::Illegal => self.reject(bus, exception::ILLEGAL),
            Instr::LineA => self.reject(bus, exception::LINE_A),
            Instr::LineF => self.reject(bus, exception::LINE_F),

            Instr::Move { size, src, dst } => self.op_move(bus, size, src, dst),
            Instr::Movea { size, src, an } => {
                let value = self.address_operand(bus, src, size)?;
                self.a[an as usize] = value;
                self.next(bus)
            }
            Instr::Moveq { dn, data } => {
                self.d[dn as usize] = data as u32;
                self.flags.set_logic(data as u32, Size::Long);
                self.next(bus)
            }
            Instr::Movep { dn, an, size, to_mem } => self.op_movep(bus, dn, an, size, to_mem),
            Instr::MovemStore { size, ea } => self.op_movem_store(bus, size, ea),
            Instr::MovemLoad { size, ea } => self.op_movem_load(bus, size, ea),
            Instr::Lea { an, ea } => {
                self.a[an as usize] = self.address_only(bus, ea)?;
                self.next(bus)
            }
            Instr::Pea(ea) => {
                let addr = self.address_only(bus, ea)?;
                if matches!(ea, Ea::AbsW | Ea::AbsL) {
                    self.push_long(bus, addr)?;
                    self.next(bus)
                } else {
                    self.next(bus)?;
                    self.push_long(bus, addr)
                }
            }
            Instr::Link(an) => {
                let disp = self.extension(bus)? as i16 as u32;
                // LINK A7 stores the already decremented stack pointer.
                let value = if an == 7 {
                    self.a[7].wrapping_sub(4)
                } else {
                    self.a[an as usize]
                };
                self.push_long(bus, value)?;
                self.a[an as usize] = self.a[7];
                self.a[7] = self.a[7].wrapping_add(disp);
                self.next(bus)
            }
            Instr::Unlk(an) => {
                let frame = self.a[an as usize];
                self.fault_pc = self.pc;
                let value = self.read(bus, frame, Size::Long, false)?;
                self.a[7] = frame.wrapping_add(4);
                self.a[an as usize] = value;
                self.next(bus)
            }
            Instr::ExgDD(x, y) => {
                self.d.swap(x as usize, y as usize);
                self.next_then_idle(bus, 2)
            }
            Instr::ExgAA(x, y) => {
                self.a.swap(x as usize, y as usize);
                self.next_then_idle(bus, 2)
            }
            Instr::ExgDA(x, y) => {
                std::mem::swap(&mut self.d[x as usize], &mut self.a[y as usize]);
                self.next_then_idle(bus, 2)
            }
            Instr::Swap(dn) => {
                let value = self.d[dn as usize].rotate_left(16);
                self.d[dn as usize] = value;
                self.flags.set_logic(value, Size::Long);
                self.next(bus)
            }
            Instr::Ext { size, dn } => {
                let from = if size == Size::Word { Size::Byte } else { Size::Word };
                let value = sign_extend(self.d[dn as usize], from);
                self.write_dn(dn, value, size);
                self.flags.set_logic(value, size);
                self.next(bus)
            }

            Instr::AluToReg { op, size, dn, ea } => {
                let src = self.operand(bus, ea, size)?;
                let result = self.flags.alu(op, self.d[dn as usize], src, size);
                if op != Alu::Cmp {
                    self.write_dn(dn, result, size);
                }
                self.next(bus)?;
                if size == Size::Long {
                    bus.idle(if ea.is_reg_or_imm() && op != Alu::Cmp { 4 } else { 2 });
                }
                Ok(())
            }
            Instr::AluToEa { op, size, dn, ea } => {
                let src = self.d[dn as usize];
                self.modify(bus, ea, size, 4, |flags, dst| flags.alu(op, dst, src, size))
            }
            Instr::AluA { op, size, an, ea } => {
                let src = self.address_operand(bus, ea, size)?;
                let dst = self.a[an as usize];
                match op {
                    Alu::Add => self.a[an as usize] = dst.wrapping_add(src),
                    Alu::Sub => self.a[an as usize] = dst.wrapping_sub(src),
                    _ => {
                        self.flags.alu(Alu::Cmp, dst, src, Size::Long);
                    }
                }
                let short = op == Alu::Cmp || size == Size::Long && !ea.is_reg_or_imm();
                self.next_then_idle(bus, if short { 2 } else { 4 })
            }
            Instr::AluImm { op, size, ea } => {
                let src = self.immediate(bus, size)?;
                if op == Alu::Cmp {
                    let dst = self.operand(bus, ea, size)?;
                    self.flags.alu(op, dst, src, size);
                    let idle = if size == Size::Long && ea.is_reg() { 2 } else { 0 };
                    return self.next_then_idle(bus, idle);
                }
                self.modify(bus, ea, size, 4, |flags, dst| flags.alu(op, dst, src, size))
            }
            Instr::Quick {
                sub,
                data,
                ea: Ea::An(an),
                ..
            } => {
                let reg = &mut self.a[an as usize];
                *reg = if sub {
                    reg.wrapping_sub(data as u32)
                } else {
                    reg.wrapping_add(data as u32)
                };
                self.next_then_idle(bus, 4)
            }
            Instr::Quick { sub, data, size, ea } => {
                let op = if sub { Alu::Sub } else { Alu::Add };
                self.modify(bus, ea, size, 4, |flags, dst| flags.alu(op, dst, data as u32, size))
            }
            Instr::ImmToCcr(op) => {
                let imm = self.extension(bus)?;
                let ccr = combine(op, self.flags.to_bits(), imm);
                self.flags = Flags::from_bits(ccr);
                bus.idle(8);
                self.refill(bus)
            }
            Instr::ImmToSr(op) => {
                if !self.supervisor {
                    return self.reject(bus, exception::PRIVILEGE);
                }
                let imm = self.extension(bus)?;
                bus.idle(8);
                self.set_sr(combine(op, self.sr(), imm));
                self.refill(bus)
            }
            Instr::Unary { op, size, ea } => self.modify(bus, ea, size, 2, |flags, dst| match op {
                Unary::Neg => flags.alu(Alu::Sub, 0, dst, size),
                Unary::Negx => flags.extended(true, 0, dst, size),
                Unary::Not => flags.alu(Alu::Eor, dst, size.mask(), size),
                Unary::Clr => flags.alu(Alu::And, 0, 0, size),
            }),
            Instr::Tst { size, ea } => {
                let value = self.operand(bus, ea, size)?;
                self.flags.set_logic(value, size);
                self.next(bus)
            }
            Instr::Extended {
                sub,
                size,
                rx,
                ry,
                mem: false,
            } => {
                let (dst, src) = (self.d[rx as usize], self.d[ry as usize]);
                let result = self.flags.extended(sub, dst, src, size);
                self.write_dn(rx, result, size);
                self.next_then_idle(bus, if size == Size::Long { 4 } else { 0 })
            }
            Instr::Extended {
                sub,
                size,
                rx,
                ry,
                mem: true,
            } => self.op_extended_mem(bus, sub, size, rx, ry),
            Instr::Cmpm { size, ax, ay } => {
                self.fault_pc = self.pc;
                let src_addr = self.a[ay as usize];
                let src = self.read(bus, src_addr, size, false);
                // If this faults, the first word has already been counted.
                let step = if src.is_ok() { Cpu::increment(ay, size) } else { 2 };
                self.a[ay as usize] = src_addr.wrapping_add(step);
                let src = src?;
                let dst_addr = self.a[ax as usize];
                let dst = self.read(bus, dst_addr, size, false)?;
                self.post_increment(Ea::PostInc(ax), size);
                self.flags.alu(Alu::Cmp, dst, src, size);
                self.next(bus)
            }
            Instr::Bcd {
                sub,
                rx,
                ry,
                mem: false,
            } => {
                let (dst, src) = (self.d[rx as usize] as u8, self.d[ry as usize] as u8);
                let result = if sub {
                    self.flags.sbcd(dst, src)
                } else {
                    self.flags.abcd(dst, src)
                };
                self.write_dn(rx, result as u32, Size::Byte);
                self.next_then_idle(bus, 2)
            }
            Instr::Bcd { sub, rx, ry, mem: true } => {
                bus.idle(2);
                let src_addr = self.pre_decrement(ry, Size::Byte);
                let src = self.read_byte(bus, src_addr, false);
                let dst_addr = self.pre_decrement(rx, Size::Byte);
                let dst = self.read_byte(bus, dst_addr, false);
                let result = if sub {
                    self.flags.sbcd(dst, src)
                } else {
                    self.flags.abcd(dst, src)
                };
                self.next(bus)?;
                self.write_byte(bus, dst_addr, result);
                Ok(())
            }
            Instr::Nbcd(ea) => {
                let (loc, value) = self.operand_at(bus, ea, Size::Byte)?;
                let result = self.flags.sbcd(0, value as u8);
                self.next(bus)?;
                self.store_result(bus, loc, result as u32, Size::Byte, 2)
            }
            Instr::Mul { signed, dn, ea } => {
                let src = self.operand(bus, ea, Size::Word)? as u16;
                let dst = self.d[dn as usize] as u16;
                let result = if signed {
                    (src as i16 as i32 * dst as i16 as i32) as u32
                } else {
                    src as u32 * dst as u32
                };
                self.d[dn as usize] = result;
                self.flags.set_logic(result, Size::Long);
                self.next_then_idle(bus, mul_cycles(src, signed))
            }
            Instr::Div { signed, dn, ea } => self.op_div(bus, signed, dn, ea),
            Instr::Chk { dn, ea } => self.op_chk(bus, dn, ea),

            Instr::ShiftReg {
                kind,
                left,
                size,
                count,
                dn,
            } => {
                let count = match count {
                    Count::Imm(n) => n as u32,
                    Count::Reg(r) => self.d[r as usize] & 63,
                };
                let result = self.flags.shift(kind, left, self.d[dn as usize], count, size);
                self.write_dn(dn, result, size);
                self.next_then_idle(bus, 2 * count + if size == Size::Long { 4 } else { 2 })
            }
            Instr::ShiftMem { kind, left, ea } => self.modify(bus, ea, Size::Word, 0, |flags, dst| {
                flags.shift(kind, left, dst, 1, Size::Word)
            }),
            Instr::Bit { op, bit, ea } => self.op_bit(bus, op, bit, ea),
            Instr::Tas(ea) => {
                let (loc, value) = self.operand_at(bus, ea, Size::Byte)?;
                self.flags.set_logic(value, Size::Byte);
                match loc {
                    Loc::Mem { addr, .. } => {
                        bus.idle(2);
                        self.write_byte(bus, addr, value as u8 | 0x80);
                    }
                    Loc::Dn(r) => self.write_dn(r, value | 0x80, Size::Byte),
                    _ => {}
                }
                self.next(bus)
            }
            Instr::Scc { cc, ea } => {
                let set = self.flags.test(cc);
                let (loc, _) = self.operand_at(bus, ea, Size::Byte)?;
                self.next(bus)?;
                self.store_result(bus, loc, if set { 0xff } else { 0 }, Size::Byte, 2 * set as u32)
            }

            Instr::Bcc { cc, disp } => {
                let base = self.pc.wrapping_sub(2);
                if self.flags.test(cc) {
                    let disp = if disp == 0 {
                        self.prefetch[1] as i16 as u32
                    } else {
                        disp as u32
                    };
                    bus.idle(2);
                    return self.jump(bus, base.wrapping_add(disp));
                }
                bus.idle(4);
                if disp == 0 {
                    self.fetch(bus)?;
                }
                self.next(bus)
            }
            Instr::Bsr { disp } => {
                let base = self.pc.wrapping_sub(2);
                let (return_pc, disp) = if disp == 0 {
                    (self.pc, self.prefetch[1] as i16 as u32)
                } else {
                    (base, disp as u32)
                };
                bus.idle(2);
                self.push_long(bus, return_pc)?;
                let target = base.wrapping_add(disp);
                self.fault_pc = target;
                self.jump(bus, target)
            }
            Instr::Dbcc { cc, dn } => self.op_dbcc(bus, cc, dn),
            Instr::Jmp(ea) => {
                let target = self.jump_target(bus, ea)?;
                self.jump(bus, target)
            }
            Instr::Jsr(ea) => {
                let target = self.jump_target(bus, ea)?;
                let return_pc = match ea {
                    Ea::Ind(_) => self.pc.wrapping_sub(2),
                    _ => self.pc,
                };
                self.fault_pc = return_pc;
                self.pc = target;
                self.fetch(bus)?;
                self.push_long(bus, return_pc)?;
                self.next(bus)
            }
            Instr::Rts => {
                let target = self.pop_long(bus)?;
                self.jump(bus, target)
            }
            Instr::Rtr => {
                let (ccr, target) = self.pop_frame(bus)?;
                self.flags = Flags::from_bits(ccr);
                self.jump(bus, target)
            }
            Instr::Rte => {
                if !self.supervisor {
                    return self.reject(bus, exception::PRIVILEGE);
                }
                let (sr, target) = self.pop_frame(bus)?;
                self.set_sr(sr);
                self.jump(bus, target)
            }

            Instr::MoveFromSr(ea) => {
                let (loc, _) = self.operand_at(bus, ea, Size::Word)?;
                self.next(bus)?;
                self.store_result(bus, loc, self.sr() as u32, Size::Word, 2)
            }
            Instr::MoveToCcr(ea) => {
                let value = self.operand(bus, ea, Size::Word)?;
                self.flags = Flags::from_bits(value as u16);
                bus.idle(4);
                self.refill(bus)
            }
            Instr::MoveToSr(ea) => {
                if !self.supervisor {
                    return self.reject(bus, exception::PRIVILEGE);
                }
                let value = self.operand(bus, ea, Size::Word)?;
                bus.idle(4);
                self.set_sr(value as u16);
                self.refill(bus)
            }
            Instr::MoveToUsp(an) => {
                if !self.supervisor {
                    return self.reject(bus, exception::PRIVILEGE);
                }
                self.other_sp = self.a[an as usize];
                self.next(bus)
            }
            Instr::MoveFromUsp(an) => {
                if !self.supervisor {
                    return self.reject(bus, exception::PRIVILEGE);
                }
                self.a[an as usize] = self.other_sp;
                self.next(bus)
            }
            Instr::Stop => {
                if !self.supervisor {
                    return self.reject(bus, exception::PRIVILEGE);
                }
                self.set_sr(self.prefetch[1]);
                self.state = State::Stopped;
                bus.idle(4);
                self.sample_interrupts(bus);
                Ok(())
            }
            Instr::Reset => {
                if !self.supervisor {
                    return self.reject(bus, exception::PRIVILEGE);
                }
                bus.reset_devices();
                bus.idle(128);
                self.next(bus)
            }
            Instr::Nop => self.next(bus),
            Instr::Trap(n) => {
                bus.idle(4);
                self.exception(bus, exception::TRAP_0 + n, self.pc.wrapping_sub(2))
            }
            Instr::Trapv => {
                self.next(bus)?;
                if self.flags.v {
                    return self.exception(bus, exception::TRAPV, self.instruction_address());
                }
                Ok(())
            }
        }
    }

    fn next_then_idle<B: Bus>(&mut self, bus: &mut B, cycles: u32) -> Result {
        self.next(bus)?;
        if cycles > 0 {
            bus.idle(cycles);
        }
        Ok(())
    }

    /// Fetches the word after the current one again. Instructions that change
    /// SR do this because the new mode may see different memory.
    fn refill<B: Bus>(&mut self, bus: &mut B) -> Result {
        self.pc = self.pc.wrapping_sub(2);
        self.fetch(bus)?;
        self.next(bus)
    }

    /// Read, modify, prefetch, write. `long_idle` is the extra time a long
    /// operation on a register takes.
    fn modify<B: Bus>(
        &mut self,
        bus: &mut B,
        ea: Ea,
        size: Size,
        long_idle: u32,
        op: impl FnOnce(&mut Flags, u32) -> u32,
    ) -> Result {
        let (loc, value) = self.operand_at(bus, ea, size)?;
        let result = op(&mut self.flags, value);
        self.next(bus)?;
        self.store_result(bus, loc, result, size, if size == Size::Long { long_idle } else { 0 })
    }

    fn store_result<B: Bus>(&mut self, bus: &mut B, loc: Loc, value: u32, size: Size, reg_idle: u32) -> Result {
        match loc {
            Loc::Mem { addr, .. } => self.write_low_first(bus, addr, value, size)?,
            Loc::Dn(r) => {
                self.write_dn(r, value, size);
                if reg_idle > 0 {
                    bus.idle(reg_idle);
                }
            }
            Loc::An(_) | Loc::Imm(_) => unreachable!("not a data alterable operand"),
        }
        Ok(())
    }

    fn pre_decrement(&mut self, an: u8, size: Size) -> u32 {
        let reg = &mut self.a[an as usize];
        *reg = reg.wrapping_sub(Cpu::increment(an, size));
        *reg
    }

    fn op_move<B: Bus>(&mut self, bus: &mut B, size: Size, src: Ea, dst: Ea) -> Result {
        let value = self.operand(bus, src, size)?;
        let old_flags = self.flags;
        let result = self.finish_move(bus, size, src, dst, value);
        if size == Size::Long && matches!(result, Err(Fault { write: true, .. })) {
            self.set_faulted_move_flags(src, dst, value, old_flags);
        }
        result
    }

    /// MOVE.L sets the flags in two steps, one per word. If the write faults,
    /// they show how far it got.
    fn set_faulted_move_flags(&mut self, src: Ea, dst: Ea, value: u32, old: Flags) {
        let indirect = matches!(dst, Ea::Ind(_) | Ea::PostInc(_));
        if src.is_reg_or_imm() {
            match dst {
                _ if indirect => self.flags = old,
                Ea::Disp(_) | Ea::Index(_) => {
                    self.flags.v = old.v;
                    self.flags.c = old.c;
                }
                _ => {}
            }
        } else if indirect || dst == Ea::AbsL {
            self.flags.set_nz(value, Size::Word);
        }
    }

    fn finish_move<B: Bus>(&mut self, bus: &mut B, size: Size, src: Ea, dst: Ea, value: u32) -> Result {
        match dst {
            Ea::Dn(r) => {
                self.flags.set_logic(value, size);
                self.write_dn(r, value, size);
                self.next(bus)
            }
            Ea::PreDec(r) => {
                self.flags.set_logic(value, size);
                self.next(bus)?;
                self.fault_pc = self.pc.wrapping_sub(2);
                let old = self.a[r as usize];
                let addr = self.pre_decrement(r, size);
                let result = self.write_low_first(bus, addr, value, size);
                if result.is_err() {
                    if size == Size::Long {
                        self.a[r as usize] = old;
                    } else {
                        // The next opcode is already in the instruction register.
                        self.opcode = self.prefetch[0];
                    }
                }
                result
            }
            // With the source in memory, the last extension word is used
            // straight from the queue and refilled after the write.
            Ea::AbsL if !src.is_reg_or_imm() => {
                let high = self.extension(bus)? as u32;
                let addr = high << 16 | self.prefetch[1] as u32;
                self.fault_pc = self.pc.wrapping_sub(2);
                self.flags.set_logic(value, size);
                self.write(bus, addr, value, size)?;
                self.fetch(bus)?;
                self.next(bus)
            }
            _ => {
                let loc = self.locate(bus, dst, size)?;
                let indirect = matches!(dst, Ea::Ind(_) | Ea::PostInc(_));
                self.fault_pc = self.pc.wrapping_sub(if indirect { 0 } else { 2 });
                self.flags.set_logic(value, size);
                if let Loc::Mem { addr, .. } = loc {
                    self.write(bus, addr, value, size)?;
                }
                self.post_increment(dst, size);
                self.next(bus)
            }
        }
    }

    fn op_movep<B: Bus>(&mut self, bus: &mut B, dn: u8, an: u8, size: Size, to_mem: bool) -> Result {
        let base = self.a[an as usize];
        let mut addr = base.wrapping_add(self.extension(bus)? as i16 as u32);
        let mut value = self.d[dn as usize];
        let count = size.bytes();
        for i in (0..count).rev() {
            if to_mem {
                self.write_byte(bus, addr, (value >> (8 * i)) as u8);
            } else {
                value = value << 8 | self.read_byte(bus, addr, false) as u32;
            }
            addr = addr.wrapping_add(2);
        }
        if !to_mem {
            self.write_dn(dn, value, size);
        }
        self.next(bus)
    }

    fn movem_register(&mut self, n: usize) -> &mut u32 {
        if n < 8 {
            &mut self.d[n]
        } else {
            &mut self.a[n - 8]
        }
    }

    fn op_movem_store<B: Bus>(&mut self, bus: &mut B, size: Size, ea: Ea) -> Result {
        let list = self.extension(bus)?;
        if let Ea::PreDec(r) = ea {
            // The list is reversed, and An itself is stored with its old value.
            self.fault_pc = self.pc;
            let mut addr = self.a[r as usize];
            for i in (0..16).filter(|i| list >> i & 1 == 1) {
                let value = *self.movem_register(15 - i);
                addr = addr.wrapping_sub(size.bytes());
                self.write_low_first(bus, addr, value, size)?;
            }
            self.a[r as usize] = addr;
            return self.next(bus);
        }
        if let Loc::Mem { mut addr, .. } = self.locate(bus, ea, size)? {
            self.fault_pc = self.pc;
            for i in (0..16).filter(|i| list >> i & 1 == 1) {
                let value = *self.movem_register(i);
                self.write(bus, addr, value, size)?;
                addr = addr.wrapping_add(size.bytes());
            }
        }
        self.next(bus)
    }

    fn op_movem_load<B: Bus>(&mut self, bus: &mut B, size: Size, ea: Ea) -> Result {
        let list = self.extension(bus)?;
        if let Loc::Mem { mut addr, program } = self.locate(bus, ea, size)? {
            self.fault_pc = self.pc;
            for i in (0..16).filter(|i| list >> i & 1 == 1) {
                let value = self.read(bus, addr, size, program)?;
                *self.movem_register(i) = sign_extend(value, size);
                addr = addr.wrapping_add(size.bytes());
            }
            // The chip always reads one word too many.
            self.read_word(bus, addr, program)?;
            if let Ea::PostInc(r) = ea {
                self.a[r as usize] = addr;
            }
        }
        self.next(bus)
    }

    /// Effective address for LEA and PEA, which do not read the operand.
    fn address_only<B: Bus>(&mut self, bus: &mut B, ea: Ea) -> Result<u32> {
        let loc = self.locate(bus, ea, Size::Long)?;
        if matches!(ea, Ea::Index(_) | Ea::PcIndex) {
            bus.idle(2);
        }
        match loc {
            Loc::Mem { addr, .. } => Ok(addr),
            _ => unreachable!("not a control operand"),
        }
    }

    /// Target of JMP and JSR. Only the first word of a long address is
    /// followed by a prefetch, since the rest of the queue is discarded.
    fn jump_target<B: Bus>(&mut self, bus: &mut B, ea: Ea) -> Result<u32> {
        let ext = self.prefetch[1];
        let disp = ext as i16 as u32;
        let base = self.pc.wrapping_sub(2);
        Ok(match ea {
            Ea::Ind(r) => self.a[r as usize],
            Ea::Disp(r) => {
                bus.idle(2);
                self.a[r as usize].wrapping_add(disp)
            }
            Ea::PcDisp => {
                bus.idle(2);
                base.wrapping_add(disp)
            }
            Ea::AbsW => {
                bus.idle(2);
                disp
            }
            Ea::AbsL => {
                let high = self.extension(bus)? as u32;
                high << 16 | self.prefetch[1] as u32
            }
            Ea::Index(r) => {
                bus.idle(6);
                self.indexed(self.a[r as usize], ext)
            }
            Ea::PcIndex => {
                bus.idle(6);
                self.indexed(base, ext)
            }
            _ => unreachable!("not a control operand"),
        })
    }

    /// Pops a status word and a program counter.
    fn pop_frame<B: Bus>(&mut self, bus: &mut B) -> Result<(u16, u32)> {
        let sp = self.a[7];
        let sr = self.read_word(bus, sp, false)?;
        let pc = self.read(bus, sp.wrapping_add(2), Size::Long, false)?;
        self.a[7] = sp.wrapping_add(6);
        Ok((sr, pc))
    }

    fn op_dbcc<B: Bus>(&mut self, bus: &mut B, cc: u8, dn: u8) -> Result {
        if self.flags.test(cc) {
            bus.idle(4);
            self.fetch(bus)?;
            return self.next(bus);
        }
        bus.idle(2);
        let target = self.pc.wrapping_sub(2).wrapping_add(self.prefetch[1] as i16 as u32);
        self.fault_pc = self.pc;
        let counter = (self.d[dn as usize] as u16).wrapping_sub(1);
        if counter != 0xffff {
            self.jump(bus, target)?;
            self.write_dn(dn, counter as u32, Size::Word);
            return Ok(());
        }
        // The branch target is fetched before the counter is known to be done.
        self.read_word(bus, target, true)?;
        self.write_dn(dn, counter as u32, Size::Word);
        self.fetch(bus)?;
        self.next(bus)
    }

    fn op_extended_mem<B: Bus>(&mut self, bus: &mut B, sub: bool, size: Size, rx: u8, ry: u8) -> Result {
        bus.idle(2);
        self.fault_pc = self.pc;
        if size != Size::Long {
            let src_addr = self.pre_decrement(ry, size);
            let src = self.read(bus, src_addr, size, false)?;
            let dst_addr = self.pre_decrement(rx, size);
            let dst = self.read(bus, dst_addr, size, false)?;
            let result = self.flags.extended(sub, dst, src, size);
            self.next(bus)?;
            return self.write(bus, dst_addr, result, size);
        }
        let src = self.read_long_descending(bus, ry)?;
        let dst = self.read_long_descending(bus, rx)?;
        let result = self.flags.extended(sub, dst, src, size);
        let addr = self.a[rx as usize];
        self.write_word(bus, addr.wrapping_add(2), result as u16)?;
        self.next(bus)?;
        self.write_word(bus, addr, (result >> 16) as u16)
    }

    /// Reads a long through -(An), low word first.
    fn read_long_descending<B: Bus>(&mut self, bus: &mut B, an: u8) -> Result<u32> {
        let addr = self.a[an as usize].wrapping_sub(4);
        let low = self.read_word(bus, addr.wrapping_add(2), false)? as u32;
        let high = self.read_word(bus, addr, false)? as u32;
        self.a[an as usize] = addr;
        Ok(high << 16 | low)
    }

    fn op_bit<B: Bus>(&mut self, bus: &mut B, op: BitOp, bit: Option<u8>, ea: Ea) -> Result {
        let number = match bit {
            Some(r) => self.d[r as usize],
            None => self.extension(bus)? as u32,
        };
        let apply = |value: u32, mask: u32| match op {
            BitOp::Test => value,
            BitOp::Change => value ^ mask,
            BitOp::Clear => value & !mask,
            BitOp::Set => value | mask,
        };
        if let Ea::Dn(r) = ea {
            let number = number & 31;
            let value = self.d[r as usize];
            self.flags.z = value >> number & 1 == 0;
            self.d[r as usize] = apply(value, 1 << number);
            let high = 2 * (number > 15) as u32;
            return self.next_then_idle(
                bus,
                match op {
                    BitOp::Test => 2,
                    BitOp::Clear => 4 + high,
                    _ => 2 + high,
                },
            );
        }
        let number = number & 7;
        let (loc, value) = self.operand_at(bus, ea, Size::Byte)?;
        self.flags.z = value >> number & 1 == 0;
        self.next_then_idle(bus, if ea == Ea::Imm { 2 } else { 0 })?;
        if op != BitOp::Test {
            self.store_result(bus, loc, apply(value, 1 << number), Size::Byte, 0)?;
        }
        Ok(())
    }

    fn op_div<B: Bus>(&mut self, bus: &mut B, signed: bool, dn: u8, ea: Ea) -> Result {
        let divisor = self.operand(bus, ea, Size::Word)? as u16;
        let dividend = self.d[dn as usize];
        if divisor == 0 {
            self.flags = Flags {
                x: self.flags.x,
                ..Flags::default()
            };
            bus.idle(8);
            return self.exception(bus, exception::DIVIDE_BY_ZERO, self.pc.wrapping_sub(2));
        }
        let (cycles, quotient) = if signed {
            let (a, b) = (dividend as i32, divisor as i16);
            let quotient = a as i64 / b as i64;
            let remainder = a as i64 % b as i64;
            let fits = i16::try_from(quotient).is_ok();
            (divs_cycles(a, b), fits.then_some((quotient as u32, remainder as u32)))
        } else {
            let (quotient, remainder) = (dividend / divisor as u32, dividend % divisor as u32);
            if quotient > 0xffff {
                (10, None)
            } else {
                (divu_cycles(dividend, divisor), Some((quotient, remainder)))
            }
        };
        match quotient {
            Some((quotient, remainder)) => {
                self.d[dn as usize] = remainder << 16 | quotient & 0xffff;
                self.flags.set_logic(quotient, Size::Word);
            }
            None => {
                self.flags.v = true;
                self.flags.c = false;
                self.flags.n = true;
                self.flags.z = false;
            }
        }
        bus.idle(cycles - 4);
        self.next(bus)
    }

    fn op_chk<B: Bus>(&mut self, bus: &mut B, dn: u8, ea: Ea) -> Result {
        let bound = self.operand(bus, ea, Size::Word)? as i16;
        let value = self.d[dn as usize] as i16;
        self.flags.set_logic(value as u32, Size::Word);
        if value <= bound && value >= 0 {
            bus.idle(6);
            return self.next(bus);
        }
        // The upper bound is checked first, by a subtraction that may overflow.
        let caught_early = value > bound || bound.checked_sub(value).is_none();
        bus.idle(if caught_early { 8 } else { 10 });
        self.exception(bus, exception::CHK, self.pc.wrapping_sub(2))
    }
}

fn combine(op: Alu, a: u16, b: u16) -> u16 {
    match op {
        Alu::Or => a | b,
        Alu::And => a & b,
        _ => a ^ b,
    }
}
