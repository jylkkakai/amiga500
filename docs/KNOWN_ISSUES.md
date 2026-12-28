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
- The interrupt acknowledge cycle takes a fixed four cycles. On an A500 it waits
  for the slower E clock. This belongs to M2, when the CIAs exist.
- Bus errors are not implemented. An A500 does not normally generate them.
