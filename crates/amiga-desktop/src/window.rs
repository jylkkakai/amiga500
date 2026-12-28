//! The window, and running the machine at the right speed.

use std::error::Error;
use std::num::NonZeroU32;
use std::rc::Rc;
use std::time::{Duration, Instant};

use amiga_core::{Joystick, Machine};
use softbuffer::{Context, Surface};
use winit::application::ApplicationHandler;
use winit::dpi::LogicalSize;
use winit::event::{DeviceEvent, DeviceId, ElementState, MouseButton, WindowEvent};
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoop};
use winit::keyboard::{KeyCode, PhysicalKey};
use winit::window::{CursorGrabMode, Window, WindowId};

use crate::disk_file::DiskFile;
use crate::keys::amiga_key;
use crate::picture::{self, FRAMES_PER_SECOND, HEIGHT, WIDTH};
use crate::sound::Sound;

/// After a longer pause than this, the lost time is not caught up.
const MAX_DELAY: Duration = Duration::from_millis(100);

type Screen = Surface<Rc<Window>, Rc<Window>>;

struct App {
    machine: Machine,
    drive: DiskFile,
    sound: Option<Sound>,
    keys_down: Vec<u8>,
    joystick: Joystick,
    /// The mouse belongs to the Amiga.
    captured: bool,
    buttons: [bool; 2],
    mouse_speed: f64,
    /// Mouse movement too small to pass on yet.
    movement: [f64; 2],
    screen: Option<(Rc<Window>, Screen)>,
    next_frame: Instant,
    error: Option<Box<dyn Error>>,
}

pub fn run(machine: Machine, drive: DiskFile, sound: Option<Sound>, mouse_speed: f64) -> Result<(), Box<dyn Error>> {
    let event_loop = EventLoop::new()?;
    let mut app = App {
        machine,
        drive,
        sound,
        keys_down: Vec::new(),
        joystick: Joystick::default(),
        captured: false,
        buttons: [false; 2],
        mouse_speed,
        movement: [0.0; 2],
        screen: None,
        next_frame: Instant::now(),
        error: None,
    };
    event_loop.run_app(&mut app)?;
    app.drive.save(&mut app.machine)?;
    if let Some(gaps) = app.sound.map(|sound| sound.gaps()).filter(|&gaps| gaps > 0) {
        eprintln!("the sound ran out {gaps} times");
    }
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
        let (width, height) = (size.width as usize, size.height as usize);
        let scale = (width as f64 / WIDTH as f64).min(height as f64 / HEIGHT as f64);
        let shown_width = ((WIDTH as f64 * scale) as usize).clamp(1, width);
        let shown_height = ((HEIGHT as f64 * scale) as usize).clamp(1, height);
        let (left, top) = ((width - shown_width) / 2, (height - shown_height) / 2);

        let frame = self.machine.hardware.frame();
        let mut buffer = surface.buffer_mut()?;
        buffer.fill(0);
        for y in 0..shown_height {
            let start = (top + y) * width + left;
            let source_y = y * HEIGHT / shown_height;
            for (x, out) in buffer[start..start + shown_width].iter_mut().enumerate() {
                *out = picture::pixel(frame, x * WIDTH / shown_width, source_y);
            }
        }
        buffer.present()?;
        Ok(())
    }

    fn update_title(&self) {
        if let Some((window, _)) = &self.screen {
            let disk = self.drive.name().unwrap_or("no disk".into());
            let number = self
                .drive
                .number()
                .map_or(String::new(), |(n, of)| format!(" ({n} of {of})"));
            let hint = if self.captured {
                "F12 releases the mouse"
            } else {
                "click to use the mouse"
            };
            window.set_title(&format!("Amiga 500 - {disk}{number} - {hint}"));
        }
    }

    /// Shows a problem that is no reason to stop.
    fn report(&self, result: Result<(), String>) {
        match result {
            Ok(()) => self.update_title(),
            Err(message) => {
                eprintln!("error: {message}");
                if let Some((window, _)) = &self.screen {
                    window.set_title(&format!("Amiga 500 - {message}"));
                }
            }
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
        self.machine.hardware.set_mouse_buttons(false, false);
        self.update_title();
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
        self.machine
            .hardware
            .set_mouse_buttons(self.buttons[0], self.buttons[1]);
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
        self.machine.hardware.set_joystick(self.joystick);
    }

    fn key(&mut self, code: KeyCode, down: bool) {
        self.joystick_key(code, down);
        match code {
            KeyCode::End if down => {
                let result = self.drive.next_disk(&mut self.machine);
                self.report(result);
            }
            KeyCode::F11 if down => {
                let result = self.drive.eject(&mut self.machine);
                self.report(result);
            }
            KeyCode::F12 if down => self.capture_mouse(false),
            _ => {
                let Some(key) = amiga_key(code) else { return };
                self.keys_down.retain(|&other| other != key);
                if down {
                    self.keys_down.push(key);
                }
                self.machine.key(key, down);
            }
        }
    }

    /// Without the keyboard the window does not see keys being released.
    fn lose_focus(&mut self) {
        for key in std::mem::take(&mut self.keys_down) {
            self.machine.key(key, false);
        }
        self.joystick = Joystick::default();
        self.machine.hardware.set_joystick(self.joystick);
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
            Ok(screen) => {
                self.screen = Some(screen);
                self.update_title();
            }
            Err(error) => self.fail(event_loop, error),
        }
        self.next_frame = Instant::now();
    }

    fn window_event(&mut self, event_loop: &ActiveEventLoop, _: WindowId, event: WindowEvent) {
        match event {
            WindowEvent::CloseRequested => event_loop.exit(),
            WindowEvent::KeyboardInput { event, .. } if !event.repeat => {
                if let PhysicalKey::Code(code) = event.physical_key {
                    self.key(code, event.state == ElementState::Pressed);
                }
            }
            WindowEvent::MouseInput { state, button, .. } => {
                self.mouse_button(button, state == ElementState::Pressed);
            }
            WindowEvent::Focused(false) => self.lose_focus(),
            WindowEvent::DroppedFile(path) => {
                let result = self.drive.insert_set(&mut self.machine, &path);
                self.report(result);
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
        let DeviceEvent::MouseMotion { delta: (x, y) } = event else {
            return;
        };
        if !self.captured {
            return;
        }
        let [x, y] = [(0, x), (1, y)].map(|(axis, delta)| {
            let total = self.movement[axis] + delta * self.mouse_speed;
            self.movement[axis] = total.fract();
            total.trunc() as i32
        });
        self.machine.hardware.move_mouse(x, y);
    }

    fn about_to_wait(&mut self, event_loop: &ActiveEventLoop) {
        let now = Instant::now();
        if now >= self.next_frame {
            if now - self.next_frame > MAX_DELAY {
                self.next_frame = now;
            }
            self.machine.run_frame();
            if let Some(sound) = &mut self.sound {
                sound.play(self.machine.hardware.sound());
            }
            if !self.machine.hardware.drive_led() {
                if let Err(message) = self.drive.save(&mut self.machine) {
                    self.report(Err(message));
                }
            }
            self.next_frame += Duration::from_secs_f64(1.0 / FRAMES_PER_SECOND);
            if let Some((window, _)) = &self.screen {
                window.request_redraw();
            }
        }
        event_loop.set_control_flow(ControlFlow::WaitUntil(self.next_frame));
    }
}
