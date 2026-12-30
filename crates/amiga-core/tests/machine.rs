//! Tests that use several chips together, without Kickstart.

use std::collections::BTreeSet;

use amiga_core::{
    Bus, Disk, FunctionCode, Joystick, Lanes, Machine, StateError, ADF_SIZE, AUDIO_RATE, FRAME_START, FRAME_WIDTH,
};

const CUSTOM: u32 = 0xdf_f000;
const DMACONR: u32 = 0x002;
const INTREQR: u32 = 0x01e;
const COP1LC: u32 = 0x080;
const COPJMP1: u32 = 0x088;
const DMACON: u32 = 0x096;
const COLOR00: u32 = 0x180;

/// `bra` to itself.
const FOREVER: u16 = 0x60fe;

/// A machine whose ROM holds only the given program. The overlay is off.
fn machine(program: &[u16]) -> Machine {
    let mut rom = vec![0u8; 256 * 1024];
    let mut put = |addr: usize, words: &[u16]| {
        for (i, word) in words.iter().enumerate() {
            rom[addr + i * 2..addr + i * 2 + 2].copy_from_slice(&word.to_be_bytes());
        }
    };
    put(0, &[0x0000, 0x8000, 0x00f8, 0x0100]);
    put(0x100, program);
    let mut machine = Machine::new(&rom).unwrap();
    // The overlay line becomes an output with a low level.
    write_byte(&mut machine, 0xbf_e201, 0x03);
    write_byte(&mut machine, 0xbf_e001, 0x02);
    machine
}

fn write(machine: &mut Machine, addr: u32, value: u16) {
    machine
        .hardware
        .write(addr, value, Lanes::Word, FunctionCode::SupervisorData);
}

fn write_byte(machine: &mut Machine, addr: u32, value: u8) {
    let lanes = if addr & 1 == 0 { Lanes::Upper } else { Lanes::Lower };
    machine.hardware.write(
        addr & !1,
        u16::from_be_bytes([value, value]),
        lanes,
        FunctionCode::SupervisorData,
    );
}

fn write_long(machine: &mut Machine, addr: u32, value: u32) {
    write(machine, addr, (value >> 16) as u16);
    write(machine, addr + 2, value as u16);
}

fn write_words(machine: &mut Machine, addr: u32, words: &[u16]) {
    for (i, word) in words.iter().enumerate() {
        write(machine, addr + i as u32 * 2, *word);
    }
}

fn set(machine: &mut Machine, registers: &[(u32, u16)]) {
    for &(register, value) in registers {
        write(machine, CUSTOM + register, value);
    }
}

fn read(machine: &mut Machine, addr: u32) -> u16 {
    machine.hardware.read(addr, Lanes::Word, FunctionCode::SupervisorData)
}

/// Colour in the middle of each line of the last picture.
fn line_colors(machine: &Machine) -> Vec<u16> {
    machine
        .hardware
        .frame()
        .chunks(FRAME_WIDTH)
        .map(|line| line[FRAME_WIDTH / 2])
        .collect()
}

fn wait_for_blitter(machine: &mut Machine) {
    for _ in 0..200_000 {
        if read(machine, CUSTOM + DMACONR) & 0x4000 == 0 {
            return;
        }
    }
    panic!("the Blitter never finished");
}

#[test]
fn rejects_files_that_are_not_a_rom() {
    assert!(Machine::new(&[0; 1000]).is_err());
    assert!(Machine::new(b"AMIROMTYPE1").is_err());
}

#[test]
fn overlay_shows_rom_until_it_is_turned_off() {
    let mut machine = machine(&[FOREVER]);
    write(&mut machine, 0, 0x1234);
    assert_eq!(read(&mut machine, 0), 0x1234);
    write_byte(&mut machine, 0xbf_e001, 0x03);
    assert_eq!(read(&mut machine, 2), 0x8000);
    machine.hardware.reset_devices();
    assert_eq!(read(&mut machine, 2), 0x8000, "a reset turns the overlay on");
}

#[test]
fn chip_ram_repeats_and_slow_ram_is_separate() {
    let mut machine = machine(&[FOREVER]);
    write(&mut machine, 0x1000, 0x1111);
    write(&mut machine, 0xc0_1000, 0x2222);
    assert_eq!(read(&mut machine, 0x08_1000), 0x1111);
    assert_eq!(read(&mut machine, 0x1000), 0x1111);
    assert_eq!(read(&mut machine, 0xc0_1000), 0x2222);
}

#[test]
fn copper_changes_colors_on_the_right_lines() {
    let mut machine = machine(&[FOREVER]);
    let list = [
        0x0180, 0x0000, // black
        0x6401, 0xfffe, // wait for line 100
        0x0180, 0x0f00, // red
        0x9601, 0xfffe, // wait for line 150
        0x0180, 0x000f, // blue
        0xffdf, 0xfffe, // wait for the end of line 255
        0x2001, 0xfffe, // wait for line 288
        0x0180, 0x00f0, // green
        0xffff, 0xfffe, // forever
    ];
    write_words(&mut machine, 0x2000, &list);
    write_long(&mut machine, CUSTOM + COP1LC, 0x2000);
    set(&mut machine, &[(COPJMP1, 0), (DMACON, 0x8280)]);
    machine.run_frame();
    machine.run_frame();
    let colors = line_colors(&machine);
    for (line, &color) in colors.iter().enumerate() {
        let expected = match line {
            0..=99 => 0x000,
            100..=149 => 0xf00,
            150..=287 => 0x00f,
            _ => 0x0f0,
        };
        assert_eq!(color, expected, "line {line}");
    }
}

#[test]
fn copper_moves_are_eight_lores_pixels_apart() {
    let mut machine = machine(&[FOREVER]);
    let mut list = vec![0x6441, 0xfffe];
    for i in 1..=8 {
        list.extend([0x0180, i]);
    }
    list.extend([0x0180, 0, 0xffff, 0xfffe]);
    write_words(&mut machine, 0x2000, &list);
    write_long(&mut machine, CUSTOM + COP1LC, 0x2000);
    set(&mut machine, &[(COPJMP1, 0), (DMACON, 0x8280)]);
    machine.run_frame();
    machine.run_frame();
    let line = &machine.hardware.frame()[100 * FRAME_WIDTH..101 * FRAME_WIDTH];
    for color in 1..=8 {
        assert_eq!(
            line.iter().filter(|&&c| c == color).count(),
            16,
            "colour {color}, in hires pixels"
        );
    }
}

#[test]
fn copper_cannot_touch_protected_registers() {
    for (danger, expected) in [(0, 0), (2, 1)] {
        let mut machine = machine(&[FOREVER]);
        // BLTDDAT is harmless, and the Copper stops if it may not write it.
        write_words(&mut machine, 0x2000, &[0x0070, 0, 0x0180, 1, 0xffff, 0xfffe]);
        write_long(&mut machine, CUSTOM + COP1LC, 0x2000);
        set(&mut machine, &[(0x02e, danger), (COPJMP1, 0), (DMACON, 0x8280)]);
        machine.run_frame();
        machine.run_frame();
        assert_eq!(line_colors(&machine)[200], expected);
    }
}

#[test]
fn copper_skips_only_past_the_position() {
    let mut machine = machine(&[FOREVER]);
    let list = [
        0x6401, 0xfffe, // wait for line 100
        0x3201, 0xffff, // skip if past line 50
        0x0180, 0x0f00, // skipped
        0xc801, 0xffff, // skip if past line 200
        0x0180, 0x00f0, // not skipped
        0x0180, 0x000f, //
        0xffff, 0xfffe,
    ];
    write_words(&mut machine, 0x2000, &list);
    write_long(&mut machine, CUSTOM + COP1LC, 0x2000);
    set(&mut machine, &[(COPJMP1, 0), (DMACON, 0x8280)]);
    machine.run_frame();
    machine.run_frame();
    let line = &machine.hardware.frame()[100 * FRAME_WIDTH..101 * FRAME_WIDTH];
    assert!(!line.contains(&0xf00));
    assert!(line.contains(&0x0f0));
    assert!(line.contains(&0x00f));
}

#[test]
fn copper_waits_for_the_blitter() {
    let mut machine = machine(&[FOREVER]);
    let list = [
        0x0180, 0x0f00, //
        0x3201, 0x7ffe, // wait for line 50 and the Blitter
        0x0180, 0x000f, //
        0xffff, 0xfffe,
    ];
    write_words(&mut machine, 0x2000, &list);
    write_long(&mut machine, CUSTOM + COP1LC, 0x2000);
    set(
        &mut machine,
        &[(COPJMP1, 0), (DMACON, 0x82c0), (0x040, 0x09f0), (0x042, 0)],
    );
    machine.run_frame();
    // 256 rows of 64 words at two clocks each last about 145 lines. The blit
    // writes zeros over zeros.
    write_long(&mut machine, CUSTOM + 0x050, 0x4_0000);
    write_long(&mut machine, CUSTOM + 0x054, 0x4_0000);
    set(&mut machine, &[(0x058, 256 << 6)]);
    machine.run_frame();
    let first_blue = line_colors(&machine).iter().position(|&c| c == 0x00f).unwrap();
    assert!((143..160).contains(&first_blue), "{first_blue}");
    machine.run_frame();
    let first_blue = line_colors(&machine).iter().position(|&c| c == 0x00f).unwrap();
    assert_eq!(first_blue, 50, "no wait without a blit");
}

#[test]
fn blitter_copies_a_rectangle() {
    let mut machine = machine(&[FOREVER]);
    let source: Vec<u16> = (0..40).map(|i| 0x1000 + i).collect();
    write_words(&mut machine, 0x3000, &source);
    set(
        &mut machine,
        &[
            (DMACON, 0x8240),
            (0x040, 0x09f0),
            (0x042, 0),
            (0x044, 0xffff),
            (0x046, 0xffff),
        ],
    );
    // Three of eight words, five rows, to a destination four words wide.
    set(&mut machine, &[(0x064, 10), (0x066, 2)]);
    write_long(&mut machine, CUSTOM + 0x050, 0x3002);
    write_long(&mut machine, CUSTOM + 0x054, 0x4000);
    set(&mut machine, &[(0x058, 5 << 6 | 3)]);
    assert_eq!(read(&mut machine, CUSTOM + DMACONR) & 0x4000, 0x4000);
    wait_for_blitter(&mut machine);
    for row in 0..5 {
        for column in 0..4 {
            let expected = if column < 3 {
                0x1000 + (row * 8 + column + 1) as u16
            } else {
                0
            };
            assert_eq!(read(&mut machine, 0x4000 + row * 8 + column * 2), expected);
        }
    }
    assert_eq!(read(&mut machine, CUSTOM + INTREQR) & 0x40, 0x40);
    assert_eq!(
        read(&mut machine, CUSTOM + DMACONR) & 0x2000,
        0,
        "the result was not all zero"
    );
}

#[test]
fn blitter_moves_overlapping_memory_in_descending_mode() {
    let mut machine = machine(&[FOREVER]);
    write_words(&mut machine, 0x3000, &[1, 2, 3, 4, 5, 6, 0, 0]);
    set(
        &mut machine,
        &[
            (DMACON, 0x8240),
            (0x040, 0x09f0),
            (0x042, 2),
            (0x044, 0xffff),
            (0x046, 0xffff),
        ],
    );
    set(&mut machine, &[(0x064, 0), (0x066, 0)]);
    write_long(&mut machine, CUSTOM + 0x050, 0x300a);
    write_long(&mut machine, CUSTOM + 0x054, 0x300c);
    set(&mut machine, &[(0x058, 1 << 6 | 6)]);
    wait_for_blitter(&mut machine);
    let words: Vec<u16> = (0..8).map(|i| read(&mut machine, 0x3000 + i * 2)).collect();
    assert_eq!(words, [1, 1, 2, 3, 4, 5, 6, 0]);
}

#[test]
fn blitter_shifts_and_masks() {
    let mut machine = machine(&[FOREVER]);
    write_words(&mut machine, 0x3000, &[0xffff, 0xffff, 0xffff]);
    set(
        &mut machine,
        &[
            (DMACON, 0x8240),
            (0x040, 0x49f0),
            (0x042, 0),
            (0x044, 0x0fff),
            (0x046, 0xf000),
        ],
    );
    set(&mut machine, &[(0x064, 0), (0x066, 0)]);
    write_long(&mut machine, CUSTOM + 0x050, 0x3000);
    write_long(&mut machine, CUSTOM + 0x054, 0x4000);
    set(&mut machine, &[(0x058, 1 << 6 | 3)]);
    wait_for_blitter(&mut machine);
    let words: Vec<u16> = (0..3).map(|i| read(&mut machine, 0x4000 + i * 2)).collect();
    assert_eq!(words, [0x00ff, 0xffff, 0xff00]);
}

/// The Blitter reports its end before the last word is in memory, but a program
/// that waits for it still finds the word there.
#[test]
fn last_word_is_there_when_the_blitter_is_done() {
    for bplcon0 in [0, 0x6000] {
        let mut machine = machine(&[FOREVER]);
        write(&mut machine, 0x3000, 0x1234);
        let display = [
            (0x08e, 0x2c81),
            (0x090, 0x2cc1),
            (0x092, 0x38),
            (0x094, 0xd0),
            (0x100, bplcon0),
        ];
        set(&mut machine, &display);
        machine.run_frame();
        for i in 0..200 {
            let registers = [
                (DMACON, 0x8340),
                (0x040, 0x09f0),
                (0x042, 0),
                (0x044, 0xffff),
                (0x046, 0xffff),
            ];
            set(&mut machine, &registers);
            write_long(&mut machine, CUSTOM + 0x050, 0x3000);
            write_long(&mut machine, CUSTOM + 0x054, 0x4000 + i * 2);
            set(&mut machine, &[(0x058, 1 << 6 | 1)]);
            wait_for_blitter(&mut machine);
            assert_eq!(read(&mut machine, 0x4000 + i * 2), 0x1234, "blit {i}");
        }
    }
}

const BITMAP: u32 = 0x1_0000;
const BYTES_PER_ROW: i32 = 40;

/// Draws a line the way the hardware manual describes.
fn draw_line(machine: &mut Machine, (x1, y1): (i32, i32), (x2, y2): (i32, i32)) {
    let (dx, dy) = ((x2 - x1).abs(), (y2 - y1).abs());
    let (long, short) = (dx.max(dy), dx.min(dy));
    let octant = if dx > dy {
        0x10 | if y2 < y1 { 0x08 } else { 0 } | if x2 < x1 { 0x04 } else { 0 }
    } else {
        (if x2 < x1 { 0x08 } else { 0 }) | if y2 < y1 { 0x04 } else { 0 }
    };
    let error = 4 * short - 2 * long;
    let sign = if error < 0 { 0x40 } else { 0 };
    let start = BITMAP + (y1 * BYTES_PER_ROW + x1 / 16 * 2) as u32;
    set(
        machine,
        &[
            (0x040, (x1 as u16 & 15) << 12 | 0x0bca),
            (0x042, octant | sign | 1),
            (0x044, 0xffff),
            (0x046, 0xffff),
            (0x060, BYTES_PER_ROW as u16),
            (0x062, (4 * short) as u16),
            (0x064, (4 * (short - long)) as u16),
            (0x066, BYTES_PER_ROW as u16),
            (0x072, 0xffff),
            (0x074, 0x8000),
            (0x052, error as u16),
        ],
    );
    write_long(machine, CUSTOM + 0x048, start);
    write_long(machine, CUSTOM + 0x054, start);
    set(machine, &[(0x058, ((long + 1) as u16) << 6 | 2)]);
    wait_for_blitter(machine);
}

#[test]
fn blitter_draws_lines_in_every_direction() {
    let center = (100, 60);
    let ends = [
        (150, 80),
        (120, 110),
        (80, 110),
        (50, 80),
        (50, 40),
        (80, 10),
        (120, 10),
        (150, 40), // octants
        (150, 60),
        (50, 60),
        (100, 110),
        (100, 10), // straight
        (140, 100),
        (60, 100),
        (60, 20),
        (140, 20), // diagonal
        (100, 60),
        (101, 60), // short
    ];
    for end in ends {
        let mut machine = machine(&[FOREVER]);
        set(&mut machine, &[(DMACON, 0x8240)]);
        draw_line(&mut machine, center, end);
        let mut dots = BTreeSet::new();
        for y in 0..128 {
            for x in 0..BYTES_PER_ROW * 8 {
                let word = machine.hardware.peek(BITMAP + (y * BYTES_PER_ROW + x / 16 * 2) as u32);
                if word << (x & 15) & 0x8000 != 0 {
                    dots.insert((x, y));
                }
            }
        }
        let (dx, dy) = (end.0 - center.0, end.1 - center.1);
        let long = dx.abs().max(dy.abs());
        assert_eq!(dots.len() as i32, long + 1, "line to {end:?}");
        assert!(
            dots.contains(&center) && dots.contains(&end),
            "line to {end:?} misses an end"
        );
        for (x, y) in dots {
            // Distance from the ideal line, along the minor axis.
            let off = ((x - center.0) * dy - (y - center.1) * dx).abs();
            assert!(2 * off <= long.max(1), "dot ({x}, {y}) is off the line to {end:?}");
        }
    }
}

/// Clocks the Blitter needs for a job with no other DMA except refresh.
fn blit_clocks(con0: u16, size: u16) -> u64 {
    let mut machine = machine(&[FOREVER]);
    set(
        &mut machine,
        &[(DMACON, 0x8240), (0x040, con0), (0x042, 0), (0x058, size)],
    );
    let start = machine.hardware.clock();
    while machine
        .hardware
        .read(CUSTOM + INTREQR, Lanes::Word, FunctionCode::SupervisorData)
        & 0x40
        == 0
    {
        // Rare polling, since each read takes a slot from the Blitter.
        machine.hardware.idle(200);
    }
    machine.hardware.clock() - start
}

#[test]
fn blitter_speed_depends_on_the_channels() {
    // 64 rows of 32 words. Clocks per word from the hardware manual.
    for (con0, per_word) in [(0x0100, 2), (0x09f0, 2), (0x0dfc, 3), (0x0fca, 4)] {
        let clocks = blit_clocks(con0, 64 << 6 | 32) as f64;
        let ideal = 2048.0 * per_word as f64;
        let ratio = clocks / ideal;
        // Refresh takes 4 of 227 slots, and polling adds up to 100.
        assert!((1.0..1.08).contains(&ratio), "{con0:04x}: {ratio}");
    }
}

/// Rounds of a loop in chip RAM within one frame.
fn chip_ram_speed(bplcon0: u16, ddfstrt: u16, ddfstop: u16) -> u32 {
    // jmp $2000
    let mut machine = machine(&[0x4ef9, 0x0000, 0x2000]);
    // loop: addq.l #1,d0 / bra loop
    write_words(&mut machine, 0x2000, &[0x5280, 0x60fc]);
    set(
        &mut machine,
        &[(DMACON, 0x8300), (0x100, bplcon0), (0x092, ddfstrt), (0x094, ddfstop)],
    );
    set(&mut machine, &[(0x08e, 0x2c81), (0x090, 0x2cc1)]);
    machine.run_frame();
    let before = machine.cpu.d[0];
    machine.run_frame();
    machine.cpu.d[0] - before
}

#[test]
fn bitplane_dma_slows_the_cpu() {
    let none = chip_ram_speed(0x0000, 0x38, 0xd0);
    let four_lores = chip_ram_speed(0x4000, 0x38, 0xd0);
    let six_lores = chip_ram_speed(0x6000, 0x38, 0xd0);
    let four_hires = chip_ram_speed(0xc000, 0x3c, 0xd4);
    // The loop takes 18 CPU cycles, one more access than a multiple of four.
    assert!((7600..=7900).contains(&none), "{none}");
    assert!(four_lores as f64 > none as f64 * 0.85, "{four_lores} of {none}");
    assert!(six_lores < four_lores, "{six_lores} of {four_lores}");
    // The CPU gets no slots while the picture is fetched: 160 of 227 slots on
    // 256 of 313 lines.
    let ratio = four_hires as f64 / none as f64;
    assert!((0.38..0.48).contains(&ratio), "{ratio}");
}

/// Counts interrupts of a level in D0, and the main loop in D1.
fn count_interrupts(vector: u32, setup: impl Fn(&mut Machine), acknowledge: &[u16], frames: u32) -> u32 {
    // move.w #$2000,sr / loop: addq.l #1,d1 / bra loop
    let mut machine = machine(&[0x46fc, 0x2000, 0x5281, 0x60fc]);
    write_long(&mut machine, vector, 0x2000);
    let mut handler = vec![0x5280]; // addq.l #1,d0
    handler.extend(acknowledge);
    handler.push(0x4e73); // rte
    write_words(&mut machine, 0x2000, &handler);
    setup(&mut machine);
    for _ in 0..frames {
        machine.run_frame();
    }
    assert!(machine.cpu.d[1] > 1000, "the main program must also run");
    machine.cpu.d[0]
}

#[test]
fn vertical_blank_interrupts_once_per_frame() {
    // move.w #$20,$dff09c
    let acknowledge = [0x33fc, 0x0020, 0x00df, 0xf09c];
    let count = count_interrupts(0x6c, |m| set(m, &[(0x09a, 0xc020)]), &acknowledge, 11);
    assert!((10..=11).contains(&count), "{count}");
}

/// One more instruction runs after a program asks for an interrupt.
#[test]
fn interrupt_comes_right_after_its_request() {
    // move.w #$2000,sr / move.w #$8004,$dff09c / addq.l #1,d0, several times
    let mut program = vec![0x46fc, 0x2000, 0x33fc, 0x8004, 0x00df, 0xf09c];
    program.extend([0x5280; 20]);
    let mut machine = machine(&program);
    write_long(&mut machine, 0x64, 0x2000);
    write_words(&mut machine, 0x2000, &[FOREVER]);
    set(&mut machine, &[(0x09a, 0xc004)]);
    machine.run_frame();
    assert_eq!(machine.cpu.d[0], 1);
}

#[test]
fn cia_timer_interrupts_at_its_rate() {
    // Timer A of CIA-A: every 7094 cycles of the E clock is 100 Hz.
    let setup = |machine: &mut Machine| {
        set(machine, &[(0x09a, 0xc008)]);
        for (addr, value) in [
            (0xbf_ed01, 0x81),
            (0xbf_e401, 0xb5),
            (0xbf_e501, 0x1b),
            (0xbf_ee01, 0x01),
        ] {
            write_byte(machine, addr, value);
        }
    };
    // tst.b $bfed01 / move.w #8,$dff09c
    let acknowledge = [0x4a39, 0x00bf, 0xed01, 0x33fc, 0x0008, 0x00df, 0xf09c];
    let count = count_interrupts(0x68, setup, &acknowledge, 50);
    assert!((99..=101).contains(&count), "{count}");
}

#[test]
fn cia_access_takes_10_to_18_cycles() {
    let mut machine = machine(&[FOREVER]);
    let mut seen = BTreeSet::new();
    for i in 0..40 {
        machine.hardware.idle(2 * (i % 7));
        let start = machine.hardware.clock();
        read(&mut machine, 0xbf_e000);
        seen.insert((machine.hardware.clock() - start) * 2);
    }
    assert_eq!(seen.into_iter().collect::<Vec<_>>(), [10, 12, 14, 16, 18]);
}

#[test]
fn bitplanes_appear_in_the_display_window() {
    let mut machine = machine(&[FOREVER]);
    for word in 0..20 * 256 {
        write(&mut machine, BITMAP + word * 2, 0xffff);
    }
    let list = [0x00e0, (BITMAP >> 16) as u16, 0x00e2, BITMAP as u16, 0xffff, 0xfffe];
    write_words(&mut machine, 0x2000, &list);
    write_long(&mut machine, CUSTOM + COP1LC, 0x2000);
    set(
        &mut machine,
        &[
            (0x100, 0x1000),
            (0x102, 0),
            (0x108, 0),
            (0x08e, 0x2c81),
            (0x090, 0x2cc1),
        ],
    );
    set(
        &mut machine,
        &[(0x092, 0x38), (0x094, 0xd0), (COLOR00, 0), (0x182, 0xfff)],
    );
    set(&mut machine, &[(COPJMP1, 0), (DMACON, 0x8380)]);
    machine.run_frame();
    machine.run_frame();
    for (y, line) in machine.hardware.frame().chunks(FRAME_WIDTH).enumerate() {
        let lit: Vec<usize> = (0..FRAME_WIDTH).filter(|&x| line[x] != 0).collect();
        if (0x2c..0x12c).contains(&y) {
            assert_eq!((lit.len(), lit[0]), (640, 0x81 * 2 - FRAME_START), "line {y}");
        } else {
            assert!(lit.is_empty(), "line {y}");
        }
    }
}

#[test]
fn runs_are_identical() {
    let run = || {
        let mut machine = machine(&[0x46fc, 0x2000, 0x5281, 0x33c1, 0x00df, 0xf180, 0x60f6]);
        for _ in 0..5 {
            machine.run_frame();
        }
        (
            machine.hardware.frame().to_vec(),
            machine.hardware.clock(),
            machine.trace_line(),
        )
    };
    assert!(run() == run());
}

/// Selects DF0 with the motor on.
fn start_drive(machine: &mut Machine) {
    write_byte(machine, 0xbf_d300, 0xff);
    write_byte(machine, 0xbf_d100, 0x7f);
    write_byte(machine, 0xbf_d100, 0x77);
}

#[test]
fn disk_dma_starts_after_the_sync_word() {
    let mut machine = machine(&[FOREVER]);
    machine
        .hardware
        .insert_disk(0, Some(Disk::from_adf(&vec![0; ADF_SIZE]).unwrap()));
    start_drive(&mut machine);
    set(&mut machine, &[(DMACON, 0x8210), (0x09e, 0x9500), (0x07e, 0x4489)]);
    write_long(&mut machine, CUSTOM + 0x020, 0x5000);
    write(&mut machine, 0x5000 + 200, 0x1234);
    set(&mut machine, &[(0x024, 0x8064)]);
    machine.run_frame();
    assert_eq!(machine.hardware.peek(0x5000), 0, "DSKLEN has to be written twice");
    set(&mut machine, &[(0x024, 0x8064)]);
    // A sector passes in about 17 milliseconds.
    for _ in 0..3 {
        machine.run_frame();
    }
    assert_eq!(
        read(&mut machine, CUSTOM + INTREQR) & 0x1002,
        0x1002,
        "block done and sync found"
    );
    assert_eq!(machine.hardware.peek(0x5000), 0x4489, "the second sync word is data");
    // Format, track 0, some sector: the odd bits of $ff00 are $5500.
    assert_eq!(machine.hardware.peek(0x5002) & 0x5555, 0x5500);
    assert_eq!(machine.hardware.peek(0x5000 + 200), 0x1234, "no more than 100 words");
}

#[test]
fn index_pulse_interrupts_five_times_per_second() {
    let setup = |machine: &mut Machine| {
        machine
            .hardware
            .insert_disk(0, Some(Disk::from_adf(&vec![0; ADF_SIZE]).unwrap()));
        start_drive(machine);
        write_byte(machine, 0xbf_dd00, 0x90);
        set(machine, &[(0x09a, 0xe000)]);
    };
    // tst.b $bfdd00 / move.w #$2000,$dff09c
    let acknowledge = [0x4a39, 0x00bf, 0xdd00, 0x33fc, 0x2000, 0x00df, 0xf09c];
    let count = count_interrupts(0x78, setup, &acknowledge, 100);
    assert!((9..=10).contains(&count), "{count} in two seconds");
}

/// A display with sprite 0 (and 1) at low resolution pixel 40, line 60.
fn sprite_picture(second: Option<[u16; 2]>, bplcon2: u16, plane: u16) -> Vec<u16> {
    let mut machine = machine(&[FOREVER]);
    let (x, y) = (128 + 40, 44 + 60);
    let position = y << 8 | x >> 1;
    let control = |attached: u16| (y + 2) << 8 | attached | x & 1;
    write_words(
        &mut machine,
        0x3000,
        &[position, control(0), 0xc000, 0xa000, 0x8000, 0, 0, 0],
    );
    let [a, b] = second.unwrap_or_default();
    let words = [position, control(0x80), a, b, 0, 0, 0, 0];
    write_words(&mut machine, 0x3100, if second.is_some() { &words } else { &[0; 8] });
    for word in 0..20 * 256 {
        write(&mut machine, BITMAP + word * 2, plane);
    }
    let mut list = vec![0x00e0, (BITMAP >> 16) as u16, 0x00e2, BITMAP as u16];
    for sprite in 0..8 {
        let address = [0x3000, 0x3100, 0x3200][sprite.min(2)];
        list.extend([0x0120 + sprite as u16 * 4, 0, 0x0122 + sprite as u16 * 4, address]);
    }
    list.extend([0xffff, 0xfffe]);
    write_words(&mut machine, 0x2000, &list);
    write_long(&mut machine, CUSTOM + COP1LC, 0x2000);
    for color in 0..32 {
        set(&mut machine, &[(COLOR00 + color * 2, color as u16)]);
    }
    set(
        &mut machine,
        &[(0x100, 0x1000), (0x102, 0), (0x104, bplcon2), (0x108, 0)],
    );
    set(
        &mut machine,
        &[(0x08e, 0x2c81), (0x090, 0x2cc1), (0x092, 0x38), (0x094, 0xd0)],
    );
    set(&mut machine, &[(COPJMP1, 0), (DMACON, 0x83a0)]);
    machine.run_frame();
    machine.run_frame();
    let frame = machine.hardware.frame();
    let left = (0x81 + 40) * 2 - FRAME_START;
    assert!(
        frame[(44 + 62) * FRAME_WIDTH + left..][..8].iter().all(|&c| c < 16),
        "two lines high"
    );
    // Four low resolution pixels of both lines.
    [104, 105]
        .into_iter()
        .flat_map(|y| (0..4).map(move |x| frame[y * FRAME_WIDTH + left + x * 2]))
        .collect()
}

#[test]
fn sprites_show_their_image() {
    // First line %1100 and %1010, second line %1000 and %0000.
    assert_eq!(sprite_picture(None, 0x24, 0), [19, 17, 18, 0, 17, 0, 0, 0]);
}

#[test]
fn attached_sprites_have_fifteen_colors() {
    assert_eq!(
        sprite_picture(Some([0x8000, 0x4000]), 0x24, 0),
        [16 + 7, 16 + 9, 16 + 2, 0, 17, 0, 0, 0]
    );
}

#[test]
fn sprite_priority_against_the_picture() {
    assert_eq!(sprite_picture(None, 0x24, 0xffff), [19, 17, 18, 1, 17, 1, 1, 1]);
    assert_eq!(sprite_picture(None, 0, 0xffff), [1; 8]);
}

/// Lines of the next test pictures that have a sprite.
const SPRITE_TOP: usize = 100;

/// Shows one of the sprites, which is one pixel wide, in lines 100 to 103 at a
/// horizontal position. An image of two pixels follows in memory for every line
/// from 104. Returns the sprite pixels of some lines from the top of the image
/// on, as positions of the beam counter.
fn sprite_lines(sprite: u16, x: u16, registers: &[(u32, u16)], list: &[u16]) -> Vec<Vec<usize>> {
    let mut machine = machine(&[FOREVER]);
    let top = SPRITE_TOP as u16;
    let mut words = vec![top << 8 | x >> 1, (top + 4) << 8 | x & 1];
    words.extend([0x8000, 0].repeat(4));
    words.extend([0xc000, 0].repeat(40));
    write_words(&mut machine, 0x3000, &words);
    write_words(&mut machine, 0x3400, &[0xe000, 0].repeat(40));
    let mut start = Vec::new();
    for number in 0..8 {
        let address = if number == sprite { 0x3000 } else { 0x3800 };
        start.extend([0x0120 + number * 4, 0, 0x0122 + number * 4, address]);
    }
    write_words(&mut machine, 0x2000, &[&start, list, &[0xffff, 0xfffe]].concat());
    write_long(&mut machine, CUSTOM + COP1LC, 0x2000);
    for color in 17..32 {
        set(&mut machine, &[(COLOR00 + color * 2, 0xfff)]);
    }
    set(
        &mut machine,
        &[(0x08e, 0x2c81), (0x090, 0x2cc1), (0x092, 0x38), (0x094, 0xd0)],
    );
    set(&mut machine, &[(0x100, 0x1200), (0x104, 0x24)]);
    set(&mut machine, registers);
    // The bitmap is empty memory.
    set(&mut machine, &[(0x0e0, 1), (COPJMP1, 0), (DMACON, 0x83a0)]);
    machine.run_frame();
    machine.run_frame();
    let lines = machine.hardware.frame().chunks(FRAME_WIDTH).skip(SPRITE_TOP);
    lines
        .take(6)
        .map(|line| {
            (0..FRAME_WIDTH / 2)
                .filter(|&x| line[x * 2] != 0)
                .map(|x| x + FRAME_START / 2)
                .collect()
        })
        .collect()
}

#[test]
fn sprites_stop_only_when_the_line_matches() {
    let none = Vec::new();
    let one = vec![201];
    let two = vec![201, 202];
    let normal = [&one, &one, &one, &one, &none, &none].map(Clone::clone);
    assert_eq!(sprite_lines(0, 200, &[], &[]), normal);
    // The stop line changes before it is reached.
    let changed = sprite_lines(0, 200, &[], &[0x6601, 0xfffe, 0x0142, 0]);
    assert_eq!(changed, [&one, &one, &one, &one, &two, &two].map(Clone::clone));
    // It changes to the current line, too late for the comparison at its start.
    let now = sprite_lines(0, 200, &[], &[0x6641, 0xfffe, 0x0142, 0x6600]);
    assert_eq!(now[2], none, "writing SPRxCTL turns the image off");
    assert_eq!(now[3], none);
}

#[test]
fn sprites_need_a_line_with_bitplane_data() {
    let list = [0x0100, 0x0200, 0x6601, 0xfffe, 0x0100, 0x1200];
    let lines = sprite_lines(0, 200, &[], &list);
    assert_eq!(lines.iter().map(Vec::len).collect::<Vec<_>>(), [0, 0, 1, 1, 0, 0]);
}

#[test]
fn bitplane_dma_stops_sprite_dma() {
    let visible = |sprite, ddfstrt| {
        let lines = sprite_lines(sprite, 200, &[(0x092, ddfstrt)], &[]);
        lines.iter().map(Vec::len).collect::<Vec<_>>() == [1, 1, 1, 1, 0, 0]
    };
    assert!((0..8).all(|sprite| visible(sprite, 0x38)));
    assert_eq!(
        [3, 4, 5, 6, 7].map(|sprite| visible(sprite, 0x28)),
        [true, false, false, false, false]
    );
}

/// A pointer that DMA uses in the next slot keeps its old value.
#[test]
fn late_write_to_a_sprite_pointer_is_lost() {
    // Sprite 0 has the slots $15 and $17. The Copper writes in slot $12 or $14.
    let width = |wait| sprite_lines(0, 200, &[], &[wait, 0xfffe, 0x0122, 0x3400])[2].len();
    assert_eq!([width(0x6611), width(0x6613)], [3, 1]);
}

/// Sprite 0 reads its words in the slots $15 and $17, if DMA was still on two
/// clocks before.
#[test]
fn sprite_dma_can_stop_between_two_words() {
    // Pixels of the first word alone are black. Once one word is left out, the
    // others change places.
    let swapped = |wait| {
        let list = [wait, 0xfffe, 0x0096, 0x0020, 0x66c1, 0xfffe, 0x0096, 0x8020];
        sprite_lines(0, 200, &[(0x1a2, 0)], &list)[3].len() == 1
    };
    // The Copper writes in the slots $12, $14 and $16.
    assert_eq!([0x6611, 0x6613, 0x6615].map(swapped), [false, true, false]);
}

/// A write to a sprite register shows after the first pixel of its clock if it
/// is data, and after the second if it is the position.
#[test]
fn sprite_registers_take_effect_at_an_exact_pixel() {
    // The write is in slot $80, at pixels 256 and 257.
    let row = |x, register, value| sprite_lines(0, x, &[], &[0x667f, 0xfffe, register, value])[2].clone();
    assert_eq!(row(256, 0x0144, 0xe000), [257]);
    assert_eq!(row(257, 0x0144, 0xe000), [258, 259, 260]);
    assert_eq!(row(256, 0x0140, 0x6490), [257, 289]);
    assert_eq!(row(257, 0x0140, 0x6490), [258, 290]);
    assert_eq!(row(258, 0x0140, 0x6490), [289]);
}

#[test]
fn mouse_buttons_and_movement() {
    let mut machine = machine(&[FOREVER]);
    machine.hardware.move_mouse(5, -2);
    machine.run_frame();
    assert_eq!(read(&mut machine, CUSTOM + 0x00a), 0xfe05);
    assert_eq!(read(&mut machine, 0xbf_e000) & 0x40, 0x40);
    assert_eq!(read(&mut machine, CUSTOM + 0x016) & 0x400, 0x400);
    machine.hardware.set_mouse_buttons(true, true);
    assert_eq!(read(&mut machine, 0xbf_e000) & 0x40, 0);
    assert_eq!(read(&mut machine, CUSTOM + 0x016) & 0x400, 0);
}

/// Registers of a sound channel: location, length, period, volume and data.
fn audio(channel: u32) -> [u32; 5] {
    [0, 4, 6, 8, 10].map(|register| 0x0a0 + channel * 16 + register)
}

/// Puts one period of a square wave, 8 bytes, at $3000.
fn square_wave(machine: &mut Machine) {
    write_words(machine, 0x3000, &[0x7f7f, 0x7f7f, 0x8181, 0x8181]);
}

fn play(machine: &mut Machine, channel: u32, period: u16, volume: u16) {
    let [location, length, per, vol, _] = audio(channel);
    write_long(machine, CUSTOM + location, 0x3000);
    set(
        machine,
        &[
            (length, 4),
            (per, period),
            (vol, volume),
            (DMACON, 0x8200 | 1 << channel),
        ],
    );
}

fn record(machine: &mut Machine, frames: u32) -> [Vec<f32>; 2] {
    let mut sound = [Vec::new(), Vec::new()];
    for _ in 0..frames {
        machine.run_frame();
        for sample in machine.hardware.sound() {
            sound[0].push(sample[0]);
            sound[1].push(sample[1]);
        }
    }
    sound
}

fn frequency(sound: &[f32]) -> f64 {
    let rises = sound.windows(2).filter(|pair| pair[0] < 0.0 && pair[1] >= 0.0).count();
    rises as f64 * AUDIO_RATE / sound.len() as f64
}

/// The highest level in the second half, after the filters have settled.
fn peak(sound: &[f32]) -> f32 {
    sound[sound.len() / 2..]
        .iter()
        .fold(0.0, |peak, sample| peak.max(sample.abs()))
}

#[test]
fn sound_has_the_right_pitch_and_side() {
    for channel in 0..4 {
        for period in [124, 428, 1000] {
            let mut machine = machine(&[FOREVER]);
            square_wave(&mut machine);
            play(&mut machine, channel, period, 64);
            let sound = record(&mut machine, 50);
            let side = (channel == 1 || channel == 2) as usize;
            let expected = 3_546_895.0 / period as f64 / 8.0;
            let heard = frequency(&sound[side]);
            assert!(
                (heard / expected - 1.0).abs() < 0.01,
                "period {period}: {heard} Hz, not {expected}"
            );
            assert!(sound[1 - side].iter().all(|&sample| sample == 0.0));
        }
    }
}

#[test]
fn volume_is_linear_and_channels_add_up() {
    let level = |volumes: &[(u32, u16)]| {
        let mut machine = machine(&[FOREVER]);
        square_wave(&mut machine);
        for &(channel, volume) in volumes {
            play(&mut machine, channel, 2000, volume);
        }
        peak(&record(&mut machine, 20)[0])
    };
    let full = level(&[(0, 64)]);
    assert!((0.45..0.55).contains(&full), "{full}");
    assert!((level(&[(0, 16)]) / full - 0.25).abs() < 0.001);
    assert_eq!(level(&[(0, 0x7f)]), full, "bit 6 is the maximum");
    assert_eq!(level(&[(0, 0)]), 0.0);
    assert!(level(&[(0, 64), (3, 64)]) > full * 1.8);
}

#[test]
fn power_led_filter_removes_high_tones() {
    let level = |led: u8, period: u16| {
        let mut machine = machine(&[FOREVER]);
        square_wave(&mut machine);
        write_byte(&mut machine, 0xbf_e001, led);
        play(&mut machine, 0, period, 64);
        peak(&record(&mut machine, 20)[0])
    };
    // 3.2 kHz, where the filter lets through about two thirds.
    let near = level(0, 138) / level(2, 138);
    assert!((0.5..0.75).contains(&near), "{near}");
    let low = level(0, 2000) / level(2, 2000);
    assert!((0.95..1.1).contains(&low), "{low}");
}

#[test]
fn sound_interrupts_once_per_block() {
    let setup = |machine: &mut Machine| {
        square_wave(machine);
        play(machine, 1, 500, 64);
        set(machine, &[(0x09a, 0xc100)]);
    };
    // Four words of 1000 colour clocks each, in ten frames.
    let count = count_interrupts(0x70, setup, &[0x33fc, 0x0100, 0x00df, 0xf09c], 10);
    let expected = 10 * 313 * 227 / 4000;
    assert!(
        (expected - 2..=expected + 2).contains(&count),
        "{count}, not {expected}"
    );
}

#[test]
fn the_cpu_can_play_without_dma() {
    let mut machine = machine(&[FOREVER]);
    let [_, _, period, volume, data] = audio(2);
    set(&mut machine, &[(period, 1000), (volume, 64), (data, 0x7f7f)]);
    assert_eq!(
        read(&mut machine, CUSTOM + INTREQR) & 0x200,
        0x200,
        "asks for the next word"
    );
    let sound = record(&mut machine, 1);
    // The request was not answered, so it stops after two bytes.
    let loud = sound[1].iter().filter(|&&sample| sample > 0.25).count();
    assert!((115..=135).contains(&loud), "{loud}");
}

#[test]
fn a_channel_can_change_the_volume_or_period_of_the_next() {
    let run = |adkcon: u16, word: u16| {
        let mut machine = machine(&[FOREVER]);
        square_wave(&mut machine);
        write_words(&mut machine, 0x3100, &[word; 4]);
        play(&mut machine, 1, 1000, 64);
        play(&mut machine, 0, 1000, 64);
        write_long(&mut machine, CUSTOM + 0x0a0, 0x3100);
        set(&mut machine, &[(0x09e, adkcon)]);
        let sound = record(&mut machine, 30);
        assert!(peak(&sound[0]) < 0.001, "the first channel is silent");
        (peak(&sound[1]), frequency(&sound[1]))
    };
    let (full, pitch) = run(0x8001, 64);
    let (half, _) = run(0x8001, 32);
    assert!((half / full - 0.5).abs() < 0.01);
    let (_, high) = run(0x8010, 500);
    assert!((high / pitch - 2.0).abs() < 0.05, "{high} {pitch}");
}

/// Values from the table in the Hardware Reference Manual: right is bit 1, left
/// bit 9, down bits 1 xor 0, up bits 9 xor 8.
#[test]
fn joystick_in_port_2() {
    let mut machine = machine(&[FOREVER]);
    for value in 0..32u8 {
        let on = |bit: u8| value >> bit & 1 != 0;
        let (up, down, left, right, fire) = (on(0), on(1), on(2), on(3), on(4));
        machine.hardware.set_joystick(Joystick {
            up,
            down,
            left,
            right,
            fire,
        });
        let data = read(&mut machine, CUSTOM + 0x00c);
        let bit = |n: u16| data >> n & 1 != 0;
        assert_eq!((bit(1), bit(9)), (right, left));
        assert_eq!((bit(1) ^ bit(0), bit(9) ^ bit(8)), (down, up));
        assert_eq!(read(&mut machine, 0xbf_e000) & 0x80 == 0, fire);
        assert_eq!(read(&mut machine, CUSTOM + 0x00a), 0, "the mouse port is separate");
    }
}

/// AmigaDOS would otherwise go on with the directory of the old disk. That
/// crashed The Settlers.
#[test]
fn drive_is_empty_while_disks_are_changed() {
    let disk = |fill: u8| Disk::from_adf(&vec![fill; ADF_SIZE]).unwrap();
    let mut machine = machine(&[FOREVER]);
    machine.hardware.insert_disk(0, Some(disk(1)));
    machine.hardware.change_disk(0, disk(2));
    for _ in 0..149 {
        assert!(machine.hardware.disk(0).is_none());
        machine.run_frame();
    }
    machine.run_frame();
    assert_eq!(machine.hardware.disk(0).unwrap().adf()[0], 2);
    machine.hardware.change_disk(0, disk(3));
    machine.hardware.insert_disk(0, None);
    for _ in 0..200 {
        machine.run_frame();
    }
    assert!(machine.hardware.disk(0).is_none(), "ejecting also cancels the change");
}

/// Shows six planes on every line, each with one 16-bit pattern all over.
/// Returns eight low resolution pixels from the left edge of the window, plus
/// the CLXDAT register. Colour n of the palette is `palette(n)`.
fn planes(
    patterns: [u16; 6],
    palette: impl Fn(u16) -> u16,
    registers: &[(u32, u16)],
    sprites: &[(u32, u16)],
) -> (Vec<u16>, u16) {
    let mut machine = machine(&[FOREVER]);
    let mut list = Vec::new();
    for (plane, pattern) in patterns.into_iter().enumerate() {
        let address = 0x4000 + plane as u32 * 0x100;
        write_words(&mut machine, address, &[pattern; 40]);
        list.extend([0x00e0 + plane as u16 * 4, 0, 0x00e2 + plane as u16 * 4, address as u16]);
    }
    list.extend([0xffff, 0xfffe]);
    write_words(&mut machine, 0x2000, &list);
    write_long(&mut machine, CUSTOM + COP1LC, 0x2000);
    for color in 0..32 {
        set(&mut machine, &[(COLOR00 + color * 2, palette(color as u16))]);
    }
    // Every line shows the same words again.
    set(&mut machine, &[(0x108, -40i16 as u16), (0x10a, -40i16 as u16)]);
    set(
        &mut machine,
        &[(0x08e, 0x2c81), (0x090, 0x2cc1), (0x092, 0x38), (0x094, 0xd0)],
    );
    set(&mut machine, registers);
    set(&mut machine, &[(COPJMP1, 0), (DMACON, 0x8380)]);
    set(&mut machine, sprites);
    machine.run_frame();
    machine.run_frame();
    read(&mut machine, CUSTOM + 0x00e);
    machine.run_frame();
    machine.run_frame();
    let start = 100 * FRAME_WIDTH + 0x81 * 2 - FRAME_START;
    let line = &machine.hardware.frame()[start..];
    let pixels = (0..8).map(|x| line[x * 2]).collect();
    (pixels, read(&mut machine, CUSTOM + 0x00e))
}

#[test]
fn extra_half_brite_halves_the_colors() {
    // Pixels: 1, 1 at half brightness, 3 at half brightness, 0 at half.
    let patterns = [0xe000, 0x2000, 0, 0, 0, 0x7000];
    let (pixels, _) = planes(
        patterns,
        |n| [0x222, 0xf84, 0, 0x135][n as usize & 3],
        &[(0x100, 0x6000)],
        &[],
    );
    assert_eq!(pixels[..4], [0xf84, 0x742, 0x012, 0x111]);
}

#[test]
fn hold_and_modify() {
    // Planes 6 and 5 say what the four other planes are for:
    // 00 colour 5, 01 blue = 9, 10 red = 12, 11 green = 3, 01 blue = 0.
    let values = [0b00_0101, 0b01_1001, 0b10_1100, 0b11_0011, 0b01_0000, 0, 0, 0];
    let patterns = std::array::from_fn(|plane| {
        values
            .iter()
            .enumerate()
            .map(|(x, value)| (value >> plane & 1) << (15 - x))
            .sum()
    });
    let palette = |n| if n == 5 { 0x678 } else { 0x111 * n };
    let (pixels, _) = planes(patterns, palette, &[(0x100, 0x6800)], &[]);
    assert_eq!(pixels[..6], [0x678, 0x679, 0xc79, 0xc39, 0xc30, 0]);
}

#[test]
fn two_playfields() {
    // The first playfield (planes 1, 3, 5) has colours 5, 5, 0, 0 and the
    // second (planes 2, 4, 6) 0, 3, 3, 0.
    let patterns = [0xc000, 0x6000, 0, 0x6000, 0xc000, 0];
    let show = |bplcon2| planes(patterns, |n| n, &[(0x100, 0x6400), (0x104, bplcon2)], &[]).0[..4].to_vec();
    assert_eq!(show(0), [5, 5, 11, 0]);
    assert_eq!(show(0x40), [5, 11, 11, 0], "the second in front");
}

/// Sprites that the CPU puts on every line: 0 in the first four pixels, and 2
/// in the third and fourth.
const TWO_SPRITES: [(u32, u16); 6] = [
    (0x140, 0x0040),
    (0x142, 0x0000),
    (0x144, 0xf000),
    (0x150, 0x0041),
    (0x152, 0x0000),
    (0x154, 0xc000),
];

#[test]
fn collisions() {
    // Playfield 1 in pixels 4 to 7, playfield 2 in pixels 6 and 7.
    let run = |clxcon, plane1, plane2| {
        let patterns = [plane1, plane2, 0, 0, 0, 0];
        planes(patterns, |n| n, &[(0x100, 0x2000), (0x098, clxcon)], &TWO_SPRITES).1
    };
    const BOTH: u16 = 0x00c3;
    assert_eq!(run(BOTH, 0x0f00, 0x0300), 0x8001 | 0x200, "playfields, and the sprites");
    assert_eq!(
        run(BOTH, 0x0f0f, 0x3000),
        0x8000 | 0x200 | 0x20 | 0x40,
        "sprites on playfield 2"
    );
    assert_eq!(
        run(BOTH, 0x8000, 0x0100),
        0x8000 | 0x200 | 0x02,
        "sprite 0 on playfield 1"
    );
    // Planes that are not enabled count as a hit.
    assert_eq!(run(0, 0, 0), 0x8000 | 0x200 | 0x66 | 1);
}

/// The window ends beyond the last count of the line, so the picture goes on
/// where the counter has started again. The Settlers has its frame there.
#[test]
fn picture_continues_at_the_end_of_the_line() {
    let mut machine = machine(&[FOREVER]);
    // Sprite 0 at pixel 448, 16 wide.
    set(&mut machine, &[(0x08e, 0x2c81), (0x090, 0x2cd1), (0x1a2, 0xfff)]);
    set(&mut machine, &[(0x140, 0x00e0), (0x142, 0), (0x144, 0xffff)]);
    // Sprites need bitplanes, here from empty memory.
    set(
        &mut machine,
        &[(0x100, 0x1200), (0x092, 0x38), (0x094, 0xd0), (0x0e0, 1)],
    );
    set(&mut machine, &[(DMACON, 0x8300)]);
    machine.run_frame();
    machine.run_frame();
    let frame = machine.hardware.frame();
    for y in [44, 100, 299] {
        let line = &frame[y * FRAME_WIDTH..][..FRAME_WIDTH];
        let lit: Vec<usize> = (0..FRAME_WIDTH).filter(|&x| line[x] != 0).collect();
        assert_eq!((lit.len(), lit[0]), (32, 449 * 2 - FRAME_START), "line {y}");
    }
}

/// Runs a Copper list and returns where the background colour changes on line
/// $64 and the one after, in low resolution pixels of the beam counter.
fn color_changes(registers: &[(u32, u16)], list: &[u16]) -> [Vec<(usize, u16)>; 2] {
    let mut machine = machine(&[FOREVER]);
    set(&mut machine, registers);
    write_words(&mut machine, 0x2000, list);
    write_words(&mut machine, 0x2100, &[0x0180, 0x00f0, 0xffff, 0xfffe]);
    write_long(&mut machine, CUSTOM + COP1LC, 0x2000);
    write_long(&mut machine, CUSTOM + 0x084, 0x2100);
    // Copper and Blitter, which has priority.
    set(&mut machine, &[(COPJMP1, 0), (0x02e, 2), (DMACON, 0x86c0)]);
    machine.run_frame();
    machine.run_frame();
    [0x64, 0x65].map(|y| {
        let line = &machine.hardware.frame()[y * FRAME_WIDTH..][..FRAME_WIDTH];
        (1..FRAME_WIDTH)
            .filter(|&x| line[x] != line[x - 1])
            .map(|x| ((x + FRAME_START) / 2, line[x]))
            .collect()
    })
}

// The positions in these tests come from the reference pictures of vAmigaTS.

#[test]
fn copper_wait_skip_and_jump_take_their_time() {
    // The read of the second word is at slot $42.
    let list = [0x6441, 0xfffe, 0x0180, 0x0f00];
    let run = |rest: &[u16]| color_changes(&[], &[&list, rest, &[0xffff, 0xfffe]].concat())[0].clone();
    assert_eq!(run(&[0x0180, 0x0ff0]), [(132, 0xf00), (140, 0xff0)]);
    let skip_later_line = [0x7001, 0xffff, 0x0180, 0x0ff0];
    assert_eq!(run(&skip_later_line), [(132, 0xf00), (156, 0xff0)]);
    // A jump: the write itself, two lost slots, and the first instruction.
    assert_eq!(run(&[0x008a, 0]), [(132, 0xf00), (156, 0x0f0)]);
}

/// SKIP compares the beam while the next instruction is read, two slots ahead.
#[test]
fn copper_skip_compares_late() {
    let skips = |position: u16| {
        let list = [
            0x0180, 0, 0x6441, 0xfffe, 0x0180, 0x0f00, position, 0xffff, 0x0180, 0x0ff0, 0xffff, 0xfffe,
        ];
        color_changes(&[], &list)[0].len() == 1
    };
    assert!(skips(0x644f));
    assert!(!skips(0x6451));
    // The same at the start of a picture, where the list starts in slot 2.
    let skips = |position: u16| {
        let list = [
            position, 0xffff, 0x0180, 0x0ff0, 0x6441, 0xfffe, 0x0180, 0, 0xffff, 0xfffe,
        ];
        color_changes(&[], &list)[0].is_empty()
    };
    assert!(skips(0x000d));
    assert!(!skips(0x000f));
}

/// The Copper sees the new line two clocks late, and WAIT can use slot $e2
/// although it belongs to the refresh.
#[test]
fn copper_waits_across_the_end_of_a_line() {
    let start = |first: u16, second: u16| {
        let wait = [0x0180, 0, first, 0xfffe, second, 0xfffe];
        // Empty moves until the visible part of the line.
        let list = [&wait[..], &[0x01fe, 0].repeat(12), &[0x0180, 0x0f00, 0xffff, 0xfffe]].concat();
        color_changes(&[], &list)[1][0].0
    };
    let early = start(0x64db, 0x6401);
    assert_eq!(start(0x64db, 0x64db), early + 4);
    assert_eq!(start(0x64dd, 0x64dd), early + 4);
    assert_eq!(start(0x64df, 0x64df), early + 8);
}

/// The CPU can still change the address of the list while Copper DMA is off.
#[test]
fn copper_reads_the_list_address_when_it_jumps() {
    let mut machine = machine(&[FOREVER]);
    write_words(&mut machine, 0x2000, &[0x0180, 0x0f00, 0xffff, 0xfffe]);
    write_words(&mut machine, 0x3000, &[0x0180, 0x00f0, 0xffff, 0xfffe]);
    set(
        &mut machine,
        &[(0x096, 0x0080), (0x080, 0), (0x082, 0x2000), (0x088, 0)],
    );
    set(&mut machine, &[(0x082, 0x3000), (0x096, 0x8280)]);
    machine.run_frame();
    assert_eq!(line_colors(&machine)[200], 0x0f0);
}

/// A read that would use slot $e0 uses the one after it.
#[test]
fn copper_never_gets_slot_e0() {
    let list = [
        0x64db, 0xfffe, 0x0180, 0x0f00, 0x0180, 0x00f0, 0x0180, 0, 0xffff, 0xfffe,
    ];
    let [line, _] = color_changes(&[], &list);
    assert_eq!(line[..2], [(440, 0xf00), (450, 0x0f0)]);
}

/// Low resolution pixels from the start of a blit until the Copper sees its end.
fn blit_pixels(con0: u16, con1: u16, size: u16) -> usize {
    let registers = [(0x040, con0), (0x042, con1), (0x044, 0xffff), (0x046, 0xffff)];
    let pointers = [0x048, 0x04c, 0x050, 0x054].map(|register| (register, 1));
    let list = [
        0x6441, 0xfffe, 0x0180, 0x0f00, 0x0058, size, 0x0001, 0x7ffe, 0x0180, 0, 0xffff, 0xfffe,
    ];
    let [line, _] = color_changes(&[&registers[..], &pointers[..]].concat(), &list);
    assert_eq!((line.len(), line[0].0), (2, 132));
    line[1].0 - line[0].0
}

#[test]
fn blits_take_as_long_as_on_the_real_chip() {
    let copy_sizes = [2 << 6 | 2, 3 << 6 | 3, 5 << 6 | 2, 11 << 6 | 1, 6 << 6 | 2, 13 << 6 | 1];
    let line_sizes = [1, 2, 3, 4, 5, 6].map(|height| height << 6 | 2);
    let check = |con0, con1, sizes: [u16; 6], expected: [usize; 6]| {
        assert_eq!(
            sizes.map(|size| blit_pixels(con0, con1, size)),
            expected,
            "{con0:x} {con1:x}"
        );
    };
    check(0x00ca, 0, copy_sizes, [48, 68, 72, 76, 80, 84]);
    check(0x03ca, 0, copy_sizes, [56, 84, 92, 96, 104, 108]);
    check(0x0fca, 0, copy_sizes, [64, 104, 112, 120, 128, 136]);
    // Fill mode.
    check(0x09ca, 0x10, copy_sizes, [56, 84, 92, 96, 104, 108]);
    // Lines, without and with channel B.
    check(0x0bca, 1, line_sizes, [40, 48, 56, 64, 72, 80]);
    check(0x07ca, 1, line_sizes, [44, 56, 68, 80, 92, 104]);
}

/// The first clock after the start of a small blit at which a register, read by
/// a program, has a bit in the wanted state.
fn clock_after_blit(register: u32, bit: u16, wanted: bool) -> u64 {
    let read_after = |clocks: u32| {
        let mut machine = machine(&[FOREVER]);
        set(&mut machine, &[(DMACON, 0x8640), (0x040, 0x0fca), (0x058, 4 << 6 | 4)]);
        let start = machine.hardware.clock();
        machine.hardware.idle(2 * clocks);
        let value = read(&mut machine, CUSTOM + register);
        (machine.hardware.clock() - start, value & bit != 0)
    };
    let states = (0..200u32).map(read_after);
    states
        .filter(|&(_, state)| state == wanted)
        .map(|(clock, _)| clock)
        .min()
        .unwrap()
}

#[test]
fn blitter_interrupts_two_clocks_after_its_end() {
    let end = clock_after_blit(DMACONR, 0x4000, false);
    assert_eq!(clock_after_blit(INTREQR, 0x40, true), end + 2);
}

#[test]
fn channels_can_change_during_a_blit() {
    for clocks in 0..24 {
        let mut machine = machine(&[FOREVER]);
        set(&mut machine, &[(DMACON, 0x8240), (0x040, 0x0fca), (0x058, 4 << 6 | 4)]);
        machine.hardware.idle(2 * clocks);
        set(&mut machine, &[(0x040, 0x00ca)]);
        wait_for_blitter(&mut machine);
    }
}

#[test]
fn interlace_alternates_long_and_short_frames() {
    let mut machine = machine(&[FOREVER]);
    let mut next = || {
        machine.run_frame();
        machine.hardware.frame_is_long()
    };
    assert!(next() && next());
    set(&mut machine, &[(0x100, 0x0204)]);
    let mut next = || {
        machine.run_frame();
        machine.hardware.frame_is_long()
    };
    let frames = [next(), next(), next(), next()];
    assert_eq!(frames, [true, false, true, false]);
}

/// A loop of two colours and a jump takes 16 clocks: 12 for the three moves and
/// 4 for the jump, in every line and across the end of a line.
#[test]
fn copper_loop_keeps_its_rhythm() {
    let mut machine = machine(&[FOREVER]);
    write_words(&mut machine, 0x2000, &[0x4001, 0xfffe, 0x008a, 0]);
    write_words(&mut machine, 0x2100, &[0x0180, 0x0ff0, 0x0180, 0x0f00, 0x008a, 0]);
    write_long(&mut machine, CUSTOM + COP1LC, 0x2000);
    write_long(&mut machine, CUSTOM + 0x084, 0x2100);
    set(&mut machine, &[(COPJMP1, 0), (DMACON, 0x8280)]);
    machine.run_frame();
    machine.run_frame();
    let lines: Vec<_> = machine.hardware.frame().chunks(FRAME_WIDTH).collect();
    for line in &lines[0x42..0x60] {
        let starts: Vec<_> = (1..FRAME_WIDTH)
            .filter(|&x| line[x] == 0xff0 && line[x - 1] == 0xf00)
            .collect();
        let regular = starts.windows(2).filter(|pair| pair[1] - pair[0] == 64);
        // At most one step is longer, where the line ends.
        assert!(starts.len() >= 10 && regular.count() + 2 >= starts.len(), "{starts:?}");
    }
}

/// The top and bottom of the display window only control DMA. Bitplane data that
/// the Copper writes shows on every line.
#[test]
fn written_bitplane_data_shows_below_the_window() {
    let mut machine = machine(&[FOREVER]);
    write_words(&mut machine, 0x2000, &[0x8081, 0xfffe, 0x0110, 0xffff, 0xffff, 0xfffe]);
    write_long(&mut machine, CUSTOM + COP1LC, 0x2000);
    set(&mut machine, &[(0x08e, 0x2c81), (0x090, 0x80c1)]);
    set(
        &mut machine,
        &[(0x100, 0x1200), (0x182, 0xfff), (0x092, 0x38), (0x094, 0xd0)],
    );
    set(&mut machine, &[(0x0e0, 1), (COPJMP1, 0), (DMACON, 0x8380)]);
    machine.run_frame();
    machine.run_frame();
    let lines: Vec<_> = machine.hardware.frame().chunks(FRAME_WIDTH).collect();
    let lit = |line: usize| lines[line].iter().filter(|&&color| color == 0xfff).count();
    assert_eq!((lit(0x7f), lit(0x80), lit(0x81)), (0, 32, 0));
}

#[test]
fn a_saved_state_goes_on_in_the_same_way() {
    // Counts in chip RAM, and shows the count as the background colour.
    let program = [0x5279, 0x0000, 0x2000, 0x33f9, 0x0000, 0x2000, 0x00df, 0xf180, 0x60ee];
    let mut original = machine(&program);
    original.hardware.insert_disk(0, Some(Disk::formatted("Test")));
    original.key(0x20, true);
    for _ in 0..1000 {
        original.step();
    }
    let state = original.save_state();
    let mut copy = machine(&program);
    copy.load_state(&state).unwrap();
    assert!(copy.save_state() == state);
    for _ in 0..3 {
        original.run_frame();
        copy.run_frame();
    }
    assert!(copy.hardware.frame() == original.hardware.frame());
    assert!(copy.save_state() == original.save_state());
    assert!(copy.save_state() != state);
}

/// Reads from DF1 while DF0 is not selected, and saves in the middle of it.
#[test]
fn second_drive_reads_and_is_saved() {
    let mut machine = machine(&[FOREVER]);
    let before = machine.save_state();
    assert!(machine.hardware.insert_disk(1, Some(Disk::formatted("None"))).is_none());
    assert!(machine.hardware.disk(1).is_none(), "not connected");
    machine.hardware.connect_second_drive();
    machine.hardware.insert_disk(1, Some(Disk::formatted("Second")));
    // The levels first: outputs that are still low select every drive.
    write_byte(&mut machine, 0xbf_d100, 0x7f);
    write_byte(&mut machine, 0xbf_d300, 0xff);
    write_byte(&mut machine, 0xbf_d100, 0x6f);
    assert!(machine.hardware.drive_led(1) && !machine.hardware.drive_led(0));
    set(&mut machine, &[(DMACON, 0x8210), (0x09e, 0x9500), (0x07e, 0x4489)]);
    write_long(&mut machine, CUSTOM + 0x020, 0x5000);
    set(&mut machine, &[(0x024, 0x8064), (0x024, 0x8064)]);

    let state = machine.save_state();
    assert_eq!(machine.load_state(&state[8..]), Err(StateError::NotAState));
    assert_eq!(machine.load_state(&state[state.len() - 16..]), Err(StateError::Damaged));
    let mut damaged = state.clone();
    damaged[state.len() - 100] ^= 1;
    assert_eq!(machine.load_state(&damaged), Err(StateError::Damaged));
    machine.load_state(&before).unwrap();
    assert!(!machine.hardware.has_second_drive() && machine.save_state() == before);
    machine.load_state(&state).unwrap();
    assert!(machine.save_state() == state);

    for _ in 0..3 {
        machine.run_frame();
    }
    assert_eq!(machine.hardware.peek(0x5000), 0x4489);
    assert_eq!(machine.hardware.peek(0x5002) & 0x5555, 0x5500);
}

#[test]
fn unusable_states_change_nothing() {
    let mut target = machine(&[FOREVER]);
    let state = target.save_state();
    target.run_frame();
    let before = target.save_state();
    let mut damaged = state.clone();
    damaged[5000] ^= 1;
    let other = machine(&[0x4e71, FOREVER]).save_state();
    for (state, error) in [
        (&b"Something else"[..], StateError::NotAState),
        (&damaged, StateError::Damaged),
        (&state[..state.len() - 1], StateError::Damaged),
        (&other, StateError::OtherRom),
    ] {
        assert_eq!(target.load_state(state), Err(error));
    }
    assert!(target.save_state() == before);
    assert_eq!(target.load_state(&state), Ok(()));
}
