//! Runs the machine at the right speed, on a thread of its own. Windows can
//! block for a moment, and the sound must not wait for them.

use std::path::PathBuf;
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use amiga_core::{Joystick, Machine};

use crate::drives::Drives;
use crate::picture::{Picture, FRAMES_PER_SECOND};
use crate::sound::Sound;

/// After a longer pause than this, the lost time is not caught up.
const MAX_DELAY: Duration = Duration::from_millis(100);
/// How long a message stays in the title.
const NOTICE_TIME: Duration = Duration::from_secs(4);

/// What the user does.
pub enum Command {
    Key(u8, bool),
    MouseMove(i32, i32),
    MouseButtons([bool; 2]),
    Joystick(Joystick),
    /// One disk, or the disks for both drives.
    Insert(Vec<PathBuf>),
    NextDisk,
    SaveDisk,
    Eject,
    /// The drive in which disks are changed from now on.
    SelectDrive(usize),
    SaveState,
    LoadState,
}

/// What the window shows.
pub struct Screen {
    pub picture: Picture,
    pub frames: u64,
    /// The disk in the drive, or a problem.
    pub status: String,
}

pub struct Emulator {
    pub screen: Arc<Mutex<Screen>>,
    /// Dropping this ends the thread.
    commands: Sender<Command>,
    thread: JoinHandle<Result<(), String>>,
}

impl Emulator {
    pub fn start(machine: Machine, drives: Drives, sound: bool) -> Emulator {
        let screen = Arc::new(Mutex::new(Screen {
            picture: Picture::new(),
            frames: 0,
            status: drives.status(),
        }));
        let (commands, received) = mpsc::channel();
        let shared = screen.clone();
        let thread = thread::spawn(move || {
            let worker = Worker {
                machine,
                drives,
                // A sound stream has to stay on the thread that opened it.
                sound: if sound { open_sound() } else { None },
                screen: shared,
                notice_end: None,
            };
            worker.run(received)
        });
        Emulator {
            screen,
            commands,
            thread,
        }
    }

    pub fn send(&self, command: Command) {
        // If the thread has ended, the window notices by itself.
        let _ = self.commands.send(command);
    }

    pub fn has_ended(&self) -> bool {
        self.thread.is_finished()
    }

    /// Stops and saves the disk.
    pub fn stop(self) -> Result<(), String> {
        drop(self.commands);
        self.thread
            .join()
            .unwrap_or_else(|_| Err("the emulator has crashed".into()))
    }
}

/// The emulator is still useful without sound.
fn open_sound() -> Option<Sound> {
    Sound::new().map_err(|error| eprintln!("no sound: {error}")).ok()
}

/// Windows normally wakes a thread up to 16 milliseconds late, which is most of
/// a frame. This asks for one millisecond, until the program ends.
#[cfg(windows)]
fn use_precise_timer() {
    #[link(name = "winmm")]
    extern "system" {
        fn timeBeginPeriod(milliseconds: u32) -> u32;
    }
    // SAFETY: it takes a number and has no other conditions.
    unsafe { timeBeginPeriod(1) };
}

#[cfg(not(windows))]
fn use_precise_timer() {}

struct Worker {
    machine: Machine,
    drives: Drives,
    sound: Option<Sound>,
    screen: Arc<Mutex<Screen>>,
    /// When the title shows the disk again.
    notice_end: Option<Instant>,
}

impl Worker {
    fn run(mut self, commands: Receiver<Command>) -> Result<(), String> {
        use_precise_timer();
        let mut next_frame = Instant::now();
        loop {
            match commands.recv_timeout(next_frame.saturating_duration_since(Instant::now())) {
                Ok(command) => {
                    self.execute(command);
                    continue;
                }
                Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => break,
            }
            next_frame = next_frame.max(Instant::now() - MAX_DELAY) + Duration::from_secs_f64(1.0 / FRAMES_PER_SECOND);
            self.run_frame();
        }
        if let Some(gaps) = self.sound.map(|sound| sound.gaps()).filter(|&gaps| gaps > 0) {
            eprintln!("the sound ran out {gaps} times");
        }
        self.drives.save(&mut self.machine)
    }

    fn run_frame(&mut self) {
        self.machine.run_frame();
        if let Some(sound) = &mut self.sound {
            sound.play(self.machine.hardware.sound());
        }
        if let Err(message) = self.drives.save_at_rest(&mut self.machine) {
            self.report(Err(message));
        }
        if self.notice_end.is_some_and(|end| Instant::now() >= end) {
            self.report(Ok(()));
        }
        let mut screen = self.screen.lock().unwrap();
        screen.picture.update(&self.machine.hardware);
        screen.frames += 1;
    }

    fn execute(&mut self, command: Command) {
        let hardware = &mut self.machine.hardware;
        match command {
            Command::Key(key, down) => self.machine.key(key, down),
            Command::MouseMove(x, y) => hardware.move_mouse(x, y),
            Command::MouseButtons([left, right]) => hardware.set_mouse_buttons(left, right),
            Command::Joystick(joystick) => hardware.set_joystick(joystick),
            Command::Insert(paths) => {
                let result = self.drives.insert_all(&mut self.machine, paths);
                self.report(result);
            }
            Command::NextDisk => {
                let result = self.drives.next_disk(&mut self.machine);
                self.report(result);
            }
            Command::SaveDisk => {
                let result = self.drives.insert_save_disk(&mut self.machine);
                self.report(result);
            }
            Command::Eject => {
                let result = self.drives.eject(&mut self.machine);
                self.report(result);
            }
            Command::SelectDrive(number) => {
                let result = self.drives.select(&mut self.machine, number);
                self.report(result);
            }
            Command::SaveState => match self.drives.save_state(&mut self.machine) {
                Ok(()) => self.notice("state saved"),
                error => self.report(error),
            },
            Command::LoadState => {
                let result = self.drives.load_state(&mut self.machine);
                self.release_input();
                match result {
                    Ok(()) => self.notice("state loaded"),
                    error => self.report(error),
                }
            }
        }
    }

    /// Nobody holds the keys any more that were down in a saved state.
    fn release_input(&mut self) {
        for key in 0..0x80 {
            self.machine.key(key, false);
        }
        self.machine.hardware.set_joystick(Joystick::default());
        self.machine.hardware.set_mouse_buttons(false, false);
    }

    /// Shows a message for a moment.
    fn notice(&mut self, message: &str) {
        self.screen.lock().unwrap().status = message.into();
        self.notice_end = Some(Instant::now() + NOTICE_TIME);
    }

    /// Shows the disk, or for a moment a problem that is no reason to stop.
    fn report(&mut self, result: Result<(), String>) {
        self.notice_end = result.is_err().then(|| Instant::now() + NOTICE_TIME);
        self.screen.lock().unwrap().status = match result {
            Ok(()) => self.drives.status(),
            Err(message) => {
                eprintln!("error: {message}");
                message
            }
        };
    }
}
