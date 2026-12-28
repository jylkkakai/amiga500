# Known issues

Accepted differences between the emulator and its test material.

## CPU: SingleStepTests/m68000

317,500 cases in 127 files. 316,551 match in registers, memory, prefetch queue,
cycle count and every bus access. The other 949 differ on purpose.

| File | Cases | Suite expects | We do | Why |
|---|---|---|---|---|
| `LINK` | 326 | `LINK A7` stores the old stack pointer | Store the pointer after subtracting 4 | Motorola's description of `LINK`, and all 1,005 `LINK A7` cases compared in the separate SingleStepTests/680x0 suite |
| `TRAPV` | 623 | In user mode, with V set, the prefetch before the trap uses the supervisor function code | Use the user function code | The suite uses the user code when V is clear, and its README warns that its `TRAPV` tests look wrong. Nothing in an A500 depends on this |

The test fails if the number of differences changes in either direction.

The behaviour we chose is covered by `crates/amiga-core/tests/cpu.rs`.

## CPU: not verified against a real chip

- Interrupt, trace and `STOP` timing follow the manuals. The suite does not
  cover them.
- Bus errors are not implemented. An A500 does not normally generate them.

## Custom chips

There is no independent test suite for these before M5. Our own tests follow the
Hardware Reference Manual.

- Floppy: only DF0, only ADF images. The motor reaches its speed at once, and
  there are no weak bits or odd track lengths, so copy protection does not work.
- Caps Lock acts like a normal key, not a latching one as on the Amiga.
- Audio: a new volume or word is heard at once, without the counters of the real
  volume control. A silent channel gives level 0 rather than its last value.
- Playfield priorities above 4 in BPLCON2, which are not allowed, do not have the
  side effects of the real chip.
- HAM and interlace are only tested with our own pictures, not with a program.
- Simplified until M5: the exact pixel at which a register write takes effect,
  start-up delays of the Blitter and Copper, the extra Blitter cycle in some fill
  modes, and the delay from an interrupt request to the CPU.
- The serial port accepts data and discards it at once.
- Encoded Amiga Forever ROMs are rejected with a message.
- There is no real-time clock.
