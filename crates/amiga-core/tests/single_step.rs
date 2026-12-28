//! Runs the SingleStepTests 68000 suite: 317,500 instructions, each with the
//! processor state and memory before and after, and every bus cycle.
//!
//! Get the data with `scripts/fetch-cpu-tests.sh`. Without it the test is
//! skipped, unless `REQUIRE_CPU_TESTS` is set. `CPU_TEST=ADD.b` runs one file
//! and `CPU_TEST_SHOW=5` prints that many failures per file.

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Mutex;

use amiga_core::{Bus, Cpu, FunctionCode, Lanes};

/// Files with known mismatches: name, number of failing cases, reason.
/// See docs/KNOWN_ISSUES.md.
const EXPECTED_FAILURES: &[(&str, usize, &str)] = &[
    ("LINK", 326, "LINK A7 must store the decremented stack pointer"),
    (
        "TRAPV",
        623,
        "prefetch in user mode must not use the supervisor function code",
    ),
];

#[derive(Clone, Debug, PartialEq, Eq)]
enum Cycle {
    Idle(u32),
    Access {
        kind: u8,
        fc: u32,
        addr: u32,
        data: u32,
        upper: bool,
        lower: bool,
    },
}

const WRITE: u8 = 1;
const READ: u8 = 2;
const READ_ERROR: u8 = 4;
const WRITE_ERROR: u8 = 5;

struct State {
    /// D0-D7, A0-A6, USP, SSP, SR, PC.
    regs: [u32; 19],
    prefetch: [u16; 2],
    ram: Vec<(u32, u16)>,
}

struct Case {
    name: String,
    initial: State,
    expected: State,
    length: u32,
    cycles: Vec<Cycle>,
}

struct Reader<'a>(&'a [u8]);

impl Reader<'_> {
    fn bytes(&mut self, n: usize) -> &[u8] {
        let (head, tail) = self.0.split_at(n);
        self.0 = tail;
        head
    }

    fn u8(&mut self) -> u8 {
        self.bytes(1)[0]
    }

    fn u16(&mut self) -> u16 {
        u16::from_le_bytes(self.bytes(2).try_into().unwrap())
    }

    fn u32(&mut self) -> u32 {
        u32::from_le_bytes(self.bytes(4).try_into().unwrap())
    }

    fn block(&mut self, magic: u32) {
        self.u32();
        assert_eq!(self.u32(), magic, "unexpected test file format");
    }

    fn state(&mut self) -> State {
        self.block(0x0123_4567);
        let regs = std::array::from_fn(|_| self.u32());
        let prefetch = std::array::from_fn(|_| self.u32() as u16);
        let count = self.u32();
        let ram = (0..count).map(|_| (self.u32(), self.u16())).collect();
        State { regs, prefetch, ram }
    }

    fn case(&mut self) -> Case {
        self.block(0xabc1_2367);
        self.block(0x89ab_cdef);
        let length = self.u32() as usize;
        let name = String::from_utf8_lossy(self.bytes(length)).into_owned();
        let initial = self.state();
        let expected = self.state();
        self.block(0x4567_89ab);
        let length = self.u32();
        let count = self.u32();
        let mut cycles = Vec::new();
        for _ in 0..count {
            let kind = self.u8();
            let duration = self.u32();
            if kind == 0 {
                push_idle(&mut cycles, duration);
                continue;
            }
            let [fc, addr, data, upper, lower] = std::array::from_fn(|_| self.u32());
            cycles.push(access(kind, fc, addr, data, upper != 0, lower != 0));
        }
        Case {
            name,
            initial,
            expected,
            length,
            cycles,
        }
    }
}

fn push_idle(cycles: &mut Vec<Cycle>, n: u32) {
    if let Some(Cycle::Idle(total)) = cycles.last_mut() {
        *total += n;
    } else if n > 0 {
        cycles.push(Cycle::Idle(n));
    }
}

/// Keeps only the data lines that are in use. Nothing drives them on errors.
fn access(kind: u8, fc: u32, addr: u32, data: u32, upper: bool, lower: bool) -> Cycle {
    let data = match (kind, upper, lower) {
        (READ_ERROR | WRITE_ERROR, _, _) => 0,
        (_, true, false) => data & 0xff00,
        (_, false, true) => data & 0xff,
        _ => data,
    };
    Cycle::Access {
        kind,
        fc,
        addr: addr & !1,
        data,
        upper,
        lower,
    }
}

#[derive(Default)]
struct TestBus {
    ram: Vec<(u32, u16)>,
    cycles: Vec<Cycle>,
    length: u32,
    unexpected_read: bool,
}

impl TestBus {
    fn word(&mut self, addr: u32) -> &mut u16 {
        let index = match self.ram.iter().position(|&(a, _)| a == addr) {
            Some(index) => index,
            None => {
                self.ram.push((addr, 0));
                self.ram.len() - 1
            }
        };
        &mut self.ram[index].1
    }

    fn record(&mut self, kind: u8, fc: FunctionCode, addr: u32, data: u16, lanes: Lanes) {
        self.length += 4;
        let (upper, lower) = (lanes != Lanes::Lower, lanes != Lanes::Upper);
        self.cycles
            .push(access(kind, fc as u32, addr, data as u32, upper, lower));
    }
}

impl Bus for TestBus {
    fn read(&mut self, addr: u32, lanes: Lanes, fc: FunctionCode) -> u16 {
        self.unexpected_read |= !self.ram.iter().any(|&(a, _)| a == addr);
        let data = *self.word(addr);
        self.record(READ, fc, addr, data, lanes);
        data
    }

    fn write(&mut self, addr: u32, data: u16, lanes: Lanes, fc: FunctionCode) {
        let word = self.word(addr);
        *word = match lanes {
            Lanes::Word => data,
            Lanes::Upper => *word & 0xff | data & 0xff00,
            Lanes::Lower => *word & 0xff00 | data & 0xff,
        };
        self.record(WRITE, fc, addr, data, lanes);
    }

    fn idle(&mut self, cycles: u32) {
        self.length += cycles;
        push_idle(&mut self.cycles, cycles);
    }

    fn misaligned(&mut self, addr: u32, write: bool, fc: FunctionCode) {
        self.record(if write { WRITE_ERROR } else { READ_ERROR }, fc, addr, 0, Lanes::Word);
    }
}

fn load_cpu(state: &State) -> Cpu {
    let mut cpu = Cpu::new();
    cpu.d.copy_from_slice(&state.regs[..8]);
    cpu.a[..7].copy_from_slice(&state.regs[8..15]);
    cpu.other_sp = state.regs[15];
    cpu.a[7] = state.regs[16];
    cpu.set_sr(state.regs[17] as u16);
    cpu.pc = state.regs[18];
    cpu.prefetch = state.prefetch;
    cpu
}

const REG_NAMES: [&str; 19] = [
    "d0", "d1", "d2", "d3", "d4", "d5", "d6", "d7", "a0", "a1", "a2", "a3", "a4", "a5", "a6", "usp", "ssp", "sr", "pc",
];

/// Runs a case. On failure, returns what differs (short) and the details.
fn run(case: &Case) -> Result<(), (String, String)> {
    let mut cpu = load_cpu(&case.initial);
    let mut bus = TestBus {
        ram: case.initial.ram.clone(),
        ..TestBus::default()
    };
    cpu.execute_instruction(&mut bus);

    let (mut kinds, mut details) = (Vec::new(), String::new());
    let mut regs = [0; 19];
    regs[..8].copy_from_slice(&cpu.d);
    regs[8..15].copy_from_slice(&cpu.a[..7]);
    regs[15..].copy_from_slice(&[cpu.usp(), cpu.ssp(), cpu.sr() as u32, cpu.pc]);
    for (i, name) in REG_NAMES.iter().enumerate() {
        let (got, want) = (regs[i], case.expected.regs[i]);
        if got != want {
            kinds.push(if i < 15 { "reg" } else { name });
            writeln!(
                details,
                "    {name}: got {got:x}, want {want:x} (was {:x})",
                case.initial.regs[i]
            )
            .unwrap();
        }
    }
    if cpu.prefetch != case.expected.prefetch {
        kinds.push("prefetch");
        writeln!(
            details,
            "    prefetch: got {:x?}, want {:x?}",
            cpu.prefetch, case.expected.prefetch
        )
        .unwrap();
    }
    for &(addr, want) in &case.expected.ram {
        let got = *bus.word(addr);
        if got != want {
            kinds.push("ram");
            writeln!(details, "    [{addr:06x}]: got {got:04x}, want {want:04x}").unwrap();
        }
    }
    if bus.length != case.length {
        kinds.push("length");
        writeln!(details, "    cycles: got {}, want {}", bus.length, case.length).unwrap();
    }
    if bus.cycles != case.cycles || bus.unexpected_read {
        kinds.push("bus");
        writeln!(details, "    got  {:x?}\n    want {:x?}", bus.cycles, case.cycles).unwrap();
    }
    if kinds.is_empty() {
        return Ok(());
    }
    kinds.dedup();
    let error = case.cycles.iter().find_map(|c| match c {
        Cycle::Access { kind: READ_ERROR, .. } => Some("read error: "),
        Cycle::Access { kind: WRITE_ERROR, .. } => Some("write error: "),
        _ => None,
    });
    Err((format!("{}{}", error.unwrap_or(""), kinds.join(" ")), details))
}

struct Report {
    name: String,
    total: usize,
    failed: usize,
    text: String,
}

fn run_file(path: &Path, show: usize) -> Report {
    let name = path.file_name().unwrap().to_string_lossy().replace(".json.bin", "");
    let content = std::fs::read(path).unwrap();
    let mut reader = Reader(&content);
    assert_eq!(reader.u32(), 0x1a3f_5d71, "{name} is not a test file");
    let total = reader.u32() as usize;
    let (mut failed, mut text) = (0, String::new());
    let mut kinds: BTreeMap<String, usize> = BTreeMap::new();
    for _ in 0..total {
        let case = reader.case();
        if let Err((kind, details)) = run(&case) {
            failed += 1;
            let seen = kinds.entry(kind.clone()).or_default();
            *seen += 1;
            if *seen <= show {
                writeln!(text, "  {} ({kind})\n{details}", case.name).unwrap();
            }
        }
    }
    for (kind, count) in kinds {
        writeln!(text, "  {count:6} x {kind}").unwrap();
    }
    Report {
        name,
        total,
        failed,
        text,
    }
}

#[test]
fn single_step_tests() {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../testdata/m68000/v1");
    if !dir.is_dir() {
        assert!(
            std::env::var_os("REQUIRE_CPU_TESTS").is_none(),
            "CPU tests missing from {}",
            dir.display()
        );
        eprintln!("SKIPPED: no CPU tests. Run scripts/fetch-cpu-tests.sh to download them.");
        return;
    }
    let filter = std::env::var("CPU_TEST").ok();
    let show = std::env::var("CPU_TEST_SHOW").map_or(1, |n| n.parse().expect("CPU_TEST_SHOW must be a number"));
    let mut files: Vec<PathBuf> = std::fs::read_dir(dir)
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .collect();
    files.retain(|path| {
        let name = path.file_name().unwrap().to_string_lossy();
        name.ends_with(".json.bin") && filter.as_ref().is_none_or(|f| name == format!("{f}.json.bin"))
    });
    files.sort();
    assert!(!files.is_empty(), "no test files match");

    let next = AtomicUsize::new(0);
    let reports = Mutex::new(Vec::new());
    std::thread::scope(|scope| {
        for _ in 0..std::thread::available_parallelism().map_or(4, |n| n.get()) {
            scope.spawn(|| {
                while let Some(path) = files.get(next.fetch_add(1, Ordering::Relaxed)) {
                    let report = run_file(path, show);
                    reports.lock().unwrap().push(report);
                }
            });
        }
    });

    let mut reports = reports.into_inner().unwrap();
    reports.sort_by(|a, b| a.name.cmp(&b.name));
    let mut unexpected = Vec::new();
    for report in &reports {
        let known = EXPECTED_FAILURES.iter().find(|(name, ..)| *name == report.name);
        let expected = known.map_or(0, |&(_, count, _)| count);
        if let Some((name, count, reason)) = known {
            println!("known difference in {name}, {count} cases: {reason}");
        }
        if report.failed != expected || filter.is_some() {
            println!(
                "{}: {} of {} failed, expected {expected}",
                report.name, report.failed, report.total
            );
            println!("{}", report.text);
        }
        if report.failed != expected {
            unexpected.push(report.name.as_str());
        }
    }
    let total: usize = reports.iter().map(|r| r.total).sum();
    let failed: usize = reports.iter().map(|r| r.failed).sum();
    println!("{} files, {total} cases, {failed} failed", reports.len());
    assert!(
        unexpected.is_empty(),
        "unexpected results in: {}",
        unexpected.join(", ")
    );
}
