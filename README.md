# amiga500

An Amiga 500 emulator. Early development: it boots Kickstart 1.3 to the
"insert disk" screen. There are no disks, sound or input yet.

## Target machine

- Motorola 68000, PAL
- OCS chipset (Agnus, Denise, Paula)
- 512 KB chip RAM + 512 KB slow RAM
- Kickstart 1.3

## Roadmap

1. 68000 CPU, checked against public test suites
2. Memory map, CIAs, interrupts and basic video: Kickstart boot screen
3. Blitter, Copper and floppy: Workbench boots from an ADF image
4. Sprites, audio and input: simpler games playable
5. Cycle accuracy

## ROMs and disk images

No Kickstart ROM, Workbench disk or game is included. They are copyrighted, so
you must supply your own. Please do not attach them to issues or pull requests.

This project is not affiliated with the owners of the Amiga trademarks.

## Building and testing

Needs a current stable Rust.

```sh
scripts/fetch-cpu-tests.sh   # once; about 110 MB, on Windows use Git Bash
cargo test
```

Without the downloaded data the CPU suite is skipped.

## Running

Put your Kickstart 1.3 ROM at `roms/kick13.rom`, then:

```sh
cargo run --release
```

`cargo run --release -- --help` lists the options.

See [docs/PLAN.md](docs/PLAN.md) for the detailed work plan.

## License

[MIT](LICENSE)
