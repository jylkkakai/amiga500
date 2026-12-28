//! The window, and running the machine at the right speed.

use std::error::Error;
use std::num::NonZeroU32;
use std::rc::Rc;
use std::time::{Duration, Instant};

use amiga_core::Machine;
use softbuffer::{Context, Surface};
use winit::application::ApplicationHandler;
use winit::dpi::LogicalSize;
use winit::event::WindowEvent;
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoop};
use winit::window::{Window, WindowId};

use crate::picture::{self, FRAMES_PER_SECOND, HEIGHT, WIDTH};

/// After a longer pause than this, the lost time is not caught up.
const MAX_DELAY: Duration = Duration::from_millis(100);

type Screen = Surface<Rc<Window>, Rc<Window>>;

struct App {
    machine: Machine,
    screen: Option<(Rc<Window>, Screen)>,
    next_frame: Instant,
    error: Option<Box<dyn Error>>,
}

pub fn run(machine: Machine) -> Result<(), Box<dyn Error>> {
    let event_loop = EventLoop::new()?;
    let mut app = App {
        machine,
        screen: None,
        next_frame: Instant::now(),
        error: None,
    };
    event_loop.run_app(&mut app)?;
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
        self.next_frame = Instant::now();
    }

    fn window_event(&mut self, event_loop: &ActiveEventLoop, _: WindowId, event: WindowEvent) {
        match event {
            WindowEvent::CloseRequested => event_loop.exit(),
            WindowEvent::RedrawRequested => {
                if let Err(error) = self.draw() {
                    self.fail(event_loop, error);
                }
            }
            _ => {}
        }
    }

    fn about_to_wait(&mut self, event_loop: &ActiveEventLoop) {
        let now = Instant::now();
        if now >= self.next_frame {
            if now - self.next_frame > MAX_DELAY {
                self.next_frame = now;
            }
            self.machine.run_frame();
            self.next_frame += Duration::from_secs_f64(1.0 / FRAMES_PER_SECOND);
            if let Some((window, _)) = &self.screen {
                window.request_redraw();
            }
        }
        event_loop.set_control_flow(ControlFlow::WaitUntil(self.next_frame));
    }
}
