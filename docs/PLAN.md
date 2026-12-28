# Work plan

## Goal

A PAL Amiga 500 emulator in Rust that boots Kickstart 1.3 and Workbench 1.3
from ADF images and plays common OCS games with sound.

**Machine:** 68000, OCS chipset, 512 KB chip RAM + 512 KB slow RAM, one floppy
drive (DF0).

**Out of scope for now:** AGA and ECS, 68020 and later, hard disks, NTSC,
copy-protected disk formats (IPF), save states.

## Architecture

A Cargo workspace with two crates:

| Crate | Contents | Rules |
|---|---|---|
| `amiga-core` | CPU, chipset, memory, floppy | No window, audio or file access. Deterministic: same input, same output |
| `amiga-desktop` | Window, audio output, input, file loading | Thin layer over the core |

Proposed libraries for the desktop crate: `winit` and `pixels` for video, `cpal`
for audio. The core should need no dependencies.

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

A milestone is finished when its "Done when" check passes.

### M0: Project skeleton

- [ ] Cargo workspace with both crates
- [ ] GitHub Actions: build, tests, `clippy`, `rustfmt`
- [ ] Script that downloads the CPU tests into an ignored folder

**Done when:** CI is green on `main`.

### M1: 68000 CPU

- [ ] Registers, status register, supervisor and user mode
- [ ] Effective addressing modes and two-word prefetch queue
- [ ] All instructions, including BCD, `MOVEM`, `MOVEP`, `MUL` and `DIV`
- [ ] Exceptions: interrupts, traps, privilege violation, address error
- [ ] Per-instruction cycle counts and bus access order
- [ ] Small disassembler and trace log for debugging

**Done when:** the SingleStepTests pass on registers, memory and cycle counts,
with any exception listed and explained.

### M2: Kickstart boot screen

- [ ] Memory map, Kickstart overlay, ROM loading
- [ ] CIA-A and CIA-B: timers, time-of-day counters, ports, interrupts
- [ ] Interrupt registers (`INTENA`, `INTREQ`) and CPU interrupt levels
- [ ] Beam counters and vertical blank
- [ ] Copper
- [ ] Blitter: area copy, fill and line modes (Kickstart draws with it)
- [ ] Bitplane DMA, low and high resolution, palette
- [ ] Desktop window showing the picture

**Done when:** Kickstart 1.3 shows the "insert Workbench disk" screen.

### M3: Workbench

- [ ] Floppy drive: motor, stepping, side select, disk change, index pulse
- [ ] ADF loading and MFM encoding
- [ ] Disk DMA and sync word
- [ ] Hardware sprites (the mouse pointer is one)
- [ ] Mouse and keyboard, including the keyboard handshake
- [ ] Disk writing, saved to a separate file so the original ADF is untouched

**Done when:** Workbench 1.3 boots, and windows and programs can be opened with
the mouse.

### M4: Games

- [ ] Paula audio: four channels, volume, period, modulation, filter
- [ ] Audio and video synchronisation without crackling
- [ ] Joystick through keyboard and gamepad
- [ ] Dual playfield, HAM, extra half-brite, interlace, hardware scrolling
- [ ] Sprite attachment, priorities and collisions
- [ ] Disk swapping while running

**Done when:** a chosen list of about five games is playable from start to
finish of the first level, with correct sound.

### M5: Accuracy

- [ ] Exact DMA slot allocation, including Blitter priority ("Blitter nasty")
- [ ] Copper `WAIT` and `SKIP` timing
- [ ] Register changes in the middle of a scanline
- [ ] CIA timing relative to the CPU
- [ ] Work through vAmigaTS, one chip at a time

**Done when:** open-ended. Progress is measured as the number of vAmigaTS tests
that match their reference images.

### Later ideas

Browser version through WebAssembly, save states, a visual debugger, IPF disks,
ECS.

## Testing

| Level | Method |
|---|---|
| CPU | [SingleStepTests/m68000](https://github.com/SingleStepTests/m68000) (MIT) |
| Chips | Unit tests written from the hardware documentation |
| Whole machine | Run a fixed number of frames without a window and compare a hash of the picture |
| Accuracy | [vAmigaTS](https://github.com/dirkwhoffmann/vAmigaTS) (GPL-3.0) |

- The CPU tests were generated with MAME, not a real chip. Their README says the
  `TAS` and `TRAPV` tests are not verified, so those two need checking against
  the documentation.
- vAmigaTS is GPL-3.0. It is run from a separate download and never copied into
  this repository.
- Tests that need Kickstart run only on a developer's machine. CI skips them.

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
