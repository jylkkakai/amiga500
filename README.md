# amiga500

An Amiga 500 emulator. Early development: it runs Workbench 1.3 and
many games and demos, with sound, keyboard, mouse and joystick. See
[what was tried](docs/GAMES.md) and the [known issues](docs/KNOWN_ISSUES.md).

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

## Download for Windows

Get the zip file from the [releases](https://github.com/jylkkakai/amiga500/releases)
and unpack it. Put your Kickstart 1.3 ROM in the `roms` folder as `kick13.rom` and
start `amiga500.exe`. Then drop a disk file on the window, or on the program itself.

Windows may warn that the program is from an unknown publisher, because it is not
signed. [Running](#running) tells about the keys and about saving.

## Building and testing

Needs a current stable Rust.

```sh
scripts/fetch-cpu-tests.sh   # once; about 110 MB, on Windows use Git Bash
cargo test
```

Without the downloaded data the CPU suite is skipped.

## Running

From the source: put your Kickstart 1.3 ROM at `roms/kick13.rom`, then:

```sh
cargo run --release -- "disks/Workbench 1.3/workbench13.adf"
```

Press F12 for the menu: it inserts disks in both drives, saves and loads states,
restarts the Amiga, sets the mouse speed and the volume, and lists the keys. The Amiga
waits while the menu is open. It works with the arrow keys and Enter or with the
mouse. The settings are kept in `%APPDATA%\amiga500\settings.txt` on Windows and in
`~/.config/amiga500/settings.txt` elsewhere.

You can also drop an ADF or DMS file on the window. Click to give the mouse to the
Amiga, and press F12 to get it back. Changes to a disk are saved next to it as `workbench13.changed.adf`; the original file is never
written to.

The arrow keys and the right Ctrl key are also the joystick. If a program has
several disks named `Game A.adf`, `Game B.adf` and so on, start with the first and
press End for the next one. It goes in after three seconds.

Without the menu, hold F12 and press 2 to connect a second disk drive, DF1. The next disk of the
program goes into it at once, and from then on dropping a file, End, F11 and F12
with D change the disk in DF1; F12 with 1 goes back to DF0. To have both drives from
the start, drop two disk files at once on the program or on its empty window, or give
two disks:

```sh
cargo run --release -- "Game A.adf" "Game B.adf"
```

Workbench and many games only look for a second drive when they start, so that is
the safer way. `--second-drive` connects it without a disk. The drive takes about
24 KB of memory, which a few programs may miss. Not every program uses it.

Two ways to save a game, besides its own. Both are also in the menu.

- Hold F12 and press S to save the state of the whole computer, as `Game A.state`
  next to the disk, and F12 with L to go back to it. There is one state per game,
  and a new version of the emulator may not be able to read old ones. Loading
  does not undo what was written on the disk in the meantime.
- F12 with D inserts `Game save disk.adf`, for games that want a disk of their own
  to save on. The first time, this makes an empty formatted disk. End goes back to
  the disks of the game. Some games want to format the disk themselves first. If
  they do that in a format of their own, the file becomes an extended ADF
  (`UAE-1ADF`), which is larger.

On Linux, building needs the ALSA headers (`libasound2-dev`).

Keys work by position, as on a real Amiga. Each Workbench disk selects its own
national layout, so some characters may be on other keys than you expect.

`cargo run --release -- --help` lists the options.

See [docs/PLAN.md](docs/PLAN.md) for the detailed work plan.

## License

[MIT](LICENSE)
