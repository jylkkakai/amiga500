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

Our own tests follow the Hardware Reference Manual, and vAmigaTS for timing that
the manual does not describe. Its reference pictures come from the vAmiga
emulator, whose author checks them against real Amigas, so they share any
mistakes vAmiga has.

- Floppy: at most two drives, only ADF images and DMS files without a password. The motor reaches its speed at once, and
  there are no weak bits or odd track lengths, so copy protection does not work.
- DMS files: 26 real ones were unpacked with the right check sums, but none of
  them used the packing modes quick, deep or heavy 1. Those are only tested with
  data made by the tests.
- Caps Lock acts like a normal key, not a latching one as on the Amiga.
- Audio: a new volume or word is heard at once, without the counters of the real
  volume control. A silent channel gives level 0 rather than its last value.
- HAM and interlace are only tested with our own pictures, not with a program.
- Collisions between the two playfields (CLXDAT bit 0) follow the manual. The
  reference pictures of 14 vAmigaTS tests (`sprcoll*`) never show that bit, so
  these tests fail. The scripts next to them say that vAmiga has collisions
  turned off by default, and that is probably how the pictures were made.
- Some vAmigaTS tests still differ from their reference; see the table in
  `PLAN.md`. When a Blitter without priority, the CPU and other DMA all want the
  bus, the CPU sometimes gets it a few clocks too early or too late.
- The serial port sends with the right timing, but nothing is connected to it,
  and it never receives.
- Encoded Amiga Forever ROMs are rejected with a message.
- There is no real-time clock.
