//! Boots the real Kickstart 1.3. The ROM is copyrighted and not part of this
//! repository; put your own at `roms/kick13.rom`. Skipped without it.

use std::path::Path;

use amiga_core::{Machine, FRAME_WIDTH};

fn boot(frames: u32) -> Option<Machine> {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../roms/kick13.rom");
    let Ok(rom) = std::fs::read(&path) else {
        eprintln!("SKIPPED: no Kickstart ROM at {}", path.display());
        return None;
    };
    let mut machine = Machine::new(&rom).unwrap();
    for _ in 0..frames {
        machine.run_frame();
    }
    Some(machine)
}

/// The "insert Workbench disk" picture. It looks right, but has not yet been
/// compared with a real Amiga or another emulator.
const INSERT_DISK: u64 = 0xa096_e7a2_6097_6491;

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
    let Some(mut machine) = boot(400) else { return };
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
