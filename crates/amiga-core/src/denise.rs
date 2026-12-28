//! Denise: turns bitplane data into pixels.

use crate::agnus::{HIRES, LINE_CLOCKS};

/// A full frame including the parts a monitor hides, in high resolution
/// pixels. Every line is stored once.
pub const FRAME_WIDTH: usize = LINE_CLOCKS as usize * 4;
pub const FRAME_HEIGHT: usize = 313;

#[derive(Clone, Copy, Default)]
struct Sprite {
    /// Horizontal position in low resolution pixels.
    x: u16,
    data: [u16; 2],
    /// Forms a 15-colour sprite with the one before.
    attached: bool,
    /// Set by a write to the data register, cleared by one to the control
    /// register.
    armed: bool,
    shifters: [u16; 2],
}

pub(crate) struct Denise {
    pub palette: [u16; 32],
    pub bplcon0: u16,
    pub bplcon1: u16,
    pub bplcon2: u16,
    pub diwstrt: u16,
    pub diwstop: u16,
    pub bpl_data: [u16; 6],
    /// Written by BPL1DAT: the words that go to the shifters together, and the
    /// low resolution pixel from which they may do so.
    staged: Option<([u16; 6], u16)>,
    /// Words waiting for the scroll position, per playfield.
    latched: [u16; 6],
    ready: [bool; 2],
    shifters: [u16; 6],
    in_window: bool,
    sprites: [Sprite; 8],
    /// False if no sprite can appear on this line, which is most of the time.
    sprites_busy: bool,
    /// The picture being drawn, as 12-bit colours.
    canvas: Vec<u16>,
}

impl Denise {
    pub fn new() -> Denise {
        Denise {
            palette: [0; 32],
            bplcon0: 0,
            bplcon1: 0,
            bplcon2: 0,
            diwstrt: 0,
            diwstop: 0,
            bpl_data: [0; 6],
            staged: None,
            latched: [0; 6],
            ready: [false; 2],
            shifters: [0; 6],
            in_window: false,
            sprites: Default::default(),
            sprites_busy: false,
            canvas: vec![0; FRAME_WIDTH * FRAME_HEIGHT],
        }
    }

    /// Stores data for one plane. Plane 0 comes last and sends all planes on.
    pub fn write_plane(&mut self, plane: usize, word: u16, h: u16) {
        self.bpl_data[plane] = word;
        if plane == 0 {
            self.staged = Some((self.bpl_data, h * 2 + 3));
        }
    }

    /// Writes SPRxPOS (0), SPRxCTL (2), SPRxDATA (4) or SPRxDATB (6).
    pub fn write_sprite(&mut self, number: usize, register: u16, value: u16) {
        let sprite = &mut self.sprites[number];
        match register {
            0 => sprite.x = sprite.x & 1 | (value & 0xff) << 1,
            2 => {
                sprite.x = sprite.x & 0x1fe | value & 1;
                sprite.attached = value & 0x80 != 0;
                sprite.armed = false;
            }
            4 => {
                sprite.data[0] = value;
                sprite.armed = true;
                self.sprites_busy = true;
            }
            _ => sprite.data[1] = value,
        }
    }

    /// Moves the sprites on by one low resolution pixel. Returns the colour
    /// number of the front sprite and its pair, unless all are transparent.
    fn next_sprite_pixel(&mut self, x: u16) -> Option<(usize, u16)> {
        if !self.sprites_busy {
            return None;
        }
        let mut front = None;
        for pair in (0..4).rev() {
            let [even, odd] = [0, 1].map(|n| {
                let sprite = &mut self.sprites[pair * 2 + n];
                let bits = sprite.shifters.map(|shifter| (shifter >> 15) as usize);
                sprite.shifters = sprite.shifters.map(|shifter| shifter << 1);
                // The image starts one pixel after its position.
                if sprite.armed && sprite.x == x {
                    sprite.shifters = sprite.data;
                }
                bits[0] | bits[1] << 1
            });
            let color = if self.sprites[pair * 2 + 1].attached {
                match odd << 2 | even {
                    0 => continue,
                    value => 16 + value,
                }
            } else {
                match (even, odd) {
                    (0, 0) => continue,
                    (0, value) | (value, _) => 16 + pair * 4 + value,
                }
            };
            front = Some((color, pair as u16));
        }
        front
    }

    pub fn start_line(&mut self) {
        self.staged = None;
        self.ready = [false; 2];
        self.in_window = false;
        self.sprites_busy = self
            .sprites
            .iter()
            .any(|sprite| sprite.armed || sprite.shifters != [0; 2]);
    }

    /// Copies the finished picture.
    pub fn take_frame(&self, frame: &mut [u16]) {
        frame.copy_from_slice(&self.canvas);
    }

    /// Draws the four high resolution pixels of one colour clock.
    pub fn draw(&mut self, v: u16, h: u16, vertical_window: bool) {
        let hires = self.bplcon0 & HIRES != 0;
        let planes = (self.bplcon0 >> 12 & 7).min(6) as usize;
        let start = v as usize * FRAME_WIDTH + h as usize * 4;
        for i in 0..2 {
            let x = h * 2 + i;
            if x == self.diwstrt & 0xff {
                self.in_window = true;
            }
            if x == self.diwstop & 0xff | 0x100 {
                self.in_window = false;
            }
            self.load_shifters(x, hires);
            let offset = start + i as usize * 2;
            let first = self.next_index(planes);
            let second = if hires { self.next_index(planes) } else { first };
            let visible = self.in_window && vertical_window;
            // Pairs below this number are in front of the picture.
            let front_pairs = self.bplcon2 >> 3 & 7;
            let sprite = self.next_sprite_pixel(x);
            for (n, index) in [first, second].into_iter().enumerate() {
                let color = match sprite {
                    _ if !visible => 0,
                    Some((color, pair)) if index == 0 || pair < front_pairs => color,
                    _ => index,
                };
                self.canvas[offset + n] = self.palette[color];
            }
        }
    }

    fn load_shifters(&mut self, x: u16, hires: bool) {
        if let Some((words, from)) = self.staged {
            if x >= from {
                self.latched = words;
                self.ready = [true; 2];
                self.staged = None;
            }
        }
        // New words start at a multiple of a word plus the scroll distance.
        let mask = if hires { 7 } else { 15 };
        for playfield in 0..2 {
            let scroll = self.bplcon1 >> (4 * playfield) & 15;
            if self.ready[playfield] && x & mask == (scroll + 1) & mask {
                self.ready[playfield] = false;
                for plane in (playfield..6).step_by(2) {
                    self.shifters[plane] = self.latched[plane];
                }
            }
        }
    }

    /// Shifts out one pixel and returns its colour number.
    fn next_index(&mut self, planes: usize) -> usize {
        let mut index = 0;
        for (plane, shifter) in self.shifters.iter_mut().enumerate() {
            if plane < planes {
                index |= (*shifter >> 15 & 1) << plane;
            }
            *shifter <<= 1;
        }
        index as usize & 31
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Draws one line with a word for plane 0 arriving in the given slots.
    fn line(bplcon0: u16, bplcon1: u16, words: &[(u16, u16)]) -> Vec<u16> {
        let mut denise = Denise::new();
        denise.palette[1] = 0xfff;
        denise.bplcon0 = bplcon0;
        denise.bplcon1 = bplcon1;
        (denise.diwstrt, denise.diwstop) = (0x2c81, 0x2cc1);
        for h in 0..LINE_CLOCKS {
            if let Some((_, word)) = words.iter().find(|(slot, _)| *slot == h) {
                denise.write_plane(0, *word, h);
            }
            denise.draw(0, h, true);
        }
        denise.canvas[..FRAME_WIDTH].to_vec()
    }

    fn lit(pixels: &[u16]) -> Vec<usize> {
        (0..pixels.len()).filter(|&i| pixels[i] != 0).collect()
    }

    #[test]
    fn first_lores_pixel_is_at_the_left_edge_of_the_window() {
        let pixels = line(0x1000, 0, &[(0x3f, 0x8001), (0x47, 0x8000)]);
        let x = 0x81 * 2;
        assert_eq!(lit(&pixels), [x, x + 1, x + 30, x + 31, x + 32, x + 33]);
    }

    #[test]
    fn first_hires_pixel_is_at_the_left_edge_of_the_window() {
        let pixels = line(0x9000, 0, &[(0x3f, 0x8001), (0x43, 0x8000)]);
        let x = 0x81 * 2;
        assert_eq!(lit(&pixels), [x, x + 15, x + 16]);
    }

    #[test]
    fn scrolling_keeps_every_word() {
        for scroll in 0..16 {
            let pixels = line(0x1000, scroll, &[(0x3f, 0x8000), (0x47, 0x8000), (0x4f, 0x8000)]);
            let x = (0x81 + scroll as usize) * 2;
            assert_eq!(
                lit(&pixels),
                [x, x + 1, x + 32, x + 33, x + 64, x + 65],
                "scroll {scroll}"
            );
        }
    }

    #[test]
    fn window_hides_pixels_outside() {
        let pixels = line(0x1000, 0, &[(0x37, 0xffff), (0x3f, 0xffff), (0xdf, 0xffff)]);
        let lit = lit(&pixels);
        assert_eq!(lit.first(), Some(&(0x81 * 2)));
        assert!(lit.iter().all(|&x| x < 0x1c1 * 2));
    }
}
