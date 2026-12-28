//! Checks the decoder for all 65,536 opcodes against an independent list.
//! Get it with `scripts/fetch-cpu-tests.sh`.

use std::path::Path;

use amiga_core::cpu::decode::{decode, Alu, BitOp, Instr, Shift, Size, Unary};

fn sized(name: &str, size: Size) -> String {
    let suffix = match size {
        Size::Byte => "b",
        Size::Word => "w",
        Size::Long => "l",
    };
    format!("{name}.{suffix}")
}

fn alu(op: Alu) -> &'static str {
    match op {
        Alu::Or => "OR",
        Alu::And => "AND",
        Alu::Sub => "SUB",
        Alu::Add => "ADD",
        Alu::Eor => "EOR",
        Alu::Cmp => "CMP",
    }
}

fn shift(kind: Shift, left: bool, size: Size) -> String {
    let stem = match kind {
        Shift::Arithmetic => "AS",
        Shift::Logical => "LS",
        Shift::RotateX => "ROX",
        Shift::Rotate => "RO",
    };
    sized(&format!("{stem}{}", if left { "L" } else { "R" }), size)
}

/// The name the list uses for an instruction.
fn name(instr: Instr) -> String {
    let fixed = match instr {
        Instr::Illegal | Instr::LineA | Instr::LineF => "None",
        Instr::Bit { op: BitOp::Test, .. } => "BTST",
        Instr::Bit { op: BitOp::Change, .. } => "BCHG",
        Instr::Bit { op: BitOp::Clear, .. } => "BCLR",
        Instr::Bit { op: BitOp::Set, .. } => "BSET",
        Instr::Movep { size, .. } => return sized("MOVEP", size),
        Instr::AluImm { op, size, .. } | Instr::AluToReg { op, size, .. } | Instr::AluToEa { op, size, .. } => {
            return sized(alu(op), size)
        }
        Instr::Quick { sub, size, .. } => return sized(if sub { "SUB" } else { "ADD" }, size),
        Instr::Cmpm { size, .. } => return sized("CMP", size),
        Instr::AluA { op, size, .. } => return sized(&format!("{}A", alu(op)), size),
        Instr::ImmToCcr(op) => return format!("{}ItoCCR", alu(op)),
        Instr::ImmToSr(op) => return format!("{}ItoSR", alu(op)),
        Instr::Move { size, .. } => return sized("MOVE", size),
        Instr::Movea { size, .. } => return sized("MOVEA", size),
        Instr::Moveq { .. } => "MOVE.q",
        Instr::Unary { op, size, .. } => {
            let name = match op {
                Unary::Negx => "NEGX",
                Unary::Clr => "CLR",
                Unary::Neg => "NEG",
                Unary::Not => "NOT",
            };
            return sized(name, size);
        }
        Instr::Tst { size, .. } => return sized("TST", size),
        Instr::Ext { size, .. } => return sized("EXT", size),
        Instr::MovemStore { size, .. } | Instr::MovemLoad { size, .. } => return sized("MOVEM", size),
        Instr::Extended { sub, size, .. } => return sized(if sub { "SUBX" } else { "ADDX" }, size),
        Instr::ShiftReg { kind, left, size, .. } => return shift(kind, left, size),
        Instr::ShiftMem { kind, left, .. } => return shift(kind, left, Size::Word),
        Instr::MoveFromSr(_) => "MOVEfromSR",
        Instr::MoveToCcr(_) => "MOVEtoCCR",
        Instr::MoveToSr(_) => "MOVEtoSR",
        Instr::MoveToUsp(_) => "MOVEtoUSP",
        Instr::MoveFromUsp(_) => "MOVEfromUSP",
        Instr::Nbcd(_) => "NBCD",
        Instr::Tas(_) => "TAS",
        Instr::Swap(_) => "SWAP",
        Instr::Pea(_) => "PEA",
        Instr::Lea { .. } => "LEA",
        Instr::Chk { .. } => "CHK",
        Instr::Trap(_) => "TRAP",
        Instr::Link(_) => "LINK",
        Instr::Unlk(_) => "UNLINK",
        Instr::Reset => "RESET",
        Instr::Nop => "NOP",
        Instr::Stop => "STOP",
        Instr::Rte => "RTE",
        Instr::Rts => "RTS",
        Instr::Trapv => "TRAPV",
        Instr::Rtr => "RTR",
        Instr::Jsr(_) => "JSR",
        Instr::Jmp(_) => "JMP",
        Instr::Scc { .. } => "Scc",
        Instr::Dbcc { .. } => "DBcc",
        Instr::Bcc { .. } => "Bcc",
        Instr::Bsr { .. } => "BSR",
        Instr::Mul { signed, .. } => return format!("MUL{}", if signed { "S" } else { "U" }),
        Instr::Div { signed, .. } => return format!("DIV{}", if signed { "S" } else { "U" }),
        Instr::Bcd { sub, .. } => return if sub { "SBCD" } else { "ABCD" }.into(),
        Instr::ExgDD(..) | Instr::ExgAA(..) | Instr::ExgDA(..) => "EXG",
    };
    fixed.into()
}

#[test]
fn decoder_matches_opcode_map() {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../testdata/opcodes.json");
    let Ok(text) = std::fs::read_to_string(&path) else {
        assert!(
            std::env::var_os("REQUIRE_CPU_TESTS").is_none(),
            "opcode map missing from {}",
            path.display()
        );
        eprintln!("SKIPPED: no opcode map. Run scripts/fetch-cpu-tests.sh to download it.");
        return;
    };
    // One `"4e71": "NOP",` per line.
    let (mut checked, mut wrong) = (0, Vec::new());
    for line in text.lines() {
        let fields: Vec<&str> = line.split('"').collect();
        let &[_, opcode, _, description, _] = fields.as_slice() else {
            continue;
        };
        let opcode = u16::from_str_radix(opcode, 16).unwrap();
        let expected = description.split(' ').next().unwrap();
        let got = name(decode(opcode));
        if got != expected {
            wrong.push(format!("{opcode:04x}: got {got}, want {description}"));
        }
        checked += 1;
    }
    assert_eq!(checked, 0x10000);
    assert!(
        wrong.is_empty(),
        "{} wrong opcodes:\n{}",
        wrong.len(),
        wrong[..wrong.len().min(40)].join("\n")
    );
}
