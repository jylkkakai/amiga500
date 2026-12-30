//! Boots the real Kickstart 1.3. The ROM is copyrighted and not part of this
//! repository; put your own at `roms/kick13.rom`. Skipped without it.

use std::path::Path;

use amiga_core::{Disk, Machine, ADF_SIZE, FRAME_WIDTH};

fn boot(disk: Option<Vec<u8>>, frames: u32) -> Option<Machine> {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../roms/kick13.rom");
    let Ok(rom) = std::fs::read(&path) else {
        eprintln!("SKIPPED: no Kickstart ROM at {}", path.display());
        return None;
    };
    let mut machine = Machine::new(&rom).unwrap();
    machine
        .hardware
        .insert_disk(0, disk.map(|adf| Disk::from_adf(&adf).unwrap()));
    for _ in 0..frames {
        machine.run_frame();
    }
    Some(machine)
}

/// The "insert Workbench disk" picture. It looks right, but has not yet been
/// compared with a real Amiga or another emulator.
const INSERT_DISK: u64 = 0x7c54_3a67_f17f_ac01;

/// An AmigaDOS window with "Unknown command echo", and the same window moved
/// down. Checked by eye.
const TYPED: u64 = 0x5739_3bdf_1166_1d09;
const DRAGGED: u64 = 0x0843_7f57_e2c6_7791;

/// The desktop of Workbench 1.3 (34.20), and the Clock program running on it.
/// Checked by eye.
const WORKBENCH: u64 = 0xa993_28ab_4830_71e5;
const CLOCK: u64 = 0xdd1c_6b81_f2fe_6519;

/// 64-bit FNV-1a.
fn hash(frame: &[u16]) -> u64 {
    frame
        .iter()
        .flat_map(|color| color.to_be_bytes())
        .fold(0xcbf2_9ce4_8422_2325, |hash, byte| {
            (hash ^ byte as u64).wrapping_mul(0x100_0000_01b3)
        })
}

#[test]
fn shows_the_insert_disk_screen() {
    let Some(mut machine) = boot(None, 400) else { return };
    let frame = machine.hardware.frame();
    assert_eq!(frame[150 * FRAME_WIDTH + 0x90 * 2], 0xfff, "white background");
    assert_eq!(hash(frame), INSERT_DISK, "the picture has changed");
    assert!(machine.hardware.power_led());
    for _ in 0..200 {
        machine.run_frame();
    }
    assert_eq!(
        hash(machine.hardware.frame()),
        INSERT_DISK,
        "the picture should stay the same"
    );
}

fn put_words(adf: &mut [u8], offset: usize, words: &[u16]) {
    for (i, word) in words.iter().enumerate() {
        adf[offset + i * 2..offset + i * 2 + 2].copy_from_slice(&word.to_be_bytes());
    }
}

fn put_long(adf: &mut [u8], offset: usize, value: u32) {
    adf[offset..offset + 4].copy_from_slice(&value.to_be_bytes());
}

fn longs(block: &[u8]) -> impl Iterator<Item = u32> + '_ {
    block
        .chunks(4)
        .map(|bytes| u32::from_be_bytes(bytes.try_into().unwrap()))
}

/// Adds a boot block with the given code. Kickstart checks its checksum.
fn make_bootable(adf: &mut [u8], code: &[u16]) {
    adf[..4].copy_from_slice(b"DOS\0");
    put_long(adf, 8, 880);
    put_words(adf, 12, code);
    let sum = longs(&adf[..1024]).fold(0u32, |sum, long| {
        let (sum, carry) = sum.overflowing_add(long);
        sum + carry as u32
    });
    put_long(adf, 4, !sum);
}

/// The boot code uses Kickstart's own trackdisk.device, so this checks the MFM
/// code, the sync word, disk DMA, stepping and writing against original
/// software.
#[test]
fn trackdisk_reads_and_writes() {
    const FROM: usize = 0x6de00; // crosses from track 79 to 80
    const TO: usize = 0x15e00;
    let mut adf: Vec<u8> = (0..ADF_SIZE).map(|i| (i * 31 + i / 512) as u8).collect();
    adf[..1024].fill(0);
    #[rustfmt::skip]
    let code = [
        0x2849, // movea.l a1,a4, the request that was used for booting
        0x397c, 2, 28, // read
        0x297c, 0, 1024, 36, // length
        0x297c, 5, 0, 40, // to $50000
        0x297c, 6, 0xde00, 44, // from
        0x224c, 0x4eae, 0xfe38, // DoIO
        0x23c0, 7, 0, // move.l d0,$70000
        0x397c, 3, 28, // write
        0x297c, 1, 0x5e00, 44, // to
        0x224c, 0x4eae, 0xfe38, 0x23c0, 7, 4,
        0x397c, 4, 28, // update
        0x224c, 0x4eae, 0xfe38, 0x23c0, 7, 8,
        0x397c, 9, 28, 0x42ac, 36, // motor off
        0x224c, 0x4eae, 0xfe38,
        0x33fc, 0x600d, 7, 12, // move.w #$600d,$7000c
        0x60fe,
    ];
    make_bootable(&mut adf, &code);
    let Some(mut machine) = boot(Some(adf.clone()), 0) else {
        return;
    };
    let done = (0..1500).position(|_| {
        machine.run_frame();
        machine.hardware.peek(0x7000c) == 0x600d
    });
    assert!(done.is_some(), "the boot code did not finish: {}", machine.trace_line());
    for (addr, step) in [(0x70000, "read"), (0x70004, "write"), (0x70008, "update")] {
        assert_eq!(
            (machine.hardware.peek(addr), machine.hardware.peek(addr + 2)),
            (0, 0),
            "{step} failed"
        );
    }
    for i in 0..512 {
        let expected = u16::from_be_bytes([adf[FROM + i * 2], adf[FROM + i * 2 + 1]]);
        assert_eq!(machine.hardware.peek(0x50000 + i as u32 * 2), expected);
    }
    adf.copy_within(FROM..FROM + 1024, TO);
    assert!(
        machine.hardware.disk(0).unwrap().adf() == adf,
        "only the copied sectors may change"
    );
    assert!(machine.hardware.disk_mut(0).unwrap().take_changed());
    assert!(!machine.hardware.drive_led(0));
}

/// An empty disk with the original AmigaDOS file system, from its published
/// description.
fn empty_dos_disk() -> Vec<u8> {
    let mut adf = vec![0; ADF_SIZE];
    #[rustfmt::skip]
    let code = [
        0x43fa, 24, // lea name(pc),a1
        0x4eae, 0xffa0, // FindResident
        0x4a80, // tst.l d0
        0x670a, // beq failed
        0x2040, // movea.l d0,a0
        0x2068, 22, // movea.l RT_INIT(a0),a0
        0x7000, 0x4e75, // success
        0x70ff, 0x4e75, // failed
        0x646f, 0x732e, 0x6c69, 0x6272, 0x6172, 0x7900, // "dos.library"
    ];
    make_bootable(&mut adf, &code);

    let negative_sum = |block: &[u8]| longs(block).fold(0u32, |sum, long| sum.wrapping_sub(long));
    let root = 880 * 512;
    // Type, hash table size, bitmap valid, bitmap block, name, second type.
    for (offset, value) in [(0, 2), (12, 72), (312, !0), (316, 881), (508, 1)] {
        put_long(&mut adf, root + offset, value);
    }
    adf[root + 432..root + 437].copy_from_slice(b"\x04Test");
    let sum = negative_sum(&adf[root..root + 512]);
    put_long(&mut adf, root + 20, sum);

    let bitmap = root + 512;
    let mut free = [0u32; 55];
    for block in (2..1760).filter(|block| ![880, 881].contains(block)) {
        free[(block - 2) / 32] |= 1 << ((block - 2) % 32);
    }
    for (i, long) in free.into_iter().enumerate() {
        put_long(&mut adf, bitmap + 4 + i * 4, long);
    }
    let sum = negative_sum(&adf[bitmap..bitmap + 512]);
    put_long(&mut adf, bitmap, sum);
    adf
}

fn run_frames(machine: &mut Machine, count: u32) {
    for _ in 0..count {
        machine.run_frame();
    }
}

/// Types a command into AmigaDOS and drags its window down with the mouse. This
/// uses the file system, console, keyboard and Intuition of Kickstart.
#[test]
fn amigados_takes_keyboard_and_mouse() {
    let Some(mut machine) = boot(Some(empty_dos_disk()), 900) else {
        return;
    };
    // "echo hello" and Return.
    for key in [0x12, 0x33, 0x25, 0x18, 0x40, 0x25, 0x12, 0x28, 0x28, 0x18, 0x44] {
        machine.key(key, true);
        run_frames(&mut machine, 4);
        machine.key(key, false);
        run_frames(&mut machine, 4);
    }
    run_frames(&mut machine, 200);
    assert_eq!(
        hash(machine.hardware.frame()),
        TYPED,
        "the text or the pointer has changed"
    );

    machine.hardware.move_mouse(150, 4);
    run_frames(&mut machine, 20);
    machine.hardware.set_mouse_buttons(true, false);
    run_frames(&mut machine, 10);
    machine.hardware.move_mouse(0, 50);
    run_frames(&mut machine, 20);
    machine.hardware.set_mouse_buttons(false, false);
    run_frames(&mut machine, 50);
    assert_eq!(
        hash(machine.hardware.frame()),
        DRAGGED,
        "the window has not moved as before"
    );
}

fn move_mouse(machine: &mut Machine, x: i32, y: i32) {
    machine.hardware.move_mouse(x, y);
    run_frames(machine, 25);
}

fn double_click(machine: &mut Machine) {
    for _ in 0..2 {
        machine.hardware.set_mouse_buttons(true, false);
        run_frames(machine, 4);
        machine.hardware.set_mouse_buttons(false, false);
        run_frames(machine, 5);
    }
}

/// The type of DF1 that `disk.resource` found: 0 for an ordinary drive.
fn type_of_df1(machine: &Machine) -> u32 {
    let word = |addr| u32::from(machine.hardware.peek(addr));
    let long = |addr| word(addr) << 16 | word(addr + 2);
    // The list of resources in ExecBase.
    let mut resource = long(long(4) + 336);
    // "disk", at an even address or not.
    while ![0x6469_736b, 0x0064_6973].contains(&long(long(resource + 10) & !1)) {
        resource = long(resource);
        assert_ne!(resource, 0, "there is no disk.resource");
    }
    long(resource + 48 + 4)
}

#[test]
fn finds_the_second_drive_after_a_reset() {
    let Some(mut machine) = boot(None, 300) else { return };
    assert_eq!(type_of_df1(&machine), 0xffff_ffff, "no drive");
    machine.hardware.connect_second_drive();
    machine.reset();
    run_frames(&mut machine, 300);
    assert_eq!(type_of_df1(&machine), 0);
}

/// Needs the original disk, version 34.20, as
/// `disks/Workbench 1.3/workbench13.adf`.
#[test]
fn workbench_starts_a_program() {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../disks/Workbench 1.3/workbench13.adf");
    let Ok(adf) = std::fs::read(&path) else {
        eprintln!("SKIPPED: no Workbench disk at {}", path.display());
        return;
    };
    let Some(mut machine) = boot(Some(adf), 3400) else {
        return;
    };
    assert_eq!(hash(machine.hardware.frame()), WORKBENCH, "the desktop has changed");
    // The disk, then the Utilities drawer, then the clock.
    move_mouse(&mut machine, 300, 60);
    for (x, y, frames) in [(290, 40, 900), (-522, 68, 900), (190, 55, 1200)] {
        move_mouse(&mut machine, x, y);
        double_click(&mut machine);
        run_frames(&mut machine, frames);
    }
    assert_eq!(hash(machine.hardware.frame()), CLOCK, "the clock has changed");
}
