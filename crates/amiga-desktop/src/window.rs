//! The window: shows the picture and passes on what the user does.

use std::error::Error;
use std::num::NonZeroU32;
use std::path::PathBuf;
use std::rc::Rc;
use std::time::{Duration, Instant};

use amiga_core::Joystick;
use softbuffer::{Context, Surface};
use winit::application::ApplicationHandler;
use winit::dpi::LogicalSize;
use winit::event::{DeviceEvent, DeviceId, ElementState, MouseButton, WindowEvent};
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoop};
use winit::keyboard::{KeyCode, PhysicalKey};
use winit::window::{CursorGrabMode, Window, WindowId};

use crate::emulator::{Command, Emulator};
use crate::keys::amiga_key;
use crate::picture::{Picture, HEIGHT, WIDTH};

/// How often to look for a new picture.
const POLL: Duration = Duration::from_millis(4);

/// Files that are dropped together come one by one, with no more than this between
/// them.
const DROP_TIME: Duration = Duration::from_millis(100);

type Screen = Surface<Rc<Window>, Rc<Window>>;

#[derive(Clone, Copy, PartialEq)]
enum F12 {
    Up,
    Down,
    /// Another key was pressed with it.
    Used,
}

struct App {
    emulator: Emulator,
    /// The picture and the title that the window has now.
    shown_frame: u64,
    title: String,
    /// The picture being drawn.
    picture: Picture,
    keys_down: Vec<KeyCode>,
    joystick: Joystick,
    /// While F12 is down, other keys are commands. On its own it releases the
    /// mouse, when it goes up.
    f12: F12,
    /// The mouse belongs to the Amiga.
    captured: bool,
    buttons: [bool; 2],
    mouse_speed: f64,
    /// Mouse movement too small to pass on yet.
    movement: [f64; 2],
    /// Files dropped just now, and the time of the last.
    dropped: Vec<PathBuf>,
    last_drop: Instant,
    screen: Option<(Rc<Window>, Screen)>,
    error: Option<Box<dyn Error>>,
}

pub fn run(emulator: Emulator, mouse_speed: f64) -> Result<(), Box<dyn Error>> {
    let event_loop = EventLoop::new()?;
    let mut app = App {
        emulator,
        shown_frame: 0,
        title: String::new(),
        picture: Picture::new(),
        keys_down: Vec::new(),
        joystick: Joystick::default(),
        f12: F12::Up,
        captured: false,
        buttons: [false; 2],
        mouse_speed,
        movement: [0.0; 2],
        dropped: Vec::new(),
        last_drop: Instant::now(),
        screen: None,
        error: None,
    };
    event_loop.run_app(&mut app)?;
    app.emulator.stop()?;
    app.error.map_or(Ok(()), Err)
}

fn open_window(event_loop: &ActiveEventLoop) -> Result<(Rc<Window>, Screen), Box<dyn Error>> {
    let size = LogicalSize::new(WIDTH as f64, HEIGHT as f64);
    let attributes = Window::default_attributes()
        .with_title("Amiga 500")
        .with_inner_size(size);
    let window = Rc::new(event_loop.create_window(attributes)?);
    let context = Context::new(window.clone())?;
    let surface = Surface::new(&context, window.clone())?;
    Ok((window, surface))
}

/// Windows does not tell a window about one Shift key going up while the other
/// is down. The keyboard itself does, and pinball games need both.
fn only_from_device(code: KeyCode) -> bool {
    cfg!(windows) && matches!(code, KeyCode::ShiftLeft | KeyCode::ShiftRight)
}

impl App {
    /// Draws the last frame as large as fits, without changing its shape.
    fn draw(&mut self) -> Result<(), Box<dyn Error>> {
        let Some((window, surface)) = &mut self.screen else {
            return Ok(());
        };
        let size = window.inner_size();
        let (Some(width), Some(height)) = (NonZeroU32::new(size.width), NonZeroU32::new(size.height)) else {
            return Ok(());
        };
        surface.resize(width, height)?;
        // Drawing takes a while, and the emulator must not wait for it.
        self.picture.copy(&self.emulator.screen.lock().unwrap().picture);
        let mut buffer = surface.buffer_mut()?;
        self.picture
            .draw(&mut buffer, size.width as usize, size.height as usize);
        buffer.present()?;
        Ok(())
    }

    /// Asks for drawing if there is a new picture.
    fn update(&mut self) {
        let Some((window, _)) = &self.screen else { return };
        let (frame, status) = {
            let shared = self.emulator.screen.lock().unwrap();
            (shared.frames, shared.status.clone())
        };
        if frame != self.shown_frame {
            self.shown_frame = frame;
            window.request_redraw();
        }
        let hint = if self.captured {
            "F12 releases the mouse"
        } else {
            "click to use the mouse"
        };
        let title = format!("Amiga 500 - {status} - {hint}");
        if title != self.title {
            window.set_title(&title);
            self.title = title;
        }
    }

    fn capture_mouse(&mut self, capture: bool) {
        let Some((window, _)) = &self.screen else { return };
        let grabbed = if capture {
            // Not every system has both ways.
            window
                .set_cursor_grab(CursorGrabMode::Locked)
                .or_else(|_| window.set_cursor_grab(CursorGrabMode::Confined))
        } else {
            window.set_cursor_grab(CursorGrabMode::None)
        };
        if let Err(error) = grabbed {
            eprintln!("cannot capture the mouse: {error}");
        }
        window.set_cursor_visible(!capture);
        self.captured = capture;
        self.buttons = [false; 2];
        self.emulator.send(Command::MouseButtons(self.buttons));
    }

    fn mouse_button(&mut self, button: MouseButton, down: bool) {
        if !self.captured {
            if down && button == MouseButton::Left {
                self.capture_mouse(true);
            }
            return;
        }
        match button {
            MouseButton::Left => self.buttons[0] = down,
            MouseButton::Right => self.buttons[1] = down,
            _ => return,
        }
        self.emulator.send(Command::MouseButtons(self.buttons));
    }

    /// The joystick keys also reach the Amiga keyboard.
    fn joystick_key(&mut self, code: KeyCode, down: bool) {
        let switch = match code {
            KeyCode::ArrowUp => &mut self.joystick.up,
            KeyCode::ArrowDown => &mut self.joystick.down,
            KeyCode::ArrowLeft => &mut self.joystick.left,
            KeyCode::ArrowRight => &mut self.joystick.right,
            KeyCode::ControlRight => &mut self.joystick.fire,
            _ => return,
        };
        *switch = down;
        self.emulator.send(Command::Joystick(self.joystick));
    }

    fn key(&mut self, code: KeyCode, down: bool) {
        // A key that is held down repeats. The system's own word for that is no
        // use: Windows calls the right Control key a repeat of the left one.
        if self.keys_down.contains(&code) == down {
            return;
        }
        if down {
            self.keys_down.push(code);
        } else {
            self.keys_down.retain(|&other| other != code);
        }
        if code == KeyCode::F12 {
            if !down && self.f12 == F12::Down {
                self.capture_mouse(false);
            }
            self.f12 = if down { F12::Down } else { F12::Up };
            return;
        }
        if down && self.f12 != F12::Up {
            self.f12 = F12::Used;
            match code {
                KeyCode::KeyS => self.emulator.send(Command::SaveState),
                KeyCode::KeyL => self.emulator.send(Command::LoadState),
                KeyCode::KeyD => self.emulator.send(Command::SaveDisk),
                KeyCode::Digit1 => self.emulator.send(Command::SelectDrive(0)),
                KeyCode::Digit2 => self.emulator.send(Command::SelectDrive(1)),
                _ => {}
            }
            return;
        }
        self.joystick_key(code, down);
        match code {
            KeyCode::End if down => self.emulator.send(Command::NextDisk),
            KeyCode::F11 if down => self.emulator.send(Command::Eject),
            _ => {
                let Some(key) = amiga_key(code) else { return };
                // Two keys can stand for the same Amiga key.
                let down = self.keys_down.iter().any(|&code| amiga_key(code) == Some(key));
                self.emulator.send(Command::Key(key, down));
            }
        }
    }

    /// Without the keyboard the window does not see keys being released.
    fn lose_focus(&mut self) {
        let keys = std::mem::take(&mut self.keys_down);
        for key in keys.into_iter().filter_map(amiga_key) {
            self.emulator.send(Command::Key(key, false));
        }
        self.f12 = F12::Up;
        self.joystick = Joystick::default();
        self.emulator.send(Command::Joystick(self.joystick));
        if self.captured {
            self.capture_mouse(false);
        }
    }

    fn fail(&mut self, event_loop: &ActiveEventLoop, error: Box<dyn Error>) {
        self.error = Some(error);
        event_loop.exit();
    }
}

impl ApplicationHandler for App {
    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        match open_window(event_loop) {
            Ok(screen) => self.screen = Some(screen),
            Err(error) => self.fail(event_loop, error),
        }
    }

    fn window_event(&mut self, event_loop: &ActiveEventLoop, _: WindowId, event: WindowEvent) {
        match event {
            WindowEvent::CloseRequested => event_loop.exit(),
            WindowEvent::KeyboardInput { event, .. } => match event.physical_key {
                PhysicalKey::Code(code) if !only_from_device(code) => {
                    self.key(code, event.state == ElementState::Pressed);
                }
                _ => {}
            },
            WindowEvent::MouseInput { state, button, .. } => {
                self.mouse_button(button, state == ElementState::Pressed);
            }
            WindowEvent::Focused(false) => self.lose_focus(),
            WindowEvent::DroppedFile(path) => {
                self.dropped.push(path);
                self.last_drop = Instant::now();
            }
            WindowEvent::RedrawRequested => {
                if let Err(error) = self.draw() {
                    self.fail(event_loop, error);
                }
            }
            _ => {}
        }
    }

    fn device_event(&mut self, _: &ActiveEventLoop, _: DeviceId, event: DeviceEvent) {
        let (x, y) = match event {
            DeviceEvent::MouseMotion { delta } => delta,
            DeviceEvent::Key(event) => {
                match event.physical_key {
                    PhysicalKey::Code(code) if only_from_device(code) => {
                        self.key(code, event.state == ElementState::Pressed);
                    }
                    _ => {}
                }
                return;
            }
            _ => return,
        };
        if !self.captured {
            return;
        }
        let [x, y] = [(0, x), (1, y)].map(|(axis, delta)| {
            let total = self.movement[axis] + delta * self.mouse_speed;
            self.movement[axis] = total.fract();
            total.trunc() as i32
        });
        self.emulator.send(Command::MouseMove(x, y));
    }

    fn about_to_wait(&mut self, event_loop: &ActiveEventLoop) {
        if self.emulator.has_ended() {
            event_loop.exit();
        }
        if !self.dropped.is_empty() && self.last_drop.elapsed() >= DROP_TIME {
            self.emulator.send(Command::Insert(std::mem::take(&mut self.dropped)));
        }
        self.update();
        event_loop.set_control_flow(ControlFlow::WaitUntil(Instant::now() + POLL));
    }
}
