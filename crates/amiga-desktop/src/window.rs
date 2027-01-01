//! The window: shows the picture and passes on what the user does.

use std::error::Error;
use std::num::NonZeroU32;
use std::path::PathBuf;
use std::rc::Rc;
use std::time::{Duration, Instant};

use amiga_core::Joystick;
use softbuffer::{Context, Surface};
use winit::application::ApplicationHandler;
use winit::dpi::{LogicalSize, PhysicalPosition};
use winit::event::{DeviceEvent, DeviceId, ElementState, KeyEvent, MouseButton, MouseScrollDelta, WindowEvent};
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoop};
use winit::keyboard::{Key, KeyCode, PhysicalKey};
use winit::window::{CursorGrabMode, Window, WindowId};

use crate::canvas::Canvas;
use crate::emulator::{Command, Emulator};
use crate::keys::amiga_key;
use crate::menu::{Action, Menu, MenuKey};
use crate::picture::{Picture, Place, HEIGHT, WIDTH};
use crate::settings::Settings;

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
    /// While F12 is down, other keys are commands. On its own it opens the menu,
    /// when it goes up.
    f12: F12,
    /// The mouse belongs to the Amiga.
    captured: bool,
    buttons: [bool; 2],
    menu: Menu,
    menu_open: bool,
    /// The menu closes when the emulator has answered this many commands, if the
    /// last one has worked.
    closes_after: Option<u64>,
    /// The mouse goes back to the Amiga when the menu closes.
    capture_again: bool,
    /// A key that did something in the menu. The Amiga does not get it, even if it
    /// is still down when the menu is closed.
    menu_key: Option<KeyCode>,
    pointer: PhysicalPosition<f64>,
    canvas: Canvas,
    settings: Settings,
    settings_file: Option<PathBuf>,
    /// Mouse movement too small to pass on yet.
    movement: [f64; 2],
    /// Files dropped just now, and the time of the last.
    dropped: Vec<PathBuf>,
    last_drop: Instant,
    screen: Option<(Rc<Window>, Screen)>,
    error: Option<Box<dyn Error>>,
}

pub fn run(
    emulator: Emulator,
    menu: Menu,
    settings: Settings,
    settings_file: Option<PathBuf>,
) -> Result<(), Box<dyn Error>> {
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
        menu,
        menu_open: false,
        closes_after: None,
        capture_again: false,
        menu_key: None,
        pointer: PhysicalPosition::default(),
        canvas: Canvas::new(),
        settings,
        settings_file,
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
        let notice = {
            let shared = self.emulator.screen.lock().unwrap();
            self.picture.copy(&shared.picture);
            shared.notice.then(|| shared.status.clone())
        };
        let (width, height) = (size.width as usize, size.height as usize);
        let mut buffer = surface.buffer_mut()?;
        if self.menu_open {
            self.canvas.dim(&self.picture);
            self.menu.draw(&mut self.canvas, notice.as_deref());
            self.canvas.draw(&mut buffer, width, height);
        } else {
            self.picture.draw(&mut buffer, width, height);
        }
        buffer.present()?;
        Ok(())
    }

    /// Asks for drawing if there is a new picture.
    fn update(&mut self) {
        let (frame, status, done) = {
            let shared = self.emulator.screen.lock().unwrap();
            if self.menu.set_info(&shared.info) {
                self.shown_frame = u64::MAX;
            }
            let answered = self.closes_after.is_some_and(|answers| shared.answers >= answers);
            (shared.frames, shared.status.clone(), answered.then_some(!shared.failed))
        };
        if let Some(worked) = done {
            self.closes_after = None;
            if worked && self.menu_open {
                self.close_menu();
            }
        }
        let Some((window, _)) = &self.screen else { return };
        if frame != self.shown_frame {
            self.shown_frame = frame;
            window.request_redraw();
        }
        let hint = if self.menu_open {
            "paused"
        } else if self.captured {
            "F12: menu, and get the mouse back"
        } else {
            "F12: menu, click: use the mouse"
        };
        let title = format!("Amiga 500 - {status} - {hint}");
        if title != self.title {
            window.set_title(&title);
            // The menu shows messages too.
            window.request_redraw();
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

    fn open_menu(&mut self) {
        self.capture_again = self.captured;
        self.release_all();
        self.menu.open();
        self.menu_open = true;
        self.closes_after = None;
        self.emulator.send(Command::Pause(true));
        self.redraw();
    }

    fn close_menu(&mut self) {
        self.menu_open = false;
        self.emulator.send(Command::Pause(false));
        if self.capture_again {
            self.capture_mouse(true);
        }
        self.redraw();
    }

    fn redraw(&self) {
        if let Some((window, _)) = &self.screen {
            window.request_redraw();
        }
    }

    /// Does what the user chose in the menu, which has changed in any case.
    fn act(&mut self, event_loop: &ActiveEventLoop, action: Option<Action>) {
        self.redraw();
        let Some(action) = action else { return };
        let command = match action {
            Action::Close => return self.close_menu(),
            Action::Quit => return event_loop.exit(),
            Action::Change(settings) => {
                self.settings = settings;
                if let Some(Err(message)) = self.settings_file.as_deref().map(|file| settings.save(file)) {
                    eprintln!("error: {message}");
                }
                Command::Volume(settings.loudness())
            }
            Action::Restart => {
                self.emulator.send(Command::Restart);
                return self.close_menu();
            }
            Action::LoadState => {
                let answers = self.emulator.screen.lock().unwrap().answers;
                self.closes_after = Some(answers + 1);
                Command::LoadState
            }
            Action::Insert(drive, path) => Command::Insert(Some(drive), vec![path]),
            Action::NextDisk(drive) => Command::NextDisk(Some(drive)),
            Action::SaveDisk(drive) => Command::SaveDisk(Some(drive)),
            Action::Eject(drive) => Command::Eject(Some(drive)),
            Action::ConnectSecondDrive => Command::ConnectSecondDrive,
            Action::SaveState => Command::SaveState,
        };
        self.emulator.send(command);
    }

    fn menu_key(&mut self, event_loop: &ActiveEventLoop, event: &KeyEvent, code: KeyCode) {
        let key = match code {
            KeyCode::ArrowUp => MenuKey::Up,
            KeyCode::ArrowDown => MenuKey::Down,
            KeyCode::ArrowLeft => MenuKey::Left,
            KeyCode::ArrowRight => MenuKey::Right,
            KeyCode::PageUp => MenuKey::PageUp,
            KeyCode::PageDown => MenuKey::PageDown,
            KeyCode::Home => MenuKey::Home,
            KeyCode::End => MenuKey::End,
            KeyCode::Backspace => MenuKey::Parent,
            // Holding these down must not do more than one thing.
            KeyCode::Enter | KeyCode::NumpadEnter | KeyCode::Escape | KeyCode::F12 if self.menu_key == Some(code) => {
                return
            }
            KeyCode::Enter | KeyCode::NumpadEnter => MenuKey::Enter,
            KeyCode::Escape => MenuKey::Back,
            KeyCode::F12 => {
                self.menu_key = Some(code);
                return self.close_menu();
            }
            _ => match &event.logical_key {
                Key::Character(text) => match text.chars().next() {
                    Some(letter) => MenuKey::Letter(letter),
                    None => return,
                },
                _ => return,
            },
        };
        self.menu_key = Some(code);
        let action = self.menu.key(key);
        self.act(event_loop, action);
    }

    /// The place on the canvas under the mouse.
    fn pointed(&self) -> Option<[usize; 2]> {
        let size = self.screen.as_ref()?.0.inner_size();
        if size.width == 0 || size.height == 0 {
            return None;
        }
        Place::new(size.width as usize, size.height as usize).find(self.pointer.x, self.pointer.y)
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
                self.f12 = F12::Up;
                return self.open_menu();
            }
            self.f12 = if down { F12::Down } else { F12::Up };
            return;
        }
        if down && self.f12 != F12::Up {
            self.f12 = F12::Used;
            match code {
                KeyCode::KeyS => self.emulator.send(Command::SaveState),
                KeyCode::KeyL => self.emulator.send(Command::LoadState),
                KeyCode::KeyD => self.emulator.send(Command::SaveDisk(None)),
                KeyCode::Digit1 => self.emulator.send(Command::SelectDrive(0)),
                KeyCode::Digit2 => self.emulator.send(Command::SelectDrive(1)),
                _ => {}
            }
            return;
        }
        self.joystick_key(code, down);
        match code {
            KeyCode::End if down => self.emulator.send(Command::NextDisk(None)),
            KeyCode::F11 if down => self.emulator.send(Command::Eject(None)),
            _ => {
                let Some(key) = amiga_key(code) else { return };
                // Two keys can stand for the same Amiga key.
                let down = self.keys_down.iter().any(|&code| amiga_key(code) == Some(key));
                self.emulator.send(Command::Key(key, down));
            }
        }
    }

    /// Without the keyboard the window does not see keys being released.
    fn release_all(&mut self) {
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
                PhysicalKey::Code(code) if event.state == ElementState::Released && self.menu_key == Some(code) => {
                    self.menu_key = None;
                }
                PhysicalKey::Code(code) if self.menu_open => {
                    if event.state == ElementState::Pressed {
                        self.menu_key(event_loop, &event, code);
                    }
                }
                PhysicalKey::Code(code) if !only_from_device(code) && self.menu_key != Some(code) => {
                    self.key(code, event.state == ElementState::Pressed);
                }
                _ => {}
            },
            WindowEvent::CursorMoved { position, .. } if position != self.pointer => {
                self.pointer = position;
                if let Some(place) = self.pointed().filter(|_| self.menu_open) {
                    self.menu.point(place);
                    self.redraw();
                }
            }
            WindowEvent::MouseWheel { delta, .. } if self.menu_open => {
                let up = match delta {
                    MouseScrollDelta::LineDelta(_, y) => y as f64,
                    MouseScrollDelta::PixelDelta(distance) => distance.y,
                };
                if up != 0.0 {
                    self.menu.key(if up > 0.0 { MenuKey::Up } else { MenuKey::Down });
                    self.redraw();
                }
            }
            WindowEvent::MouseInput { state, button, .. } if self.menu_open => {
                if state == ElementState::Pressed && button == MouseButton::Left {
                    if let Some(place) = self.pointed() {
                        let action = self.menu.click(place);
                        self.act(event_loop, action);
                    }
                }
            }
            WindowEvent::MouseInput { state, button, .. } => {
                self.mouse_button(button, state == ElementState::Pressed);
            }
            WindowEvent::Focused(false) => {
                self.release_all();
                self.menu_key = None;
            }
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
                    PhysicalKey::Code(code) if only_from_device(code) && !self.menu_open => {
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
            let total = self.movement[axis] + delta * self.settings.mouse_speed;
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
            self.emulator
                .send(Command::Insert(None, std::mem::take(&mut self.dropped)));
        }
        self.update();
        event_loop.set_control_flow(ControlFlow::WaitUntil(Instant::now() + POLL));
    }
}
