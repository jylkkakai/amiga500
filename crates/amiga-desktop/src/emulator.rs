//! Runs the machine at the right speed, on a thread of its own. Windows can
//! block for a moment, and the sound must not wait for them.

use std::path::PathBuf;
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use amiga_core::{Joystick, Machine};

use crate::drives::Drives;
use crate::menu::Info;
use crate::picture::{Picture, FRAMES_PER_SECOND};
use crate::sound::Sound;

/// After a longer pause than this, the lost time is not caught up.
const MAX_DELAY: Duration = Duration::from_millis(100);
/// How long a message stays in the title.
const NOTICE_TIME: Duration = Duration::from_secs(4);

/// How long a paused emulator sleeps.
const PAUSED_STEP: Duration = Duration::from_millis(50);

/// What the user does. Commands for disks are for a given drive, or for the active
/// one.
pub enum Command {
    Key(u8, bool),
    MouseMove(i32, i32),
    MouseButtons([bool; 2]),
    Joystick(Joystick),
    /// One disk, or the disks for both drives.
    Insert(Option<usize>, Vec<PathBuf>),
    NextDisk(Option<usize>),
    SaveDisk(Option<usize>),
    Eject(Option<usize>),
    ConnectSecondDrive,
    /// The drive in which disks are changed from now on.
    SelectDrive(usize),
    SaveState,
    LoadState,
    Restart,
    Pause(bool),
    /// From 0 to 1.
    Volume(f32),
}

/// What the window shows.
pub struct Screen {
    pub picture: Picture,
    pub frames: u64,
    /// The disk in the drive, or a problem.
    pub status: String,
    /// The status is a message that stays for a moment.
    pub notice: bool,
    /// The last command for a disk or a state did not work.
    pub failed: bool,
    /// How many of those commands have been done.
    pub answers: u64,
    pub info: Info,
}

pub struct Emulator {
    pub screen: Arc<Mutex<Screen>>,
    /// Dropping this ends the thread.
    commands: Sender<Command>,
    thread: JoinHandle<Result<(), String>>,
}

impl Emulator {
    pub fn start(machine: Machine, drives: Drives, sound: bool, volume: f32) -> Emulator {
        let screen = Arc::new(Mutex::new(Screen {
            picture: Picture::new(),
            frames: 0,
            status: drives.status(),
            notice: false,
            failed: false,
            answers: 0,
            info: info(&drives),
        }));
        let (commands, received) = mpsc::channel();
        let shared = screen.clone();
        let thread = thread::spawn(move || {
            let worker = Worker {
                machine,
                drives,
                // A sound stream has to stay on the thread that opened it.
                sound: if sound { open_sound(volume) } else { None },
                screen: shared,
                notice_end: None,
                paused: false,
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
fn open_sound(volume: f32) -> Option<Sound> {
    Sound::new(volume).map_err(|error| eprintln!("no sound: {error}")).ok()
}

fn info(drives: &Drives) -> Info {
    Info {
        drives: [0, 1].map(|number| drives.info(number)),
        second_drive: drives.has_second(),
        has_state: drives.has_state(),
    }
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
    /// The menu is open.
    paused: bool,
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
            if self.paused {
                self.end_notice();
                next_frame = Instant::now() + PAUSED_STEP;
                continue;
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
        self.end_notice();
        let mut screen = self.screen.lock().unwrap();
        screen.picture.update(&self.machine.hardware);
        screen.frames += 1;
    }

    fn end_notice(&mut self) {
        if self.notice_end.is_some_and(|end| Instant::now() >= end) {
            self.report(Ok(()));
        }
    }

    /// Does something with the disks and shows the result.
    fn change_disks(
        &mut self,
        drive: Option<usize>,
        action: impl FnOnce(&mut Drives, &mut Machine) -> Result<(), String>,
    ) {
        let result = self.drives.with(&mut self.machine, drive, action);
        self.report(result);
        self.answer();
    }

    /// Tells the window that a command is done.
    fn answer(&mut self) {
        let info = info(&self.drives);
        let mut screen = self.screen.lock().unwrap();
        screen.info = info;
        screen.answers += 1;
    }

    fn execute(&mut self, command: Command) {
        let hardware = &mut self.machine.hardware;
        match command {
            Command::Key(key, down) => self.machine.key(key, down),
            Command::MouseMove(x, y) => hardware.move_mouse(x, y),
            Command::MouseButtons([left, right]) => hardware.set_mouse_buttons(left, right),
            Command::Joystick(joystick) => hardware.set_joystick(joystick),
            Command::Insert(drive, paths) => {
                self.change_disks(drive, |drives, machine| drives.insert_all(machine, paths));
            }
            Command::NextDisk(drive) => self.change_disks(drive, Drives::next_disk),
            Command::SaveDisk(drive) => self.change_disks(drive, Drives::insert_save_disk),
            Command::Eject(drive) => self.change_disks(drive, Drives::eject),
            Command::ConnectSecondDrive => self.change_disks(Some(1), |_, _| Ok(())),
            Command::SelectDrive(number) => {
                self.change_disks(None, |drives, machine| drives.select(machine, number));
            }
            Command::SaveState => {
                match self.drives.save_state(&mut self.machine) {
                    Ok(()) => self.notice("state saved"),
                    error => self.report(error),
                }
                self.answer();
            }
            Command::LoadState => {
                let result = self.drives.load_state(&mut self.machine);
                self.release_input();
                match result {
                    Ok(()) => self.notice("state loaded"),
                    error => self.report(error),
                }
                self.answer();
            }
            Command::Restart => self.machine.reset(),
            Command::Pause(paused) => {
                self.paused = paused;
                if let Some(sound) = self.sound.as_mut().filter(|_| paused) {
                    sound.pause();
                }
            }
            Command::Volume(volume) => {
                if let Some(sound) = &mut self.sound {
                    sound.set_volume(volume);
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
        self.show(message.into(), true, false);
        self.notice_end = Some(Instant::now() + NOTICE_TIME);
    }

    /// Shows the disk, or for a moment a problem that is no reason to stop.
    fn report(&mut self, result: Result<(), String>) {
        self.notice_end = result.is_err().then(|| Instant::now() + NOTICE_TIME);
        match result {
            Ok(()) => self.show(self.drives.status(), false, false),
            Err(message) => {
                eprintln!("error: {message}");
                self.show(message, true, true);
            }
        }
    }

    fn show(&self, status: String, notice: bool, failed: bool) {
        let mut screen = self.screen.lock().unwrap();
        (screen.status, screen.notice, screen.failed) = (status, notice, failed);
    }
}
