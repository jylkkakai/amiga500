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
        let field = if self.interlaced { y & 1 } else { self.newest() };
        let color = self.fields[field][(TOP + y / 2) * FRAME_WIDTH + LEFT + x] as u32;
        let spread = (color & 0xf00) << 8 | (color & 0x0f0) << 4 | color & 0x00f;
        spread * 0x11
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

#[cfg(test)]
mod tests {
    use super::*;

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
