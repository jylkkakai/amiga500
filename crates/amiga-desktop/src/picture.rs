//! The part of a frame that a monitor shows.

use std::fs::File;
use std::io::{self, BufWriter};
use std::path::Path;

use amiga_core::{Hardware, FRAME_HEIGHT, FRAME_START, FRAME_WIDTH};

/// PAL without interlace: 7.09379 MHz / 2 / 227 colour clocks / 313 lines.
pub const FRAMES_PER_SECOND: f64 = 7_093_790.0 / 2.0 / 227.0 / 313.0;

/// 376 low resolution pixels, with a normal display in the middle.
const LEFT: usize = 101 * 2 - FRAME_START;
const TOP: usize = 26;
const LINES: usize = 286;
pub const WIDTH: usize = 376 * 2;
/// Two rows for each line, so that pixels are about square.
pub const HEIGHT: usize = LINES * 2;

/// Where the picture is in a window: as large as fits, without changing its shape.
pub struct Place {
    pub left: usize,
    pub top: usize,
    pub width: usize,
    pub height: usize,
}

impl Place {
    /// For a window of this size.
    pub fn new(width: usize, height: usize) -> Place {
        let scale = (width as f64 / WIDTH as f64).min(height as f64 / HEIGHT as f64);
        let shown_width = ((WIDTH as f64 * scale) as usize).clamp(1, width);
        let shown_height = ((HEIGHT as f64 * scale) as usize).clamp(1, height);
        Place {
            left: (width - shown_width) / 2,
            top: (height - shown_height) / 2,
            width: shown_width,
            height: shown_height,
        }
    }

    /// The pixel of the picture at a position in the window.
    pub fn find(&self, x: f64, y: f64) -> Option<[usize; 2]> {
        let x = (x - self.left as f64) * WIDTH as f64 / self.width as f64;
        let y = (y - self.top as f64) * HEIGHT as f64 / self.height as f64;
        let inside = (0.0..WIDTH as f64).contains(&x) && (0.0..HEIGHT as f64).contains(&y);
        inside.then_some([x as usize, y as usize])
    }
}

/// What is on the screen: one frame with every line shown twice, or the last
/// two frames together if they are interlaced.
pub struct Picture {
    /// The upper and the lower line of each pair.
    fields: [Vec<u16>; 2],
    interlaced: bool,
    long: bool,
}

impl Picture {
    pub fn new() -> Picture {
        let black = vec![0; FRAME_WIDTH * FRAME_HEIGHT];
        Picture {
            fields: [black.clone(), black],
            interlaced: false,
            long: true,
        }
    }

    /// Becomes the same as another picture, without new memory.
    pub fn copy(&mut self, other: &Picture) {
        for (field, other) in self.fields.iter_mut().zip(&other.fields) {
            field.copy_from_slice(other);
        }
        self.interlaced = other.interlaced;
        self.long = other.long;
    }

    /// Takes over the frame that has just been completed.
    pub fn update(&mut self, hardware: &Hardware) {
        self.add(hardware.frame(), hardware.frame_is_long());
    }

    fn add(&mut self, frame: &[u16], long: bool) {
        self.interlaced = long != self.long;
        self.long = long;
        self.fields[self.newest()].copy_from_slice(frame);
    }

    fn newest(&self) -> usize {
        !self.long as usize
    }

    /// Colour of a visible pixel as 0RGB with eight bits per channel.
    pub fn pixel(&self, x: usize, y: usize) -> u32 {
        rgb(self.row(y)[x])
    }

    fn row(&self, y: usize) -> &[u16] {
        let field = if self.interlaced { y & 1 } else { self.newest() };
        &self.fields[field][(TOP + y / 2) * FRAME_WIDTH + LEFT..][..WIDTH]
    }

    /// Fills a window of this size, with black around the picture.
    pub fn draw(&self, buffer: &mut [u32], width: usize, height: usize) {
        let Place {
            left,
            top,
            width: shown_width,
            height: shown_height,
        } = Place::new(width, height);
        let columns: Vec<usize> = (0..shown_width).map(|x| x * WIDTH / shown_width).collect();

        let (above, rest) = buffer.split_at_mut(top * width);
        let (shown, below) = rest.split_at_mut(shown_height * width);
        above.fill(0);
        below.fill(0);
        let mut done = None;
        for y in 0..shown_height {
            let source = y * HEIGHT / shown_height;
            // Most rows of a large window repeat the one above. Without
            // interlace, so do the two rows of each line.
            let source = if self.interlaced { source } else { source & !1 };
            let start = y * width;
            if done == Some(source) {
                shown.copy_within(start - width..start, start);
                continue;
            }
            done = Some(source);
            let line = self.row(source);
            let out = &mut shown[start..][..width];
            out[..left].fill(0);
            out[left + shown_width..].fill(0);
            for (out, &x) in out[left..].iter_mut().zip(&columns) {
                *out = rgb(line[x]);
            }
        }
    }

    pub fn save(&self, path: &Path) -> io::Result<()> {
        let mut encoder = png::Encoder::new(BufWriter::new(File::create(path)?), WIDTH as u32, HEIGHT as u32);
        encoder.set_color(png::ColorType::Rgb);
        let pixels: Vec<u8> = (0..HEIGHT)
            .flat_map(|y| (0..WIDTH).map(move |x| (x, y)))
            .flat_map(|(x, y)| {
                let [_, r, g, b] = self.pixel(x, y).to_be_bytes();
                [r, g, b]
            })
            .collect();
        let mut writer = encoder.write_header()?;
        writer.write_image_data(&pixels)?;
        writer.finish()?;
        Ok(())
    }
}

/// From 12-bit colour to eight bits per channel.
fn rgb(color: u16) -> u32 {
    let color = color as u32;
    let spread = (color & 0xf00) << 8 | (color & 0x0f0) << 4 | color & 0x00f;
    spread * 0x11
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn windows_of_all_shapes_show_the_right_pixels() {
        let noise = |seed: u32| -> Vec<u16> {
            (0..(FRAME_WIDTH * FRAME_HEIGHT) as u32)
                .map(|i| (i.wrapping_mul(seed) >> 13) as u16 & 0xfff)
                .collect()
        };
        let mut picture = Picture::new();
        for long in [true, true, false] {
            picture.add(&noise(0x9e37_79b1 + long as u32), long);
            for (width, height) in [(752, 572), (1600, 700), (500, 900), (1, 1), (3, 400)] {
                let mut buffer = vec![1; width * height];
                picture.draw(&mut buffer, width, height);
                let scale = (width as f64 / WIDTH as f64).min(height as f64 / HEIGHT as f64);
                let shown = [WIDTH, HEIGHT].map(|size| ((size as f64 * scale) as usize).max(1));
                let start = [(width - shown[0]) / 2, (height - shown[1]) / 2];
                for (i, &color) in buffer.iter().enumerate() {
                    let (x, y) = ((i % width).wrapping_sub(start[0]), (i / width).wrapping_sub(start[1]));
                    let expected = if x < shown[0] && y < shown[1] {
                        picture.pixel(x * WIDTH / shown[0], y * HEIGHT / shown[1])
                    } else {
                        0
                    };
                    assert_eq!(color, expected, "{width}x{height}, pixel {i}");
                }
            }
        }
    }

    #[test]
    fn interlaced_frames_are_shown_together() {
        let [red, blue] = [0xf00, 0x00f].map(|color| vec![color; FRAME_WIDTH * FRAME_HEIGHT]);
        let rows = |picture: &Picture| [0, 1, 2].map(|y| picture.pixel(0, y));
        let mut picture = Picture::new();
        picture.add(&red, true);
        assert_eq!(rows(&picture), [0xff0000; 3]);
        picture.add(&blue, false);
        assert_eq!(rows(&picture), [0xff0000, 0x0000ff, 0xff0000]);
        picture.add(&red, true);
        assert_eq!(rows(&picture), [0xff0000, 0x0000ff, 0xff0000]);
        picture.add(&blue, true);
        assert_eq!(rows(&picture), [0x0000ff; 3], "back to normal");
        picture.add(&red, false);
        picture.add(&blue, false);
        assert_eq!(rows(&picture), [0x0000ff; 3], "short frames alone are not interlaced");
    }
}
