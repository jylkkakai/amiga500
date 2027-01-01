//! A picture of fixed size for the menu, with text, over the picture of the
//! Amiga.

use font8x8::{UnicodeFonts, BASIC_FONTS, LATIN_FONTS};

use crate::picture::{Picture, Place, HEIGHT, WIDTH};

/// Size of a letter. Like those of Workbench, they are twice as high as wide.
pub const LETTER: [usize; 2] = [8, 16];

pub struct Canvas {
    pixels: Vec<u32>,
}

impl Canvas {
    pub fn new() -> Canvas {
        Canvas {
            pixels: vec![0; WIDTH * HEIGHT],
        }
    }

    /// Starts with the picture of the Amiga, darkened.
    pub fn dim(&mut self, picture: &Picture) {
        for (i, pixel) in self.pixels.iter_mut().enumerate() {
            *pixel = picture.pixel(i % WIDTH, i / WIDTH) >> 2 & 0x3f3f3f;
        }
    }

    pub fn fill(&mut self, [x, y]: [usize; 2], [width, height]: [usize; 2], color: u32) {
        for row in self.pixels.as_chunks_mut::<WIDTH>().0.iter_mut().skip(y).take(height) {
            row[x..x + width].fill(color);
        }
    }

    /// Draws one line of text. Letters that the font does not have become
    /// question marks.
    pub fn text(&mut self, [x, y]: [usize; 2], text: &str, color: u32) {
        for (column, letter) in text.chars().enumerate() {
            let shape = BASIC_FONTS.get(letter).or_else(|| LATIN_FONTS.get(letter));
            let shape = shape.or_else(|| BASIC_FONTS.get('?')).unwrap_or_default();
            for (i, bits) in (0..LETTER[1]).map(|i| (i, shape[i / 2])) {
                for bit in (0..LETTER[0]).filter(|bit| bits >> bit & 1 != 0) {
                    self.pixels[(y + i) * WIDTH + x + column * LETTER[0] + bit] = color;
                }
            }
        }
    }

    /// Fills a window of this size, in the same place as `Picture::draw`.
    pub fn draw(&self, buffer: &mut [u32], width: usize, height: usize) {
        let place = Place::new(width, height);
        buffer.fill(0);
        for y in 0..place.height {
            let source = &self.pixels[y * HEIGHT / place.height * WIDTH..][..WIDTH];
            let out = &mut buffer[(place.top + y) * width + place.left..][..place.width];
            for (x, out) in out.iter_mut().enumerate() {
                *out = source[x * WIDTH / place.width];
            }
        }
    }

    #[cfg(test)]
    pub fn pixels(&self) -> &[u32] {
        &self.pixels
    }
}
