# Work plan

## Goal

A PAL Amiga 500 emulator in Rust that boots Kickstart 1.3 and Workbench 1.3
from ADF images and plays common OCS games with sound.

**Machine:** 68000, OCS chipset, 512 KB chip RAM + 512 KB slow RAM, one floppy
drive (DF0).

**Out of scope for now:** AGA and ECS, 68020 and later, hard disks, NTSC,
copy-protected disk formats (IPF).

## Architecture

A Cargo workspace with two crates:

| Crate | Contents | Rules |
|---|---|---|
| `amiga-core` | CPU, chipset, memory, floppy | No window, audio or file access. Deterministic: same input, same output |
| `amiga-desktop` | Window, audio output, input, file loading | Thin layer over the core |

Libraries for the desktop crate: `winit` and `softbuffer` for the window, `png`
for screenshots, and later `cpal` for audio. `softbuffer` is held at 0.4.6,
because newer versions need `dlltool` on Windows with the GNU toolchain. The core should need no dependencies.

### Timing model

This decision is the expensive one to change later, so it is fixed up front:

- The base unit is the **colour clock** (CCK), about 3.55 MHz on PAL. The CPU
  runs at twice that rate, about 7.09 MHz.
- The CPU performs every bus access through a `Bus` trait. Each access first
  advances the chipset to the current time, then waits if Agnus has given the
  slot to DMA. A normal access takes 4 CPU cycles (2 CCK).
- Agnus decides who owns each CCK slot: refresh, disk, audio, sprites,
  bitplanes, Copper, Blitter or CPU.
- Slow RAM shares the chip bus, so it is subject to the same waiting.

Early milestones may simplify who gets which slot, but not this structure.

### Memory map

| Address | Contents |
|---|---|
| `000000`-`07FFFF` | Chip RAM (Kickstart overlay after reset) |
| `BFD000`, `BFE001` | CIA-B, CIA-A |
| `C00000`-`C7FFFF` | Slow RAM |
| `DFF000`-`DFF1FF` | Custom chip registers |
| `F80000`-`FFFFFF` | Kickstart, 256 KB image mirrored |

## Milestones

A milestone is finished when its "Done when" check passes and its row under
[Verification per milestone](#verification-per-milestone) is complete.

### M0: Project skeleton (done)

- [x] Cargo workspace with both crates
- [x] GitHub Actions on Windows and Linux: build, tests, `clippy`, `rustfmt`
- [x] Script that downloads the CPU tests into an ignored folder

**Done when:** CI is green on `main`.

### M1: 68000 CPU (done)

- [x] Registers, status register, supervisor and user mode
- [x] Effective addressing modes and two-word prefetch queue
- [x] All instructions, including BCD, `MOVEM`, `MOVEP`, `MUL` and `DIV`
- [x] Exceptions: interrupts, traps, privilege violation, address error
- [x] Per-instruction cycle counts and bus access order
- [x] Small disassembler and trace log for debugging

**Done when:** the SingleStepTests pass on registers, memory and cycle counts,
with any exception listed and explained.

**Result:** 316,551 of 317,500 cases match, including every bus access. The other
949 are explained in [KNOWN_ISSUES.md](KNOWN_ISSUES.md). The decoder matches an
independent list of all 65,536 opcodes.

### M2: Kickstart boot screen (done)

- [x] Memory map, Kickstart overlay, ROM loading
- [x] CIA-A and CIA-B: timers, time-of-day counters, ports, interrupts
- [x] Interrupt acknowledge synchronised to the E clock
- [x] Interrupt registers (`INTENA`, `INTREQ`) and CPU interrupt levels
- [x] Beam counters and vertical blank
- [x] Copper
- [x] Blitter: area copy, fill and line modes (Kickstart draws with it)
- [x] Bitplane DMA, low and high resolution, palette
- [x] Desktop window showing the picture

**Done when:** Kickstart 1.3 shows the "insert Workbench disk" screen.

**Result:** the screen appears after about 230 frames and stays the same. It
still has to be compared with a real Amiga or an established emulator. Speed on
the development machine: about 9 times real time.

### M3: Workbench (done)

- [x] Floppy drive: motor, stepping, side select, disk change, index pulse
- [x] ADF loading and MFM encoding
- [x] Disk DMA and sync word
- [x] Hardware sprites (the mouse pointer is one)
- [x] Mouse and keyboard, including the keyboard handshake
- [x] Disk writing, saved to a separate file so the original ADF is untouched

**Done when:** Workbench 1.3 boots, and windows and programs can be opened with
the mouse.

**Result:** tested with disks made by our own tests, using the original software
in Kickstart: `trackdisk.device` reads and writes sectors, and AmigaDOS starts,
takes typed commands and lets its window be dragged. Workbench 1.3 (34.20) and
1.3.3 D (34.34) boot; with scripted input the first opens drawers, starts the
Clock, runs Shell commands, and reads a saved file back after a restart. Sprite attachment and priorities were done early.

### M4: Games

- [x] Paula audio: four channels, volume, period, modulation, filter
- [x] Audio and video synchronisation without crackling
- [x] Joystick through the keyboard
- [ ] Joystick through a gamepad (when there is one to test with)
- [x] Dual playfield, HAM, extra half-brite, interlace, hardware scrolling
- [x] Sprite collisions, and priorities with dual playfield
- [x] Disk swapping while running
- [x] Second disk drive
- [x] Menu on the screen for disks, states and settings

**Done when:** a chosen list of about five games is playable from start to
finish of the first level, with correct sound.

The games are Lemmings, The Secret of Monkey Island, The Settlers, Syndicate and
Turrican II. More are listed in [GAMES.md](GAMES.md).

### M5: Accuracy

- [ ] Exact DMA slot allocation, including Blitter priority ("Blitter nasty")
- [x] Copper `WAIT` and `SKIP` timing
- [x] Register changes in the middle of a scanline
- [ ] CIA timing relative to the CPU
- [ ] Work through vAmigaTS, one chip at a time

**Done when:** open-ended. Progress is measured as the number of vAmigaTS tests
that match their reference images exactly.

| Group | Before M5 | After Copper and Blitter work | After sprite work | After display timing | After interrupts and Copper slots | After Blitter bus work |
|---|---|---|---|---|---|---|
| Agnus/Copper | 8 | 57 | 57 | 62 | 96 | 102 of 109 |
| Agnus/DDF | 0 | 13 | 13 | 62 | 62 | 62 of 62 |
| Agnus/DIW | 4 | 17 | 17 | 28 | 28 | 28 of 31 |
| Agnus/Registers | 1 | 36 | 55 | 97 | 109 | 109 of 123 |
| Denise/DIW | 2 | 6 | 7 | 15 | 15 | 15 of 15 |
| Denise/Misc and Modes | 0 | 0 | 1 | 2 | 2 | 2 of 5 |
| Denise/Sprites | 10 | 22 | 74 | 87 | 87 | 87 of 102 |
| Mainboard/UART | 0 | 6 | 6 | 6 | 22 | 22 of 22 |
| Paula/Interrupts | 3 | 27 | 27 | 27 | 82 | 82 of 82 |
| All with a reference for the original chips | 28 | 184 | 257 | 386 | 503 | 509 of 551 |

21 of the tests gained with the sprites are no change in the emulator: older
reference pictures show the two darkest colour levels as black, and the
comparison now allows for that. Eleven of those gained
with the display timing also needed a second allowance: these pictures show half
of brightness level 5 as 2.5, where the chip rounds down. Eleven of those gained
after that (`lc*` and `intreqcia*`) needed a third one: their pictures only show
a part of the screen, which the comparison reads from the script of each test. At
least four of them are no change in the emulator.

Run them with `scripts/fetch-vamigats.sh` (2.8 GB) and
`cargo run --release --example vamigats -- --list`. The option `--ecs` adds tests
that only have a reference made with the later ECS chips. Those are counted
separately. Of the 250 Blitter tests, which are all of that kind, 217 match (8
before M5).

Of the 42 tests that still differ, 14 are accepted (`sprcoll*`, see
`KNOWN_ISSUES.md`). Of the 33 Blitter tests that still differ, 14 are about a
long blit without priority next to a busy CPU, and most others draw lines.

### Later ideas

Browser version through WebAssembly, a visual debugger, IPF disks,
ECS.

## Testing and verification

### Principles

- Every feature comes with its tests in the same commit.
- Every fixed bug gets a test that fails without the fix.
- Expected values come from the hardware documentation or an independent
  reference, never from our own emulator's output alone.
- A milestone is not finished while a known failure is unexplained. Accepted
  failures go in `docs/KNOWN_ISSUES.md` with the reason.

### Test levels

| Level | Method | Runs |
|---|---|---|
| Unit | Each chip tested alone through its registers | Every push |
| CPU | [SingleStepTests/m68000](https://github.com/SingleStepTests/m68000) (MIT) | Every push (the full set takes under a second) |
| Integration | Small 68000 programs of our own that use several chips together, no ROM needed | Every push |
| Determinism | Same input run twice must give identical state and picture | Every push |
| Whole machine | Boot without a window for a fixed number of frames, compare picture and audio hashes | Developer's machine, needs Kickstart |
| Accuracy | [vAmigaTS](https://github.com/dirkwhoffmann/vAmigaTS) (GPL-3.0) compared with its reference images | Developer's machine, from M5 |
| Manual | Checklist of programs and games to try | End of each milestone from M2 |

A picture hash only detects change. Before a hash is accepted as correct, the
picture is compared by eye with a real Amiga, or with an established emulator
set to the same configuration.

### Verification per milestone

| Milestone | Automated checks | Manual checks |
|---|---|---|
| M0 | CI builds and tests on Windows and Linux | None |
| M1 | All CPU tests: registers, memory, cycle counts, bus order. Own tests for interrupts, `TAS` and `TRAPV` | Review the list of exceptions |
| M2 | CIA timers, Copper lists, Blitter modes and logic functions, interrupt levels. Boot screen hash | Compare boot screen with reference |
| M3 | MFM encode and decode round trip, disk DMA, sprite positions, keyboard handshake. Workbench boot hash. Original ADF unchanged after writes | Open windows, run programs, save a file and read it back after a restart |
| M4 | Audio period, volume and modulation; every display mode; collisions. Audio buffer never runs empty in a 10-minute run | Play the chosen games, listen for wrong pitch or crackling |
| M5 | vAmigaTS pass count, which must not go down | Demos known to need exact timing |

### Continuous integration

GitHub Actions must be green before work is merged to `main`: build, `rustfmt`,
`clippy` with warnings as errors, and all tests marked "every push" above.
A benchmark of emulated frames per second is run by hand at the end of each
milestone from M2 and recorded, to catch slowdowns.

### Limits of the test material

- The CPU tests were generated with MAME, not a real chip, so they share any
  bugs MAME has. Their README says the `TAS` and `TRAPV` tests are not verified,
  so those two are checked against the documentation.
- vAmigaTS is run from a separate download and never copied into this
  repository, because of its license.
- ROMs, disk images and screenshots of commercial games are never committed.
  Tests store hashes only, and are skipped with a clear message, not passed,
  when the ROM is missing.

## Sources

- *Amiga Hardware Reference Manual* (Commodore)
- *M68000 Programmer's Reference Manual* and *User's Manual* (Motorola)

Do not copy code from WinUAE, FS-UAE or other GPL emulators. This project is MIT
licensed.

## Risks

| Risk | Response |
|---|---|
| Timing bugs that only show in some games | Timing model fixed from the start; trace log to compare runs |
| CPU bugs that surface much later | Finish M1 fully before M2 |
| Too slow for real time | Measure from M2 on; target at least twice real speed in release builds |
| No Kickstart 1.3 image available | Test with the free AROS ROM; expect lower compatibility |

## Open questions

- Is a Kickstart 1.3 image available? Needed for M2.
- Which five games should define M4?
