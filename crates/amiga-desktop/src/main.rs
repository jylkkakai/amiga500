//! Desktop front end: `amiga-desktop --rom kick13.rom disk.adf`.

mod canvas;
mod disk_file;
mod drives;
mod emulator;
mod keys;
mod menu;
mod picture;
mod settings;
mod sound;
mod window;

use std::path::PathBuf;
use std::process::ExitCode;

use amiga_core::Machine;
use drives::Drives;
use emulator::Emulator;
use menu::Menu;
use picture::Picture;
use settings::{settings_path, Settings, MOUSE_SPEEDS};

const USAGE: &str = "\
usage: amiga-desktop [options] [disk.adf [disk for the second drive]]

Changes to a disk are saved next to it, as disk.changed.adf, and used the next
time. The original file is never written to. States are saved as disk.state.

  --rom FILE          Kickstart ROM (default: roms/kick13.rom, here or
                      next to this program)
  --write-protect     do not let the Amiga write to the disk
  --second-drive      connect the drive DF1, also without a disk
  --mouse-speed N     higher is faster (default: as set in the menu)
  --no-sound          stay silent
  --screenshot FILE   do not open a window; save the picture as PNG instead
  --frames N          how many frames to run before the screenshot (default: 300)
  --help              show this text

In the window:
  F12                 open the menu, which can do most of this, or close it;
                      this also gets the mouse back
  drop a disk file    insert that disk (ADF or DMS)
  End                 next disk, if there are Game A.adf, Game B.adf and so on
  arrows, right Ctrl  joystick and its button, besides being Amiga keys
  click               give the mouse to the Amiga
  F11                 eject the disk
  F12+2, F12+1        change disks in the second drive DF1, or in DF0 again
  F12+S, F12+L        save the state of the game, or go back to it
  F12+D               insert a save disk, which is made the first time
  Windows and Menu    left and right Amiga key (or Page Up and Page Down)";

struct Options {
    rom: Option<PathBuf>,
    disks: Vec<PathBuf>,
    second_drive: bool,
    write_protect: bool,
    mouse_speed: Option<f64>,
    sound: bool,
    screenshot: Option<PathBuf>,
    frames: u32,
}

/// Returns `None` if the user asked for help.
fn parse_options() -> Result<Option<Options>, String> {
    let mut options = Options {
        rom: None,
        disks: Vec::new(),
        second_drive: false,
        write_protect: false,
        mouse_speed: None,
        sound: true,
        screenshot: None,
        frames: 300,
    };
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        let mut value = || args.next().ok_or(format!("{arg} needs a value"));
        match arg.as_str() {
            "--rom" => options.rom = Some(value()?.into()),
            "--write-protect" => options.write_protect = true,
            "--second-drive" => options.second_drive = true,
            "--mouse-speed" => {
                let text = value()?;
                let speed = text.parse().ok().filter(|speed| MOUSE_SPEEDS.contains(speed));
                let speed = speed.ok_or(format!("the mouse speed must be from 0.05 to 20, not {text}"))?;
                options.mouse_speed = Some(speed);
            }
            "--no-sound" => options.sound = false,
            "--screenshot" => options.screenshot = Some(value()?.into()),
            "--frames" => {
                let text = value()?;
                options.frames = text.parse().map_err(|_| format!("not a number of frames: {text}"))?;
            }
            "--help" | "-h" => return Ok(None),
            _ if arg.starts_with('-') => return Err(format!("unknown option {arg}\n\n{USAGE}")),
            _ => options.disks.push(arg.into()),
        }
    }
    Ok(Some(options))
}

const ROM: &str = "roms/kick13.rom";

/// Looks for a file or folder that belongs to this program. The folder that a program starts in is another
/// one when a disk is dropped on its icon, so this also looks next to the program
/// and in the folders around it, which is where it is when built from the source.
fn find(name: &str) -> Option<PathBuf> {
    let program = std::env::current_exe().unwrap_or_default();
    let around = program.ancestors().skip(1).map(|folder| folder.join(name));
    let mut places = std::iter::once(PathBuf::from(name)).chain(around);
    places.find(|place| place.exists())
}

fn find_rom() -> Result<PathBuf, String> {
    let program = std::env::current_exe().unwrap_or_default();
    find(ROM).ok_or(format!(
        "there is no Kickstart ROM.\n\n\
         The emulator needs a Kickstart 1.3 ROM from an Amiga 500, which cannot be\n\
         included. Save yours as {}",
        program.with_file_name("roms").join("kick13.rom").display()
    ))
}

/// Keeps the message on the screen if the console closes with this program, as
/// it does after a double click.
#[cfg(windows)]
fn wait_for_reader() {
    #[link(name = "kernel32")]
    extern "system" {
        fn GetConsoleProcessList(list: *mut u32, len: u32) -> u32;
    }
    let mut list = [0; 2];
    // SAFETY: the function writes at most the two numbers there is room for.
    if unsafe { GetConsoleProcessList(list.as_mut_ptr(), 2) } == 1 {
        eprintln!("\nPress Enter to close this window.");
        let _ = std::io::stdin().read_line(&mut String::new());
    }
}

fn run() -> Result<(), String> {
    let Some(options) = parse_options()? else {
        println!("{USAGE}");
        return Ok(());
    };
    let path = options.rom.map_or_else(find_rom, Ok)?;
    let rom =
        std::fs::read(&path).map_err(|error| format!("cannot read the Kickstart ROM {}: {error}", path.display()))?;
    let mut machine = Machine::new(&rom).map_err(|error| format!("{}: {error}", path.display()))?;
    let mut drives = Drives::new(options.write_protect);
    if options.second_drive {
        drives.connect_second(&mut machine);
    }
    drives.insert_all(&mut machine, options.disks)?;
    let Some(path) = options.screenshot else {
        let file = settings_path();
        let mut settings = file.as_deref().map_or_else(Settings::default, Settings::load);
        settings.mouse_speed = options.mouse_speed.unwrap_or(settings.mouse_speed);
        let menu = Menu::new(find("disks").unwrap_or(".".into()), settings);
        let emulator = Emulator::start(machine, drives, options.sound, settings.loudness());
        return window::run(emulator, menu, settings, file).map_err(|error| error.to_string());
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
            #[cfg(windows)]
            wait_for_reader();
            ExitCode::FAILURE
        }
    }
}
