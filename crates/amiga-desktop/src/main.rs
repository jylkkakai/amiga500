//! Desktop front end: `amiga-desktop --rom kick13.rom`.

mod picture;
mod window;

use std::path::PathBuf;
use std::process::ExitCode;

use amiga_core::Machine;

const USAGE: &str = "\
usage: amiga-desktop [options]

  --rom FILE          Kickstart ROM (default: roms/kick13.rom)
  --screenshot FILE   do not open a window; save the picture as PNG instead
  --frames N          how many frames to run before the screenshot (default: 300)
  --help              show this text";

struct Options {
    rom: PathBuf,
    screenshot: Option<PathBuf>,
    frames: u32,
}

/// Returns `None` if the user asked for help.
fn parse_options() -> Result<Option<Options>, String> {
    let mut options = Options {
        rom: "roms/kick13.rom".into(),
        screenshot: None,
        frames: 300,
    };
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        let mut value = || args.next().ok_or(format!("{arg} needs a value"));
        match arg.as_str() {
            "--rom" => options.rom = value()?.into(),
            "--screenshot" => options.screenshot = Some(value()?.into()),
            "--frames" => {
                let text = value()?;
                options.frames = text.parse().map_err(|_| format!("not a number of frames: {text}"))?;
            }
            "--help" | "-h" => return Ok(None),
            _ => return Err(format!("unknown option {arg}\n\n{USAGE}")),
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
    let Some(path) = options.screenshot else {
        return window::run(machine).map_err(|error| error.to_string());
    };

    let start = std::time::Instant::now();
    for _ in 0..options.frames {
        machine.run_frame();
    }
    let speed = options.frames as f64 / picture::FRAMES_PER_SECOND / start.elapsed().as_secs_f64();
    println!("{} frames at {speed:.1} times real speed", options.frames);
    picture::save(machine.hardware.frame(), &path).map_err(|error| format!("{}: {error}", path.display()))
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
