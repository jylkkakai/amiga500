//! The part of a frame that a monitor shows.

use std::fs::File;
use std::io::{self, BufWriter};
use std::path::Path;

use amiga_core::FRAME_WIDTH;

/// PAL without interlace: 7.09379 MHz / 2 / 227 colour clocks / 313 lines.
pub const FRAMES_PER_SECOND: f64 = 7_093_790.0 / 2.0 / 227.0 / 313.0;

const LEFT: usize = 0x5c * 2;
const TOP: usize = 26;
const LINES: usize = 286;
pub const WIDTH: usize = FRAME_WIDTH - LEFT;
/// Each line is shown twice, so that pixels are about square.
pub const HEIGHT: usize = LINES * 2;

/// Colour of a visible pixel as 0RGB with eight bits per channel.
pub fn pixel(frame: &[u16], x: usize, y: usize) -> u32 {
    let color = frame[(TOP + y / 2) * FRAME_WIDTH + LEFT + x] as u32;
    let spread = (color & 0xf00) << 8 | (color & 0x0f0) << 4 | color & 0x00f;
    spread * 0x11
}

pub fn save(frame: &[u16], path: &Path) -> io::Result<()> {
    let mut encoder = png::Encoder::new(BufWriter::new(File::create(path)?), WIDTH as u32, HEIGHT as u32);
    encoder.set_color(png::ColorType::Rgb);
    let pixels: Vec<u8> = (0..HEIGHT)
        .flat_map(|y| (0..WIDTH).map(move |x| (x, y)))
        .flat_map(|(x, y)| {
            let [_, r, g, b] = pixel(frame, x, y).to_be_bytes();
            [r, g, b]
        })
        .collect();
    let mut writer = encoder.write_header()?;
    writer.write_image_data(&pixels)?;
    writer.finish()?;
    Ok(())
}
