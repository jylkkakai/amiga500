//! Disassembler and trace lines, for debugging.

use super::decode::{decode, Alu, BitOp, Count, Ea, Instr, Shift, Size, Unary};
use super::Cpu;

const CONDITIONS: [&str; 16] = [
    "t", "f", "hi", "ls", "cc", "cs", "ne", "eq", "vc", "vs", "pl", "mi", "ge", "lt", "gt", "le",
];

struct Words<F> {
    addr: u32,
    read: F,
}

impl<F: FnMut(u32) -> u16> Words<F> {
    fn word(&mut self) -> u16 {
        let word = (self.read)(self.addr & 0xff_ffff);
        self.addr = self.addr.wrapping_add(2);
        word
    }

    fn long(&mut self) -> u32 {
        (self.word() as u32) << 16 | self.word() as u32
    }

    fn immediate(&mut self, size: Size) -> String {
        match size {
            Size::Byte => format!("#${:x}", self.word() & 0xff),
            Size::Word => format!("#${:x}", self.word()),
            Size::Long => format!("#${:x}", self.long()),
        }
    }

    fn ea(&mut self, ea: Ea, size: Size) -> String {
        match ea {
            Ea::Dn(r) => format!("d{r}"),
            Ea::An(r) => format!("a{r}"),
            Ea::Ind(r) => format!("(a{r})"),
            Ea::PostInc(r) => format!("(a{r})+"),
            Ea::PreDec(r) => format!("-(a{r})"),
            Ea::Disp(r) => format!("{}(a{r})", signed(self.word() as i16 as i32)),
            Ea::Index(r) => {
                let ext = self.word();
                format!("{}(a{r},{})", signed(ext as i8 as i32), index(ext))
            }
            Ea::AbsW => format!("${:x}.w", self.word()),
            Ea::AbsL => format!("${:x}", self.long()),
            Ea::PcDisp => {
                let base = self.addr;
                format!("${:x}(pc)", base.wrapping_add(self.word() as i16 as u32))
            }
            Ea::PcIndex => {
                let base = self.addr;
                let ext = self.word();
                format!("${:x}(pc,{})", base.wrapping_add(ext as i8 as u32), index(ext))
            }
            Ea::Imm => self.immediate(size),
        }
    }

    /// Target of a branch with an 8-bit displacement, or 16-bit if that is zero.
    fn target(&mut self, disp: i8) -> u32 {
        let base = self.addr;
        base.wrapping_add(if disp == 0 {
            self.word() as i16 as u32
        } else {
            disp as u32
        })
    }
}

fn signed(value: i32) -> String {
    let sign = if value < 0 { "-" } else { "" };
    format!("{sign}${:x}", value.unsigned_abs())
}

fn index(ext: u16) -> String {
    let kind = if ext & 0x8000 != 0 { 'a' } else { 'd' };
    let size = if ext & 0x800 != 0 { 'l' } else { 'w' };
    format!("{kind}{}.{size}", ext >> 12 & 7)
}

fn suffix(size: Size) -> char {
    match size {
        Size::Byte => 'b',
        Size::Word => 'w',
        Size::Long => 'l',
    }
}

fn alu_name(op: Alu) -> &'static str {
    match op {
        Alu::Or => "or",
        Alu::And => "and",
        Alu::Sub => "sub",
        Alu::Add => "add",
        Alu::Eor => "eor",
        Alu::Cmp => "cmp",
    }
}

fn shift_name(kind: Shift, left: bool) -> String {
    let stem = match kind {
        Shift::Arithmetic => "as",
        Shift::Logical => "ls",
        Shift::RotateX => "rox",
        Shift::Rotate => "ro",
    };
    format!("{stem}{}", if left { 'l' } else { 'r' })
}

/// Formats a MOVEM list whose bit 0 is D0, for example `d0-d3/a2`.
fn register_list(list: u16) -> String {
    let mut parts = Vec::new();
    for (kind, bits) in [('d', list & 0xff), ('a', list >> 8)] {
        let mut n = 0;
        while n < 8 {
            if bits >> n & 1 == 0 {
                n += 1;
                continue;
            }
            let first = n;
            while n < 7 && bits >> (n + 1) & 1 == 1 {
                n += 1;
            }
            parts.push(if first == n {
                format!("{kind}{n}")
            } else {
                format!("{kind}{first}-{kind}{n}")
            });
            n += 1;
        }
    }
    parts.join("/")
}

/// Disassembles one instruction. Returns the text and the length in bytes.
/// `read` gets even 24-bit addresses.
pub fn disassemble(addr: u32, read: impl FnMut(u32) -> u16) -> (String, u32) {
    let mut words = Words { addr, read };
    let op = words.word();
    let text = format_instr(&mut words, op);
    (text, words.addr.wrapping_sub(addr))
}

fn format_instr<F: FnMut(u32) -> u16>(w: &mut Words<F>, op: u16) -> String {
    let memory_pair = |rx: u8, ry: u8, mem: bool| {
        if mem {
            format!("-(a{ry}),-(a{rx})")
        } else {
            format!("d{ry},d{rx}")
        }
    };
    match decode(op) {
        Instr::Illegal if op == 0x4afc => "illegal".into(),
        Instr::Illegal | Instr::LineA | Instr::LineF => format!("dc.w ${op:04x}"),
        Instr::Bit { op, bit, ea } => {
            let name = match op {
                BitOp::Test => "btst",
                BitOp::Change => "bchg",
                BitOp::Clear => "bclr",
                BitOp::Set => "bset",
            };
            let bit = match bit {
                Some(r) => format!("d{r}"),
                None => format!("#{}", w.word() & 0xff),
            };
            format!("{name} {bit},{}", w.ea(ea, Size::Byte))
        }
        Instr::Movep { dn, an, size, to_mem } => {
            let mem = w.ea(Ea::Disp(an), size);
            let s = suffix(size);
            if to_mem {
                format!("movep.{s} d{dn},{mem}")
            } else {
                format!("movep.{s} {mem},d{dn}")
            }
        }
        Instr::AluImm { op, size, ea } => {
            let imm = w.immediate(size);
            format!("{}i.{} {imm},{}", alu_name(op), suffix(size), w.ea(ea, size))
        }
        Instr::ImmToCcr(op) => format!("{}i {},ccr", alu_name(op), w.immediate(Size::Byte)),
        Instr::ImmToSr(op) => format!("{}i {},sr", alu_name(op), w.immediate(Size::Word)),
        Instr::Move { size, src, dst } => {
            let src = w.ea(src, size);
            format!("move.{} {src},{}", suffix(size), w.ea(dst, size))
        }
        Instr::Movea { size, src, an } => format!("movea.{} {},a{an}", suffix(size), w.ea(src, size)),
        Instr::Unary { op, size, ea } => {
            let name = match op {
                Unary::Negx => "negx",
                Unary::Clr => "clr",
                Unary::Neg => "neg",
                Unary::Not => "not",
            };
            format!("{name}.{} {}", suffix(size), w.ea(ea, size))
        }
        Instr::Tst { size, ea } => format!("tst.{} {}", suffix(size), w.ea(ea, size)),
        Instr::MoveFromSr(ea) => format!("move sr,{}", w.ea(ea, Size::Word)),
        Instr::MoveToCcr(ea) => format!("move {},ccr", w.ea(ea, Size::Word)),
        Instr::MoveToSr(ea) => format!("move {},sr", w.ea(ea, Size::Word)),
        Instr::Nbcd(ea) => format!("nbcd {}", w.ea(ea, Size::Byte)),
        Instr::Tas(ea) => format!("tas {}", w.ea(ea, Size::Byte)),
        Instr::Swap(dn) => format!("swap d{dn}"),
        Instr::Ext { size, dn } => format!("ext.{} d{dn}", suffix(size)),
        Instr::Pea(ea) => format!("pea {}", w.ea(ea, Size::Long)),
        Instr::Lea { an, ea } => format!("lea {},a{an}", w.ea(ea, Size::Long)),
        Instr::Chk { dn, ea } => format!("chk {},d{dn}", w.ea(ea, Size::Word)),
        Instr::MovemStore { size, ea } => {
            let list = w.word();
            let list = if matches!(ea, Ea::PreDec(_)) {
                list.reverse_bits()
            } else {
                list
            };
            format!("movem.{} {},{}", suffix(size), register_list(list), w.ea(ea, size))
        }
        Instr::MovemLoad { size, ea } => {
            let list = register_list(w.word());
            format!("movem.{} {},{list}", suffix(size), w.ea(ea, size))
        }
        Instr::Trap(n) => format!("trap #{n}"),
        Instr::Link(an) => format!("link a{an},#{}", signed(w.word() as i16 as i32)),
        Instr::Unlk(an) => format!("unlk a{an}"),
        Instr::MoveToUsp(an) => format!("move a{an},usp"),
        Instr::MoveFromUsp(an) => format!("move usp,a{an}"),
        Instr::Reset => "reset".into(),
        Instr::Nop => "nop".into(),
        Instr::Stop => format!("stop {}", w.immediate(Size::Word)),
        Instr::Rte => "rte".into(),
        Instr::Rts => "rts".into(),
        Instr::Trapv => "trapv".into(),
        Instr::Rtr => "rtr".into(),
        Instr::Jsr(ea) => format!("jsr {}", w.ea(ea, Size::Long)),
        Instr::Jmp(ea) => format!("jmp {}", w.ea(ea, Size::Long)),
        Instr::Quick { sub, data, size, ea } => {
            let name = if sub { "subq" } else { "addq" };
            format!("{name}.{} #{data},{}", suffix(size), w.ea(ea, size))
        }
        Instr::Scc { cc, ea } => format!("s{} {}", CONDITIONS[cc as usize], w.ea(ea, Size::Byte)),
        Instr::Dbcc { cc, dn } => format!("db{} d{dn},${:x}", CONDITIONS[cc as usize], w.target(0)),
        Instr::Bcc { cc, disp } => {
            let name = if cc == 0 { "ra" } else { CONDITIONS[cc as usize] };
            format!("b{name} ${:x}", w.target(disp))
        }
        Instr::Bsr { disp } => format!("bsr ${:x}", w.target(disp)),
        Instr::Moveq { dn, data } => format!("moveq #{},d{dn}", signed(data as i32)),
        Instr::AluToReg { op, size, dn, ea } => {
            format!("{}.{} {},d{dn}", alu_name(op), suffix(size), w.ea(ea, size))
        }
        Instr::AluToEa { op, size, dn, ea } => {
            format!("{}.{} d{dn},{}", alu_name(op), suffix(size), w.ea(ea, size))
        }
        Instr::AluA { op, size, an, ea } => {
            format!("{}a.{} {},a{an}", alu_name(op), suffix(size), w.ea(ea, size))
        }
        Instr::Mul { signed, dn, ea } => {
            format!("mul{} {},d{dn}", if signed { 's' } else { 'u' }, w.ea(ea, Size::Word))
        }
        Instr::Div { signed, dn, ea } => {
            format!("div{} {},d{dn}", if signed { 's' } else { 'u' }, w.ea(ea, Size::Word))
        }
        Instr::Bcd { sub, rx, ry, mem } => {
            format!("{} {}", if sub { "sbcd" } else { "abcd" }, memory_pair(rx, ry, mem))
        }
        Instr::Extended { sub, size, rx, ry, mem } => {
            let name = if sub { "subx" } else { "addx" };
            format!("{name}.{} {}", suffix(size), memory_pair(rx, ry, mem))
        }
        Instr::Cmpm { size, ax, ay } => format!("cmpm.{} (a{ay})+,(a{ax})+", suffix(size)),
        Instr::ExgDD(x, y) => format!("exg d{x},d{y}"),
        Instr::ExgAA(x, y) => format!("exg a{x},a{y}"),
        Instr::ExgDA(x, y) => format!("exg d{x},a{y}"),
        Instr::ShiftReg {
            kind,
            left,
            size,
            count,
            dn,
        } => {
            let count = match count {
                Count::Imm(n) => format!("#{n}"),
                Count::Reg(r) => format!("d{r}"),
            };
            format!("{}.{} {count},d{dn}", shift_name(kind, left), suffix(size))
        }
        Instr::ShiftMem { kind, left, ea } => {
            format!("{}.w {}", shift_name(kind, left), w.ea(ea, Size::Word))
        }
    }
}

impl Cpu {
    /// One line with the registers and the instruction that runs next. `read`
    /// must have no side effects on the machine.
    pub fn trace_line(&self, read: impl FnMut(u32) -> u16) -> String {
        let hex = |regs: &[u32]| regs.iter().map(|r| format!("{r:08x}")).collect::<Vec<_>>().join(" ");
        let addr = self.instruction_address();
        let (text, _) = disassemble(addr, read);
        format!(
            "{:06x} sr={:04x} d={} a={} {text}",
            addr & 0xff_ffff,
            self.sr(),
            hex(&self.d),
            hex(&self.a)
        )
    }
}
