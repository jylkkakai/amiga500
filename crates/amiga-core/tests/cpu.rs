//! Tests written from the 68000 manuals, for what the public suite does not
//! cover or gets wrong.

use amiga_core::cpu::disasm::disassemble;
use amiga_core::cpu::{Flags, State};
use amiga_core::{Bus, Cpu, FunctionCode, Lanes};

const PROGRAM: u32 = 0x1000;
const HANDLER: u32 = 0x2000;
const USER_STACK: u32 = 0x3000;
const STACK: u32 = 0x4000;
const NOP: u16 = 0x4e71;

/// 64 KB of memory filled with NOPs, and an interrupt line.
struct Memory {
    words: Vec<u16>,
    cycles: u32,
    level: u8,
    resets: u32,
    log: Vec<(char, u32, FunctionCode)>,
}

impl Memory {
    fn new(program: &[u16]) -> Memory {
        let mut memory = Memory {
            words: vec![NOP; 0x8000],
            cycles: 0,
            level: 0,
            resets: 0,
            log: Vec::new(),
        };
        memory.set_long(0, STACK);
        memory.set_long(4, PROGRAM);
        for vector in 2..64 {
            memory.set_long(vector * 4, HANDLER);
        }
        memory.load(PROGRAM, program);
        memory
    }

    fn load(&mut self, addr: u32, words: &[u16]) {
        let start = addr as usize / 2;
        self.words[start..start + words.len()].copy_from_slice(words);
    }

    fn word(&self, addr: u32) -> u16 {
        self.words[addr as usize / 2]
    }

    fn long(&self, addr: u32) -> u32 {
        (self.word(addr) as u32) << 16 | self.word(addr + 2) as u32
    }

    fn set_long(&mut self, addr: u32, value: u32) {
        self.load(addr, &[(value >> 16) as u16, value as u16]);
    }
}

impl Bus for Memory {
    fn read(&mut self, addr: u32, _: Lanes, fc: FunctionCode) -> u16 {
        self.cycles += 4;
        self.log.push(('r', addr, fc));
        self.word(addr)
    }

    fn write(&mut self, addr: u32, data: u16, lanes: Lanes, fc: FunctionCode) {
        self.cycles += 4;
        self.log.push(('w', addr, fc));
        let word = &mut self.words[addr as usize / 2];
        *word = match lanes {
            Lanes::Word => data,
            Lanes::Upper => *word & 0xff | data & 0xff00,
            Lanes::Lower => *word & 0xff00 | data & 0xff,
        };
    }

    fn idle(&mut self, cycles: u32) {
        self.cycles += cycles;
    }

    fn interrupt_level(&mut self) -> u8 {
        self.level
    }

    fn reset_devices(&mut self) {
        self.resets += 1;
    }
}

/// A CPU after reset, about to run `program` with the given status register.
fn start(program: &[u16], sr: u16) -> (Cpu, Memory) {
    let mut bus = Memory::new(program);
    let mut cpu = Cpu::new();
    cpu.reset(&mut bus);
    cpu.other_sp = USER_STACK;
    cpu.set_sr(sr);
    bus.cycles = 0;
    bus.log.clear();
    (cpu, bus)
}

/// Cycles taken by one step.
fn step(cpu: &mut Cpu, bus: &mut Memory) -> u32 {
    let before = bus.cycles;
    cpu.step(bus);
    bus.cycles - before
}

#[test]
fn flags_round_trip() {
    for bits in 0..32 {
        assert_eq!(Flags::from_bits(bits).to_bits(), bits);
    }
}

#[test]
fn reset_loads_vectors() {
    let mut bus = Memory::new(&[NOP]);
    let mut cpu = Cpu::new();
    cpu.reset(&mut bus);
    assert_eq!(cpu.instruction_address(), PROGRAM);
    assert_eq!(cpu.a[7], STACK);
    assert_eq!(cpu.sr(), 0x2700);
    assert_eq!(bus.cycles, 40);
}

#[test]
fn interrupt_above_mask_is_taken_after_the_instruction() {
    let (mut cpu, mut bus) = start(&[NOP, NOP], 0x2300);
    bus.level = 4;
    assert_eq!(step(&mut cpu, &mut bus), 4);
    assert_eq!(
        cpu.instruction_address(),
        PROGRAM + 2,
        "the current instruction finishes first"
    );
    assert_eq!(step(&mut cpu, &mut bus), 44);
    assert_eq!(cpu.instruction_address(), HANDLER);
    assert_eq!(cpu.sr(), 0x2400);
    assert_eq!(cpu.a[7], STACK - 6);
    assert_eq!(bus.word(STACK - 6), 0x2300);
    assert_eq!(bus.long(STACK - 4), PROGRAM + 2);
}

#[test]
fn interrupt_uses_autovector_of_its_level() {
    let (mut cpu, mut bus) = start(&[NOP], 0x2000);
    bus.set_long((24 + 3) * 4, 0x2468);
    bus.level = 3;
    step(&mut cpu, &mut bus);
    step(&mut cpu, &mut bus);
    assert_eq!(cpu.instruction_address(), 0x2468);
}

#[test]
fn interrupt_at_or_below_mask_waits() {
    let (mut cpu, mut bus) = start(&[NOP; 4], 0x2400);
    bus.level = 4;
    for _ in 0..4 {
        step(&mut cpu, &mut bus);
    }
    assert_eq!(cpu.instruction_address(), PROGRAM + 8);
}

#[test]
fn lowering_the_mask_lets_a_waiting_interrupt_in() {
    // move #$2000,sr
    let (mut cpu, mut bus) = start(&[0x46fc, 0x2000], 0x2700);
    bus.level = 2;
    step(&mut cpu, &mut bus);
    step(&mut cpu, &mut bus);
    assert_eq!(cpu.instruction_address(), HANDLER);
    assert_eq!(bus.long(STACK - 4), PROGRAM + 4);
}

#[test]
fn level_7_ignores_the_mask_but_fires_once() {
    let (mut cpu, mut bus) = start(&[NOP], 0x2700);
    bus.level = 7;
    step(&mut cpu, &mut bus);
    step(&mut cpu, &mut bus);
    assert_eq!(cpu.instruction_address(), HANDLER);
    step(&mut cpu, &mut bus);
    assert_eq!(
        cpu.instruction_address(),
        HANDLER + 2,
        "a constant level 7 must not fire again"
    );
    bus.level = 0;
    step(&mut cpu, &mut bus);
    bus.level = 7;
    step(&mut cpu, &mut bus);
    step(&mut cpu, &mut bus);
    assert_eq!(cpu.instruction_address(), HANDLER);
}

#[test]
fn interrupt_from_user_mode_switches_stacks_and_rte_returns() {
    let (mut cpu, mut bus) = start(&[NOP, NOP], 0x0000);
    bus.load(HANDLER, &[0x4e73]);
    bus.level = 1;
    step(&mut cpu, &mut bus);
    step(&mut cpu, &mut bus);
    assert!(cpu.supervisor);
    assert_eq!((cpu.usp(), cpu.ssp()), (USER_STACK, STACK - 6));
    bus.level = 0;
    assert_eq!(step(&mut cpu, &mut bus), 20);
    assert_eq!(cpu.sr(), 0);
    assert_eq!((cpu.a[7], cpu.ssp()), (USER_STACK, STACK));
    assert_eq!(cpu.instruction_address(), PROGRAM + 2);
}

#[test]
fn stop_waits_for_an_interrupt_and_resumes_after_itself() {
    // stop #$2300
    let (mut cpu, mut bus) = start(&[0x4e72, 0x2300, NOP], 0x2700);
    assert_eq!(step(&mut cpu, &mut bus), 4);
    assert_eq!(cpu.state, State::Stopped);
    for _ in 0..10 {
        step(&mut cpu, &mut bus);
    }
    assert_eq!(cpu.state, State::Stopped);
    bus.level = 3;
    step(&mut cpu, &mut bus);
    step(&mut cpu, &mut bus);
    assert_eq!(cpu.state, State::Stopped, "level 3 is masked");
    bus.level = 5;
    step(&mut cpu, &mut bus);
    step(&mut cpu, &mut bus);
    assert_eq!(cpu.state, State::Running);
    assert_eq!(cpu.instruction_address(), HANDLER);
    assert_eq!(bus.word(STACK - 6), 0x2300);
    assert_eq!(bus.long(STACK - 4), PROGRAM + 4);
}

#[test]
fn trace_runs_after_each_instruction() {
    let (mut cpu, mut bus) = start(&[NOP, NOP], 0xa000);
    bus.set_long(9 * 4, 0x2468);
    step(&mut cpu, &mut bus);
    assert_eq!(step(&mut cpu, &mut bus), 34);
    assert_eq!(cpu.instruction_address(), 0x2468);
    assert_eq!(cpu.sr(), 0x2000, "trace is off inside the handler");
    assert_eq!(bus.word(STACK - 6), 0xa000);
    assert_eq!(bus.long(STACK - 4), PROGRAM + 2);
}

#[test]
fn trace_comes_before_a_waiting_interrupt() {
    let (mut cpu, mut bus) = start(&[NOP], 0xa000);
    bus.set_long(9 * 4, 0x2468);
    bus.level = 2;
    step(&mut cpu, &mut bus);
    step(&mut cpu, &mut bus);
    assert_eq!(cpu.instruction_address(), 0x2468);
    step(&mut cpu, &mut bus);
    assert_eq!(cpu.instruction_address(), HANDLER);
    assert_eq!(bus.long(STACK - 10), 0x2468);
}

#[test]
fn privileged_instructions_trap_in_user_mode() {
    let programs: [&[u16]; 8] = [
        &[0x4e72, 0x2000], // stop
        &[0x4e70],         // reset
        &[0x4e73],         // rte
        &[0x46c0],         // move d0,sr
        &[0x027c, 0],      // andi #0,sr
        &[0x007c, 0],      // ori #0,sr
        &[0x4e60],         // move a0,usp
        &[0x4e68],         // move usp,a0
    ];
    for program in programs {
        let (mut cpu, mut bus) = start(program, 0);
        bus.set_long(8 * 4, 0x2468);
        assert_eq!(step(&mut cpu, &mut bus), 34);
        assert_eq!(cpu.instruction_address(), 0x2468, "{program:04x?}");
        assert_eq!(bus.long(STACK - 4), PROGRAM, "{program:04x?}");
        assert_eq!(bus.resets, 0);
    }
}

#[test]
fn reset_instruction_resets_devices() {
    let (mut cpu, mut bus) = start(&[0x4e70], 0x2000);
    assert_eq!(step(&mut cpu, &mut bus), 132);
    assert_eq!(bus.resets, 1);
}

#[test]
fn tas_tests_the_old_value_and_sets_bit_7() {
    for (old, flags) in [(0x00, 0x04), (0x01, 0x00), (0x80, 0x08), (0xff, 0x08)] {
        // tas (a0)
        let (mut cpu, mut bus) = start(&[0x4ad0], 0x2013);
        cpu.a[0] = 0x3001;
        bus.load(0x3000, &[0x1200 | old]);
        assert_eq!(step(&mut cpu, &mut bus), 14);
        assert_eq!(bus.word(0x3000), 0x1280 | old);
        assert_eq!(cpu.sr(), 0x2010 | flags, "X is kept, V and C are cleared");
    }
}

#[test]
fn tas_on_a_register_keeps_the_upper_bits() {
    let (mut cpu, mut bus) = start(&[0x4ac0], 0x2000);
    cpu.d[0] = 0x1234_5601;
    assert_eq!(step(&mut cpu, &mut bus), 4);
    assert_eq!(cpu.d[0], 0x1234_5681);
}

#[test]
fn trapv_traps_only_on_overflow() {
    for sr in [0x0000, 0x2000] {
        let (mut cpu, mut bus) = start(&[0x4e76], sr);
        assert_eq!(step(&mut cpu, &mut bus), 4);
        assert_eq!(cpu.instruction_address(), PROGRAM + 2);

        let (mut cpu, mut bus) = start(&[0x4e76], sr | 2);
        bus.set_long(7 * 4, 0x2468);
        assert_eq!(step(&mut cpu, &mut bus), 34);
        assert_eq!(cpu.instruction_address(), 0x2468);
        assert_eq!(bus.word(STACK - 6), sr | 2);
        assert_eq!(bus.long(STACK - 4), PROGRAM + 2);
        let program = if sr == 0 {
            FunctionCode::UserProgram
        } else {
            FunctionCode::SupervisorProgram
        };
        assert_eq!(bus.log[0], ('r', PROGRAM + 4, program));
    }
}

#[test]
fn link_a7_stores_the_decremented_pointer() {
    // link a7,#-8
    let (mut cpu, mut bus) = start(&[0x4e57, 0xfff8], 0x2000);
    assert_eq!(step(&mut cpu, &mut bus), 16);
    assert_eq!(bus.long(STACK - 4), STACK - 4);
    assert_eq!(cpu.a[7], STACK - 12);
}

#[test]
fn address_error_with_an_odd_stack_halts() {
    // move.w ($3001).w,d0
    let (mut cpu, mut bus) = start(&[0x3038, 0x3001], 0x2000);
    cpu.a[7] = 0x3fff;
    step(&mut cpu, &mut bus);
    assert_eq!(cpu.state, State::Halted);
    assert_eq!(step(&mut cpu, &mut bus), 4, "time still passes");
}

/// Sorts ten words with a bubble sort, twice, to check that a whole program
/// works and always takes the same time.
#[test]
fn runs_a_program_deterministically() {
    let program = [
        0x7009, //         moveq  #9,d0
        0x41f8, 0x3000, // outer: lea $3000.w,a0
        0x3200, //         move.w d0,d1
        0x5341, //         subq.w #1,d1
        0x3418, // inner:  move.w (a0)+,d2
        0xb450, //         cmp.w  (a0),d2
        0x6306, //         bls    skip
        0x3150, 0xfffe, // move.w (a0),-2(a0)
        0x3082, //         move.w d2,(a0)
        0x51c9, 0xfff2, // skip: dbf d1,inner
        0x5340, //         subq.w #1,d0
        0x66e4, //         bne    outer
        0x4e72, 0x2700, // stop
    ];
    let run = || {
        let (mut cpu, mut bus) = start(&program, 0x2700);
        bus.load(0x3000, &[7, 65535, 3, 0, 9, 3, 1000, 2, 40000, 1]);
        for _ in 0..10_000 {
            if cpu.state == State::Stopped {
                break;
            }
            cpu.step(&mut bus);
        }
        assert_eq!(cpu.state, State::Stopped);
        (bus.words[0x1800..0x180a].to_vec(), bus.cycles)
    };
    let first = run();
    assert_eq!(first.0, [0, 1, 2, 3, 3, 7, 9, 1000, 40000, 65535]);
    assert_eq!(first, run());
}

#[test]
fn disassembles() {
    let cases: &[(&[u16], &str)] = &[
        (&[0x4e71], "nop"),
        (&[0x4afc], "illegal"),
        (&[0xa123], "dc.w $a123"),
        (&[0x7eff], "moveq #-$1,d7"),
        (&[0x23fc, 0x0011, 0x2233, 0x00df, 0xf080], "move.l #$112233,$dff080"),
        (&[0x33fc, 0x7fff, 0x00df, 0xf09a], "move.w #$7fff,$dff09a"),
        (&[0x3028, 0xfffe], "move.w -$2(a0),d0"),
        (&[0x4bfa, 0x0010], "lea $1012(pc),a5"),
        (&[0x303b, 0x1804], "move.w $1006(pc,d1.l),d0"),
        (&[0x1036, 0xe0ff], "move.b -$1(a6,a6.w),d0"),
        (&[0x48e7, 0xe0c2], "movem.l d0-d2/a0-a1/a6,-(a7)"),
        (&[0x4cdf, 0x4307], "movem.l (a7)+,d0-d2/a0-a1/a6"),
        (&[0x0839, 0x0006, 0x00bf, 0xe001], "btst #6,$bfe001"),
        (&[0x66fe], "bne $1000"),
        (&[0x6000, 0x0100], "bra $1102"),
        (&[0x51c8, 0xfffc], "dbf d0,$ffe"),
        (&[0x46fc, 0x2700], "move #$2700,sr"),
        (&[0xc342], "exg d1,d2"),
        (&[0xd549], "addx.w -(a1),-(a2)"),
        (&[0xe588], "lsl.l #2,d0"),
        (&[0x4e55, 0xfff0], "link a5,#-$10"),
        (&[0x5088], "addq.l #8,a0"),
    ];
    for (words, expected) in cases {
        let (text, length) = disassemble(0x1000, |addr| words[(addr as usize - 0x1000) / 2]);
        assert_eq!(&text, expected);
        assert_eq!(length as usize, words.len() * 2, "{expected}");
    }
}

#[test]
fn trace_line_shows_state_and_instruction() {
    let (mut cpu, bus) = start(&[0x7001], 0x2704);
    cpu.d[3] = 0xabc;
    let line = cpu.trace_line(|addr| bus.word(addr));
    assert!(
        line.starts_with("001000 sr=2704 d=00000000 00000000 00000000 00000abc"),
        "{line}"
    );
    assert!(line.ends_with("00004000 moveq #$1,d0"), "{line}");
}
