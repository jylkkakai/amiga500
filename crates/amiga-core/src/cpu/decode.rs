//! Turns an opcode word into an [`Instr`]. Shared by execution and disassembly.

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Size {
    Byte,
    Word,
    Long,
}

impl Size {
    pub fn mask(self) -> u32 {
        match self {
            Size::Byte => 0xff,
            Size::Word => 0xffff,
            Size::Long => 0xffff_ffff,
        }
    }

    pub fn sign_bit(self) -> u32 {
        match self {
            Size::Byte => 0x80,
            Size::Word => 0x8000,
            Size::Long => 0x8000_0000,
        }
    }

    pub fn bits(self) -> u32 {
        match self {
            Size::Byte => 8,
            Size::Word => 16,
            Size::Long => 32,
        }
    }

    pub fn bytes(self) -> u32 {
        self.bits() / 8
    }

    /// The usual two-bit size field. The value 3 selects other instructions.
    fn from_bits(bits: u16) -> Option<Size> {
        match bits & 3 {
            0 => Some(Size::Byte),
            1 => Some(Size::Word),
            2 => Some(Size::Long),
            _ => None,
        }
    }
}

/// An effective address, before any extension words have been read.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Ea {
    Dn(u8),
    An(u8),
    Ind(u8),
    PostInc(u8),
    PreDec(u8),
    Disp(u8),
    Index(u8),
    AbsW,
    AbsL,
    PcDisp,
    PcIndex,
    Imm,
}

// Sets of addressing modes, one bit per variant of `Ea` in order.
const ALL: u16 = 0xfff;
const DATA: u16 = 0xffd;
const DATA_NO_IMM: u16 = 0x7fd;
const ALTERABLE: u16 = 0x1ff;
const DATA_ALTERABLE: u16 = 0x1fd;
const MEM_ALTERABLE: u16 = 0x1fc;
const CONTROL: u16 = 0x7e4;
const MOVEM_STORE: u16 = 0x1f4;
const MOVEM_LOAD: u16 = 0x7ec;

impl Ea {
    fn new(mode: u16, reg: u16, allowed: u16) -> Option<Ea> {
        let r = (reg & 7) as u8;
        let (index, ea) = match (mode & 7, r) {
            (0, _) => (0, Ea::Dn(r)),
            (1, _) => (1, Ea::An(r)),
            (2, _) => (2, Ea::Ind(r)),
            (3, _) => (3, Ea::PostInc(r)),
            (4, _) => (4, Ea::PreDec(r)),
            (5, _) => (5, Ea::Disp(r)),
            (6, _) => (6, Ea::Index(r)),
            (_, 0) => (7, Ea::AbsW),
            (_, 1) => (8, Ea::AbsL),
            (_, 2) => (9, Ea::PcDisp),
            (_, 3) => (10, Ea::PcIndex),
            (_, 4) => (11, Ea::Imm),
            _ => return None,
        };
        (allowed >> index & 1 == 1).then_some(ea)
    }

    /// The effective address in the low six bits of an opcode.
    fn low(op: u16, allowed: u16) -> Option<Ea> {
        Ea::new(op >> 3, op, allowed)
    }

    pub fn is_reg(self) -> bool {
        matches!(self, Ea::Dn(_) | Ea::An(_))
    }

    pub fn is_reg_or_imm(self) -> bool {
        self.is_reg() || self == Ea::Imm
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Alu {
    Or,
    And,
    Sub,
    Add,
    Eor,
    Cmp,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BitOp {
    Test,
    Change,
    Clear,
    Set,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Unary {
    Negx,
    Clr,
    Neg,
    Not,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Shift {
    Arithmetic,
    Logical,
    RotateX,
    Rotate,
}

/// A small constant or a data register, as used by shifts and bit operations.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Count {
    Imm(u8),
    Reg(u8),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Instr {
    Illegal,
    LineA,
    LineF,
    /// `bit` is `None` when the bit number is in an extension word.
    Bit {
        op: BitOp,
        bit: Option<u8>,
        ea: Ea,
    },
    Movep {
        dn: u8,
        an: u8,
        size: Size,
        to_mem: bool,
    },
    AluImm {
        op: Alu,
        size: Size,
        ea: Ea,
    },
    ImmToCcr(Alu),
    ImmToSr(Alu),
    Move {
        size: Size,
        src: Ea,
        dst: Ea,
    },
    Movea {
        size: Size,
        src: Ea,
        an: u8,
    },
    Unary {
        op: Unary,
        size: Size,
        ea: Ea,
    },
    Tst {
        size: Size,
        ea: Ea,
    },
    MoveFromSr(Ea),
    MoveToCcr(Ea),
    MoveToSr(Ea),
    Nbcd(Ea),
    Tas(Ea),
    Swap(u8),
    Ext {
        size: Size,
        dn: u8,
    },
    Pea(Ea),
    Lea {
        an: u8,
        ea: Ea,
    },
    Chk {
        dn: u8,
        ea: Ea,
    },
    MovemStore {
        size: Size,
        ea: Ea,
    },
    MovemLoad {
        size: Size,
        ea: Ea,
    },
    Trap(u8),
    Link(u8),
    Unlk(u8),
    MoveToUsp(u8),
    MoveFromUsp(u8),
    Reset,
    Nop,
    Stop,
    Rte,
    Rts,
    Trapv,
    Rtr,
    Jsr(Ea),
    Jmp(Ea),
    Quick {
        sub: bool,
        data: u8,
        size: Size,
        ea: Ea,
    },
    Scc {
        cc: u8,
        ea: Ea,
    },
    Dbcc {
        cc: u8,
        dn: u8,
    },
    /// `disp` is zero when the displacement is in an extension word.
    Bcc {
        cc: u8,
        disp: i8,
    },
    Bsr {
        disp: i8,
    },
    Moveq {
        dn: u8,
        data: i8,
    },
    AluToReg {
        op: Alu,
        size: Size,
        dn: u8,
        ea: Ea,
    },
    AluToEa {
        op: Alu,
        size: Size,
        dn: u8,
        ea: Ea,
    },
    AluA {
        op: Alu,
        size: Size,
        an: u8,
        ea: Ea,
    },
    Mul {
        signed: bool,
        dn: u8,
        ea: Ea,
    },
    Div {
        signed: bool,
        dn: u8,
        ea: Ea,
    },
    Bcd {
        sub: bool,
        rx: u8,
        ry: u8,
        mem: bool,
    },
    Extended {
        sub: bool,
        size: Size,
        rx: u8,
        ry: u8,
        mem: bool,
    },
    Cmpm {
        size: Size,
        ax: u8,
        ay: u8,
    },
    ExgDD(u8, u8),
    ExgAA(u8, u8),
    ExgDA(u8, u8),
    ShiftReg {
        kind: Shift,
        left: bool,
        size: Size,
        count: Count,
        dn: u8,
    },
    ShiftMem {
        kind: Shift,
        left: bool,
        ea: Ea,
    },
}

pub fn decode(op: u16) -> Instr {
    let instr = match op >> 12 {
        0x0 => group_0(op),
        0x1..=0x3 => move_group(op),
        0x4 => group_4(op),
        0x5 => group_5(op),
        0x6 => Some(group_6(op)),
        0x7 => (op & 0x100 == 0).then_some(Instr::Moveq {
            dn: rx(op),
            data: op as i8,
        }),
        0x8 => group_8(op),
        0x9 => add_sub(op, Alu::Sub),
        0xa => Some(Instr::LineA),
        0xb => group_b(op),
        0xc => group_c(op),
        0xd => add_sub(op, Alu::Add),
        0xe => group_e(op),
        _ => Some(Instr::LineF),
    };
    instr.unwrap_or(Instr::Illegal)
}

/// Register field in bits 9-11.
fn rx(op: u16) -> u8 {
    (op >> 9 & 7) as u8
}

/// Register field in bits 0-2.
fn ry(op: u16) -> u8 {
    (op & 7) as u8
}

fn group_0(op: u16) -> Option<Instr> {
    let bit_op = [BitOp::Test, BitOp::Change, BitOp::Clear, BitOp::Set][(op >> 6 & 3) as usize];
    if op & 0x100 != 0 {
        if op >> 3 & 7 == 1 {
            return Some(Instr::Movep {
                dn: rx(op),
                an: ry(op),
                size: if op & 0x40 != 0 { Size::Long } else { Size::Word },
                to_mem: op & 0x80 != 0,
            });
        }
        let allowed = if bit_op == BitOp::Test { DATA } else { DATA_ALTERABLE };
        return Some(Instr::Bit {
            op: bit_op,
            bit: Some(rx(op)),
            ea: Ea::low(op, allowed)?,
        });
    }
    let alu = match rx(op) {
        0 => Alu::Or,
        1 => Alu::And,
        2 => Alu::Sub,
        3 => Alu::Add,
        4 => {
            let allowed = if bit_op == BitOp::Test {
                DATA_NO_IMM
            } else {
                DATA_ALTERABLE
            };
            return Some(Instr::Bit {
                op: bit_op,
                bit: None,
                ea: Ea::low(op, allowed)?,
            });
        }
        5 => Alu::Eor,
        6 => Alu::Cmp,
        _ => return None,
    };
    let size = Size::from_bits(op >> 6)?;
    if op & 0x3f == 0x3c && matches!(alu, Alu::Or | Alu::And | Alu::Eor) {
        return match size {
            Size::Byte => Some(Instr::ImmToCcr(alu)),
            Size::Word => Some(Instr::ImmToSr(alu)),
            Size::Long => None,
        };
    }
    Some(Instr::AluImm {
        op: alu,
        size,
        ea: Ea::low(op, DATA_ALTERABLE)?,
    })
}

fn move_group(op: u16) -> Option<Instr> {
    let size = match op >> 12 {
        1 => Size::Byte,
        2 => Size::Long,
        _ => Size::Word,
    };
    let src = Ea::low(op, if size == Size::Byte { DATA } else { ALL })?;
    if op >> 6 & 7 == 1 {
        return (size != Size::Byte).then_some(Instr::Movea { size, src, an: rx(op) });
    }
    Some(Instr::Move {
        size,
        src,
        dst: Ea::new(op >> 6, op >> 9, DATA_ALTERABLE)?,
    })
}

fn group_4(op: u16) -> Option<Instr> {
    let sized = Size::from_bits(op >> 6);
    if op & 0x1c0 == 0x1c0 {
        return Some(Instr::Lea {
            an: rx(op),
            ea: Ea::low(op, CONTROL)?,
        });
    }
    if op & 0x1c0 == 0x180 {
        return Some(Instr::Chk {
            dn: rx(op),
            ea: Ea::low(op, DATA)?,
        });
    }
    if op & 0x100 != 0 {
        return None;
    }
    let unary = |op_kind, size| {
        Some(Instr::Unary {
            op: op_kind,
            size,
            ea: Ea::low(op, DATA_ALTERABLE)?,
        })
    };
    let reg_direct = op >> 3 & 7 == 0;
    match (op >> 8 & 0xf, sized) {
        (0x0, Some(size)) => unary(Unary::Negx, size),
        (0x0, None) => Some(Instr::MoveFromSr(Ea::low(op, DATA_ALTERABLE)?)),
        (0x2, Some(size)) => unary(Unary::Clr, size),
        (0x4, Some(size)) => unary(Unary::Neg, size),
        (0x4, None) => Some(Instr::MoveToCcr(Ea::low(op, DATA)?)),
        (0x6, Some(size)) => unary(Unary::Not, size),
        (0x6, None) => Some(Instr::MoveToSr(Ea::low(op, DATA)?)),
        (0x8, Some(Size::Byte)) => Some(Instr::Nbcd(Ea::low(op, DATA_ALTERABLE)?)),
        (0x8, Some(Size::Word)) if reg_direct => Some(Instr::Swap(ry(op))),
        (0x8, Some(Size::Word)) => Some(Instr::Pea(Ea::low(op, CONTROL)?)),
        (0x8, other) => {
            let size = if other.is_some() { Size::Word } else { Size::Long };
            if reg_direct {
                Some(Instr::Ext { size, dn: ry(op) })
            } else {
                Some(Instr::MovemStore {
                    size,
                    ea: Ea::low(op, MOVEM_STORE)?,
                })
            }
        }
        (0xa, Some(size)) => Some(Instr::Tst {
            size,
            ea: Ea::low(op, DATA_ALTERABLE)?,
        }),
        (0xa, None) => Some(Instr::Tas(Ea::low(op, DATA_ALTERABLE)?)),
        (0xc, Some(Size::Long)) => Some(Instr::MovemLoad {
            size: Size::Word,
            ea: Ea::low(op, MOVEM_LOAD)?,
        }),
        (0xc, None) => Some(Instr::MovemLoad {
            size: Size::Long,
            ea: Ea::low(op, MOVEM_LOAD)?,
        }),
        (0xe, Some(Size::Word)) => group_4e4(op),
        (0xe, Some(Size::Long)) => Some(Instr::Jsr(Ea::low(op, CONTROL)?)),
        (0xe, None) => Some(Instr::Jmp(Ea::low(op, CONTROL)?)),
        _ => None,
    }
}

fn group_4e4(op: u16) -> Option<Instr> {
    Some(match op >> 3 & 7 {
        0 | 1 => Instr::Trap((op & 0xf) as u8),
        2 => Instr::Link(ry(op)),
        3 => Instr::Unlk(ry(op)),
        4 => Instr::MoveToUsp(ry(op)),
        5 => Instr::MoveFromUsp(ry(op)),
        6 => match op & 7 {
            0 => Instr::Reset,
            1 => Instr::Nop,
            2 => Instr::Stop,
            3 => Instr::Rte,
            5 => Instr::Rts,
            6 => Instr::Trapv,
            7 => Instr::Rtr,
            _ => return None,
        },
        _ => return None,
    })
}

fn group_5(op: u16) -> Option<Instr> {
    let cc = (op >> 8 & 0xf) as u8;
    let Some(size) = Size::from_bits(op >> 6) else {
        if op >> 3 & 7 == 1 {
            return Some(Instr::Dbcc { cc, dn: ry(op) });
        }
        return Some(Instr::Scc {
            cc,
            ea: Ea::low(op, DATA_ALTERABLE)?,
        });
    };
    let ea = Ea::low(op, if size == Size::Byte { DATA_ALTERABLE } else { ALTERABLE })?;
    let data = if rx(op) == 0 { 8 } else { rx(op) };
    Some(Instr::Quick {
        sub: op & 0x100 != 0,
        data,
        size,
        ea,
    })
}

fn group_6(op: u16) -> Instr {
    let disp = op as i8;
    match (op >> 8 & 0xf) as u8 {
        1 => Instr::Bsr { disp },
        cc => Instr::Bcc { cc, disp },
    }
}

/// Patterns shared by OR, AND, ADD and SUB. `mem` marks the register and
/// predecrement forms that other instructions take over.
fn alu_to_ea(op: u16, alu: Alu, size: Size) -> Option<Instr> {
    Some(Instr::AluToEa {
        op: alu,
        size,
        dn: rx(op),
        ea: Ea::low(op, MEM_ALTERABLE)?,
    })
}

fn group_8(op: u16) -> Option<Instr> {
    let Some(size) = Size::from_bits(op >> 6) else {
        return Some(Instr::Div {
            signed: op & 0x100 != 0,
            dn: rx(op),
            ea: Ea::low(op, DATA)?,
        });
    };
    if op & 0x100 == 0 {
        return Some(Instr::AluToReg {
            op: Alu::Or,
            size,
            dn: rx(op),
            ea: Ea::low(op, DATA)?,
        });
    }
    if op & 0x1f0 == 0x100 {
        return Some(Instr::Bcd {
            sub: true,
            rx: rx(op),
            ry: ry(op),
            mem: op & 8 != 0,
        });
    }
    alu_to_ea(op, Alu::Or, size)
}

fn group_c(op: u16) -> Option<Instr> {
    let Some(size) = Size::from_bits(op >> 6) else {
        return Some(Instr::Mul {
            signed: op & 0x100 != 0,
            dn: rx(op),
            ea: Ea::low(op, DATA)?,
        });
    };
    if op & 0x100 == 0 {
        return Some(Instr::AluToReg {
            op: Alu::And,
            size,
            dn: rx(op),
            ea: Ea::low(op, DATA)?,
        });
    }
    match op & 0x1f8 {
        0x100 | 0x108 => Some(Instr::Bcd {
            sub: false,
            rx: rx(op),
            ry: ry(op),
            mem: op & 8 != 0,
        }),
        0x140 => Some(Instr::ExgDD(rx(op), ry(op))),
        0x148 => Some(Instr::ExgAA(rx(op), ry(op))),
        0x188 => Some(Instr::ExgDA(rx(op), ry(op))),
        _ => alu_to_ea(op, Alu::And, size),
    }
}

fn add_sub(op: u16, alu: Alu) -> Option<Instr> {
    let Some(size) = Size::from_bits(op >> 6) else {
        let size = if op & 0x100 != 0 { Size::Long } else { Size::Word };
        return Some(Instr::AluA {
            op: alu,
            size,
            an: rx(op),
            ea: Ea::low(op, ALL)?,
        });
    };
    if op & 0x100 == 0 {
        let allowed = if size == Size::Byte { DATA } else { ALL };
        return Some(Instr::AluToReg {
            op: alu,
            size,
            dn: rx(op),
            ea: Ea::low(op, allowed)?,
        });
    }
    if op & 0x30 == 0 {
        return Some(Instr::Extended {
            sub: alu == Alu::Sub,
            size,
            rx: rx(op),
            ry: ry(op),
            mem: op & 8 != 0,
        });
    }
    alu_to_ea(op, alu, size)
}

fn group_b(op: u16) -> Option<Instr> {
    let Some(size) = Size::from_bits(op >> 6) else {
        let size = if op & 0x100 != 0 { Size::Long } else { Size::Word };
        return Some(Instr::AluA {
            op: Alu::Cmp,
            size,
            an: rx(op),
            ea: Ea::low(op, ALL)?,
        });
    };
    if op & 0x100 == 0 {
        let allowed = if size == Size::Byte { DATA } else { ALL };
        return Some(Instr::AluToReg {
            op: Alu::Cmp,
            size,
            dn: rx(op),
            ea: Ea::low(op, allowed)?,
        });
    }
    if op >> 3 & 7 == 1 {
        return Some(Instr::Cmpm {
            size,
            ax: rx(op),
            ay: ry(op),
        });
    }
    Some(Instr::AluToEa {
        op: Alu::Eor,
        size,
        dn: rx(op),
        ea: Ea::low(op, DATA_ALTERABLE)?,
    })
}

fn group_e(op: u16) -> Option<Instr> {
    let kind = |bits: u16| [Shift::Arithmetic, Shift::Logical, Shift::RotateX, Shift::Rotate][(bits & 3) as usize];
    let left = op & 0x100 != 0;
    let Some(size) = Size::from_bits(op >> 6) else {
        if op & 0x800 != 0 {
            return None;
        }
        return Some(Instr::ShiftMem {
            kind: kind(op >> 9),
            left,
            ea: Ea::low(op, MEM_ALTERABLE)?,
        });
    };
    let count = match (op & 0x20 != 0, rx(op)) {
        (true, r) => Count::Reg(r),
        (false, 0) => Count::Imm(8),
        (false, n) => Count::Imm(n),
    };
    Some(Instr::ShiftReg {
        kind: kind(op >> 3),
        left,
        size,
        count,
        dn: ry(op),
    })
}
