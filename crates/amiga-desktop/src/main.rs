//! Desktop front end: `amiga-desktop --rom kick13.rom disk.adf`.

mod disk_file;
mod emulator;
mod keys;
mod picture;
mod sound;
mod window;

use std::path::PathBuf;
use std::process::ExitCode;

use amiga_core::Machine;
use disk_file::DiskFile;
use emulator::Emulator;
use picture::Picture;

const USAGE: &str = "\
usage: amiga-desktop [options] [disk.adf]

Changes to a disk are saved next to it, as disk.changed.adf, and used the next
time. The original file is never written to. States are saved as disk.state.

  --rom FILE          Kickstart ROM (default: roms/kick13.rom)
  --write-protect     do not let the Amiga write to the disk
  --mouse-speed N     higher is faster (default: 0.8)
  --no-sound          stay silent
  --screenshot FILE   do not open a window; save the picture as PNG instead
  --frames N          how many frames to run before the screenshot (default: 300)
  --help              show this text

In the window:
  drop a disk file    insert that disk (ADF or DMS)
  End                 next disk, if there are Game A.adf, Game B.adf and so on
  arrows, right Ctrl  joystick and its button, besides being Amiga keys
  click               give the mouse to the Amiga
  F11                 eject the disk
  F12                 get the mouse back
  F12+S, F12+L        save the state of the game, or go back to it
  F12+D               insert a save disk, which is made the first time
  Windows and Menu    left and right Amiga key (or Page Up and Page Down)";

struct Options {
    rom: PathBuf,
    disk: Option<PathBuf>,
    write_protect: bool,
    mouse_speed: f64,
    sound: bool,
    screenshot: Option<PathBuf>,
    frames: u32,
}

/// Returns `None` if the user asked for help.
fn parse_options() -> Result<Option<Options>, String> {
    let mut options = Options {
        rom: "roms/kick13.rom".into(),
        disk: None,
        write_protect: false,
        mouse_speed: 0.8,
        sound: true,
        screenshot: None,
        frames: 300,
    };
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        let mut value = || args.next().ok_or(format!("{arg} needs a value"));
        match arg.as_str() {
            "--rom" => options.rom = value()?.into(),
            "--write-protect" => options.write_protect = true,
            "--mouse-speed" => {
                let text = value()?;
                let speed = text.parse().ok().filter(|speed| (0.05..=20.0).contains(speed));
                options.mouse_speed = speed.ok_or(format!("the mouse speed must be from 0.05 to 20, not {text}"))?;
            }
            "--no-sound" => options.sound = false,
            "--screenshot" => options.screenshot = Some(value()?.into()),
            "--frames" => {
                let text = value()?;
                options.frames = text.parse().map_err(|_| format!("not a number of frames: {text}"))?;
            }
            "--help" | "-h" => return Ok(None),
            _ if arg.starts_with('-') => return Err(format!("unknown option {arg}\n\n{USAGE}")),
            _ if options.disk.is_some() => return Err("there is only one disk drive".into()),
            _ => options.disk = Some(arg.into()),
        }
    }
    Ok(Some(options))
}

fn run() -> Result<(), String> {
    let Some(options) = parse_options()? else {
        println!("{USAGE}");
        return Ok(());
    };
    let rom = std::fs::read(&options.rom)
        .map_err(|error| format!("cannot read the Kickstart ROM {}: {error}", options.rom.display()))?;
    let mut machine = Machine::new(&rom).map_err(|error| format!("{}: {error}", options.rom.display()))?;
    let mut drive = DiskFile::new(options.write_protect);
    if let Some(path) = &options.disk {
        drive.insert_set(&mut machine, path)?;
    }
    let Some(path) = options.screenshot else {
        let emulator = Emulator::start(machine, drive, options.sound);
        return window::run(emulator, options.mouse_speed).map_err(|error| error.to_string());
    };

    let start = std::time::Instant::now();
    let mut picture = Picture::new();
    for _ in 0..options.frames {
        machine.run_frame();
        picture.update(&machine.hardware);
    }
    let speed = options.frames as f64 / picture::FRAMES_PER_SECOND / start.elapsed().as_secs_f64();
    println!("{} frames at {speed:.1} times real speed", options.frames);
    picture
        .save(&path)
        .map_err(|error| format!("{}: {error}", path.display()))
}

fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(message) => {
            eprintln!("error: {message}");
            ExitCode::FAILURE
        }
    }
}
