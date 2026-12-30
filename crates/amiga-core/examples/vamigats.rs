//! Runs the vAmigaTS test disks and compares each picture with the reference.
//!
//!     cargo run --release --example vamigats -- [options] [part of a path]
//!
//! Needs `roms/kick13.rom` and the files from `scripts/fetch-vamigats.sh`. The
//! references are made by the vAmiga emulator, whose author checks them against
//! photos of real Amigas.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Mutex;

use amiga_core::{Disk, Machine, FRAME_WIDTH};

const USAGE: &str = "\
usage: vamigats [options] [part of a path]

  --dump DIR   save the pictures of failing tests: ours, reference, difference
  --list       print every test, not only the totals
  --ecs        run the tests that only have a reference made with the ECS chips,
               which mostly behave the same";

/// Scripts with these words need a computer or input that we do not have.
const OTHER_SETUPS: [&str; 9] = [
    "NTSC",
    "A1200",
    "SLOW_RAM",
    "joystick",
    "keyboard",
    "connect",
    "cpu set",
    "amiga reset",
    "mouse2",
];

/// Size of the reference pictures, and where they are in our frame.
const WIDTH: usize = 716;
const HEIGHT: usize = 285;
const LEFT: usize = 124;
const TOP: usize = 26;
/// The left edge as the scripts count it.
const CUTOUT_LEFT: usize = 196;

const BOOT_FRAMES: u32 = 160;

struct Test {
    name: String,
    disk: PathBuf,
    reference: Vec<u16>,
    /// The reference shows the levels 1 and 2 as black.
    dark_levels_lost: bool,
    /// The part of the screen that the reference shows.
    shown: Area,
    frames: u32,
    right_button: bool,
}

/// The references have eight bits per colour, by two different formulas. The
/// older one makes the levels 1 and 2 as black as 0.
fn level(value: u8, old: bool) -> u16 {
    const NEW: [u8; 16] = [0, 16, 32, 48, 64, 80, 96, 112, 128, 144, 160, 176, 192, 208, 224, 240];
    // 21 is half of level 5, which the chip rounds down to level 2.
    let value = if old && value == 21 { 0 } else { value };
    const OLD: [u8; 16] = [0, 0, 0, 28, 43, 56, 72, 89, 106, 123, 141, 160, 178, 197, 216, 236];
    let table = if old { OLD } else { NEW };
    (0..16).min_by_key(|&n| table[n as usize].abs_diff(value)).unwrap()
}

/// Returns the colours, and whether they lack the levels 1 and 2.
fn read_reference(path: &Path) -> (Vec<u16>, bool) {
    let raw = std::fs::read(path).unwrap();
    let old = raw
        .iter()
        .any(|value| [236, 216, 197, 141, 123, 89, 72].contains(value));
    let colors = raw
        .chunks(3)
        .map(|rgb| rgb.iter().fold(0, |color, &value| color << 4 | level(value, old)))
        .collect();
    (colors, old)
}

/// Edges in the picture: left, top, right, bottom.
type Area = [usize; 4];

/// Some scripts only save a part of the screen. The rest of the reference is
/// filled with a chequered pattern.
fn shown_area(script: &str) -> Area {
    let mut area = [0, 0, WIDTH, HEIGHT];
    let cutout = script
        .lines()
        .find_map(|line| line.strip_prefix("screenshot set cutout "));
    for (part, edge) in cutout.unwrap_or_default().split_whitespace().zip(0..) {
        let position: usize = part.split_once('=').unwrap().1.parse().unwrap();
        area[edge] = position - [CUTOUT_LEFT, TOP][edge % 2];
    }
    area
}

fn is_missing([left, top, right, bottom]: Area, index: usize, color: u16) -> bool {
    let (x, y) = (index % WIDTH, index / WIDTH);
    let shown = (left..right).contains(&x) && (top..bottom).contains(&y);
    let light = ((x + 4) / 8 + (y + 2) / 8).is_multiple_of(2);
    !shown && color == if light { 0x444 } else { 0x222 }
}

/// Our colour as the older references would show it.
fn without_dark_levels(color: u16) -> u16 {
    [0, 4, 8]
        .into_iter()
        .filter(|shift| color >> shift & 15 > 2)
        .map(|shift| color & 15 << shift)
        .sum()
}

fn find_tests(directory: &Path, root: &Path, filter: &str, ecs: bool, tests: &mut Vec<Test>) {
    let mut entries: Vec<PathBuf> = std::fs::read_dir(directory)
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .collect();
    entries.sort();
    for path in &entries {
        if path.is_dir() {
            find_tests(path, root, filter, ecs, tests);
        }
        let Some(reference) = path.to_str().unwrap().strip_suffix(".raw") else {
            continue;
        };
        // References without "ocs" come from an A500 with the later ECS chips.
        let ocs = reference.ends_with("_ocs");
        if ocs == ecs {
            continue;
        }
        let stem = reference.trim_end_matches("_ocs").trim_end_matches("_68000");
        let name = Path::new(stem)
            .strip_prefix(root)
            .unwrap()
            .to_str()
            .unwrap()
            .replace('\\', "/");
        let disk = PathBuf::from(format!("{stem}.adf"));
        let script = std::fs::read_to_string(format!("{reference}.retrosh")).unwrap_or_default();
        if !name.contains(filter) || !disk.exists() || OTHER_SETUPS.iter().any(|word| script.contains(word)) {
            continue;
        }
        let seconds: u32 = script
            .lines()
            .filter_map(|line| line.strip_prefix("wait ")?.split(' ').next()?.parse::<u32>().ok())
            .sum();
        let (reference, dark_levels_lost) = read_reference(path);
        tests.push(Test {
            name,
            disk,
            reference,
            dark_levels_lost,
            shown: shown_area(&script),
            frames: seconds * 50,
            right_button: script.contains("mouse1 press right"),
        });
    }
}

/// Every test starts in the same way, so this part is only run once. Kickstart
/// has found the drive but not read the disk yet.
fn boot(rom: &[u8]) -> Machine {
    let mut machine = Machine::new(rom).unwrap();
    machine
        .hardware
        .insert_disk(0, Some(Disk::from_adf(&[0; 901_120]).unwrap()));
    for _ in 0..BOOT_FRAMES {
        machine.run_frame();
    }
    assert!(!machine.hardware.drive_led(0), "too late to change the disk");
    machine
}

fn run(booted: &Machine, test: &Test) -> Vec<u16> {
    let mut machine = booted.clone();
    let adf = std::fs::read(&test.disk).unwrap();
    // Not a disk change, but as if this disk had been there from the start.
    *machine.hardware.disk_mut(0).unwrap() = Disk::from_adf(&adf).unwrap();
    machine.hardware.set_mouse_buttons(false, test.right_button);
    for _ in BOOT_FRAMES..test.frames {
        machine.run_frame();
    }
    machine.hardware.frame().to_vec()
}

fn cut(frame: &[u16], left: usize, top: usize) -> Vec<u16> {
    (0..HEIGHT)
        .flat_map(|y| frame[(top + y) * FRAME_WIDTH + left..][..WIDTH].iter().copied())
        .collect()
}

fn save(path: PathBuf, pixels: impl Iterator<Item = u16>) {
    let mut file = format!("P6 {WIDTH} {HEIGHT} 255\n").into_bytes();
    file.extend(pixels.flat_map(|color| [8, 4, 0].map(|shift| (color >> shift & 15) as u8 * 17)));
    std::fs::write(path, file).unwrap();
}

fn main() {
    let (mut dump, mut list, mut ecs, mut filter) = (None, false, false, String::new());
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--dump" => dump = args.next().map(PathBuf::from),
            "--list" => list = true,
            "--ecs" => ecs = true,
            "--help" => return println!("{USAGE}"),
            _ => filter = arg,
        }
    }
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let rom = std::fs::read(root.join("roms/kick13.rom")).expect("needs roms/kick13.rom");
    let suite = root.join("testdata/vAmigaTS");
    let mut tests = Vec::new();
    find_tests(&suite, &suite, &filter, ecs, &mut tests);
    let booted = boot(&rom);
    let next = AtomicUsize::new(0);
    let results = Mutex::new(vec![0; tests.len()]);
    std::thread::scope(|scope| {
        for _ in 0..std::thread::available_parallelism().map_or(4, |n| n.get()) {
            scope.spawn(|| loop {
                let index = next.fetch_add(1, Ordering::Relaxed);
                let Some(test) = tests.get(index) else { break };
                let mut picture = cut(&run(&booted, test), LEFT, TOP);
                if test.dark_levels_lost {
                    picture
                        .iter_mut()
                        .for_each(|color| *color = without_dark_levels(*color));
                }
                for (index, (ours, &reference)) in picture.iter_mut().zip(&test.reference).enumerate() {
                    if is_missing(test.shown, index, reference) {
                        *ours = reference;
                    }
                }
                let differences = picture.iter().zip(&test.reference).filter(|(a, b)| a != b).count();
                results.lock().unwrap()[index] = differences;
                if let Some(directory) = dump.as_ref().filter(|_| differences > 0) {
                    let file = |kind| directory.join(format!("{}.{kind}.ppm", test.name.replace('/', "_")));
                    save(file("ours"), picture.iter().copied());
                    save(file("reference"), test.reference.iter().copied());
                    let marks = picture.iter().zip(&test.reference);
                    save(
                        file("diff"),
                        marks.map(|(a, b)| if a == b { b >> 2 & 0x333 } else { 0xf00 }),
                    );
                }
            });
        }
    });

    let mut groups: Vec<(String, usize, usize)> = Vec::new();
    for (test, differences) in tests.iter().zip(results.into_inner().unwrap()) {
        if list {
            println!("{differences:7} {}", test.name);
        }
        let group = test.name.split('/').take(2).collect::<Vec<_>>().join("/");
        if groups.last().is_none_or(|(name, ..)| *name != group) {
            groups.push((group, 0, 0));
        }
        let (_, passed, all) = groups.last_mut().unwrap();
        *passed += (differences == 0) as usize;
        *all += 1;
    }
    for (name, passed, all) in &groups {
        println!("{name:20} {passed:3} of {all:3}");
    }
    let passed: usize = groups.iter().map(|group| group.1).sum();
    println!("{:20} {passed:3} of {:3}", "all", tests.len());
}
