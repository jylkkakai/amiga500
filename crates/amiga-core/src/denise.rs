//! Denise: turns bitplane data into pixels.

use crate::agnus::{HIRES, LINE_CLOCKS};

/// A full frame including the parts a monitor hides, in high resolution
/// pixels. Every line is stored once.
pub const FRAME_WIDTH: usize = LINE_CLOCKS as usize * 4;
pub const FRAME_HEIGHT: usize = 313;

/// Colour clock where a line of the frame starts: where a monitor moves back to
/// the left. The beam counter starts again a little earlier, while the end of
/// the line before is still being shown.
const LINE_START: u16 = 18;
/// Horizontal position, in high resolution pixels, of the first pixel of each
/// line of the frame.
pub const FRAME_START: usize = LINE_START as usize * 4;

/// Low resolution pixels from a write to BPLCON0 until the number of planes and
/// the resolution change.
const PLANES_DELAY: u8 = 4;
const HIRES_DELAY: u8 = 5;

/// A colour clock that no line has.
const NEVER: u16 = 0xffff;

const HAM: u16 = 0x0800;
const DUAL_PLAYFIELD: u16 = 0x0400;
/// Planes 1, 3 and 5, which are the first playfield if there are two.
const ODD_PLANES: usize = 0b01_0101;
const EVEN_PLANES: usize = 0b10_1010;

/// The bits of a byte, each in a byte of its own.
static SPREAD: [u64; 256] = {
    let mut table = [0; 256];
    let mut i = 0;
    while i < 256 * 8 {
        let (byte, bit) = (i / 8, i % 8);
        table[byte] |= ((byte >> bit & 1) as u64) << (bit * 8);
        i += 1;
    }
    table
};

fn spread(word: u16) -> u128 {
    (SPREAD[word as usize >> 8] as u128) << 64 | SPREAD[word as usize & 0xff] as u128
}

/// What sprites have to show at a pixel.
#[derive(Clone, Copy, Default)]
struct SpritePixel {
    /// Colour number and pair of the front sprite.
    front: Option<(usize, u16)>,
    /// Pairs with a sprite here, for collisions.
    pairs: u16,
}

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

#[derive(Clone)]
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
    /// What the shift registers of the planes hold: the bits of the next 16
    /// pixels, plane 1 lowest, in a byte each. The next pixel is the highest.
    pixels: u128,
    /// Between the left and right edge of the display window. This stays set if
    /// the right edge is beyond the end of the line.
    in_window: bool,
    /// The last colour, which hold-and-modify mode changes.
    held: u16,
    pub clxcon: u16,
    collisions: u16,
    sprites: [Sprite; 8],
    /// A write to a register of the window or a sprite in the last colour clock.
    late_write: Option<(u16, u16)>,
    /// New values of BPLCON0 for the number of planes and for the resolution,
    /// with the low resolution pixels until they count, and the current ones.
    next_planes: Option<(u16, u8)>,
    next_hires: Option<(u16, u8)>,
    planes: u16,
    hires: u16,
    /// Sprites only appear after the first write to BPL1DAT on a line.
    sprites_shown: bool,
    /// BPL1DAT was written in the last colour clock.
    show_sprites: bool,
    /// The colour clocks where the images of the sprites start.
    sprite_starts: [u16; 8],
    /// Some sprite is in the middle of its image.
    sprites_moving: bool,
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
            pixels: 0,
            in_window: false,
            held: 0,
            clxcon: 0,
            collisions: 0,
            sprites: Default::default(),
            late_write: None,
            next_planes: None,
            next_hires: None,
            planes: 0,
            hires: 0,
            sprites_shown: false,
            show_sprites: false,
            sprite_starts: [NEVER; 8],
            sprites_moving: false,
            canvas: vec![0; FRAME_WIDTH * FRAME_HEIGHT],
        }
    }

    /// Stores data for one plane. Plane 0 comes last and sends all planes on.
    pub fn write_plane(&mut self, plane: usize, word: u16, h: u16) {
        self.bpl_data[plane] = word;
        if plane == 0 {
            self.staged = Some((self.bpl_data, h * 2 + 3));
            self.show_sprites = true;
        }
    }

    pub fn write_bplcon0(&mut self, value: u16) {
        if let Some((value, _)) = self.next_planes {
            self.planes = value;
        }
        if let Some((value, _)) = self.next_hires {
            self.hires = value;
        }
        self.bplcon0 = value;
        self.next_planes = Some((value, PLANES_DELAY));
        self.next_hires = Some((value, HIRES_DELAY));
    }

    /// Writes DIWSTRT, DIWSTOP or a register of a sprite.
    pub fn write_late(&mut self, register: u16, value: u16) {
        self.late_write = Some((register, value));
    }

    /// Ends a low resolution pixel, the first or second of a colour clock, and
    /// lets writes take effect. Sprite data counts from the second pixel on, and
    /// positions from the next clock.
    fn finish_writes(&mut self, pixel: u16) {
        if let Some((value, pixels)) = &mut self.next_planes {
            *pixels -= 1;
            if *pixels == 0 {
                self.planes = *value;
                self.next_planes = None;
            }
        }
        if let Some((value, pixels)) = &mut self.next_hires {
            *pixels -= 1;
            if *pixels == 0 {
                self.hires = *value;
                self.next_hires = None;
            }
        }
        let Some((register, value)) = self.late_write else {
            return;
        };
        let sprite_data = register >= 0x140 && register & 4 != 0;
        if pixel == 0 && !sprite_data {
            return;
        }
        self.late_write = None;
        match register {
            0x08e => return self.diwstrt = value,
            0x090 => return self.diwstop = value,
            _ => {}
        }
        let number = (register - 0x140) as usize / 8;
        let sprite = &mut self.sprites[number];
        match register & 6 {
            0 => sprite.x = sprite.x & 1 | (value & 0xff) << 1,
            2 => {
                sprite.x = sprite.x & 0x1fe | value & 1;
                sprite.attached = value & 0x80 != 0;
                sprite.armed = false;
            }
            4 => {
                sprite.data[0] = value;
                sprite.armed = true;
            }
            _ => sprite.data[1] = value,
        }
        self.sprite_starts[number] = if sprite.armed { sprite.x / 2 } else { NEVER };
    }

    /// CLXDAT. Reading it clears it.
    pub fn take_collisions(&mut self) -> u16 {
        std::mem::take(&mut self.collisions) | 0x8000
    }

    /// Moves the sprites on by one low resolution pixel.
    fn next_sprite_pixel(&mut self, x: u16) -> SpritePixel {
        let mut pixel = SpritePixel::default();
        self.sprites_moving = false;
        for pair in (0..4).rev() {
            let [even, odd] = [0, 1].map(|n| {
                let sprite = &mut self.sprites[pair * 2 + n];
                let bits = sprite.shifters.map(|shifter| (shifter >> 15) as usize);
                sprite.shifters = sprite.shifters.map(|shifter| shifter << 1);
                // The image starts one pixel after its position.
                if sprite.armed && sprite.x == x {
                    sprite.shifters = sprite.data;
                }
                self.sprites_moving |= sprite.shifters != [0; 2];
                bits[0] | bits[1] << 1
            });
            if even != 0 || odd != 0 && self.clxcon >> (12 + pair) & 1 != 0 {
                pixel.pairs |= 1 << pair;
            }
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
            pixel.front = Some((color, pair as u16));
        }
        pixel
    }

    /// Notes which of the playfields and sprite pairs overlap here.
    fn detect_collisions(&mut self, bits: usize, pairs: u16) {
        // The playfields collide almost always, and only the first time counts.
        if pairs == 0 && self.collisions & 1 != 0 {
            return;
        }
        let enabled = (self.clxcon >> 6 & 0x3f) as usize;
        let differs = (bits ^ self.clxcon as usize) & enabled;
        let odd = differs & ODD_PLANES == 0;
        let even = differs & EVEN_PLANES == 0;
        self.collisions |= (odd && even) as u16;
        if pairs == 0 {
            return;
        }
        if odd {
            self.collisions |= pairs << 1;
        }
        if even {
            self.collisions |= pairs << 5;
        }
        for (bit, both) in [0b0011, 0b0101, 0b1001, 0b0110, 0b1010, 0b1100].into_iter().enumerate() {
            if pairs & both == both {
                self.collisions |= 0x200 << bit;
            }
        }
    }

    /// Colour of a pixel in the display window.
    fn color(&mut self, bits: usize, sprite: Option<(usize, u16)>) -> u16 {
        if sprite.is_none() && bits < 16 && self.bplcon0 & (HAM | DUAL_PLAYFIELD) == 0 {
            return self.palette[bits];
        }
        // Sprite pairs below these numbers are in front of the playfields.
        let priority = [self.bplcon2 & 7, self.bplcon2 >> 3 & 7];
        let (number, playfield) = if self.bplcon0 & DUAL_PLAYFIELD != 0 {
            let first = bits & 1 | bits >> 1 & 2 | bits >> 2 & 4;
            let second = bits >> 1 & 1 | bits >> 2 & 2 | bits >> 3 & 4;
            let second_in_front = self.bplcon2 & 0x40 != 0;
            let (number, playfield) = if second != 0 && (first == 0 || second_in_front) {
                (8 + second, 1)
            } else {
                (first, 0)
            };
            // Priorities that are not allowed hide the colours.
            (if priority[playfield] > 4 { 0 } else { number }, playfield)
        } else if priority[1] > 4 && bits & 16 != 0 {
            (bits & 32 | 16, 1)
        } else {
            (bits, 1)
        };
        let color = if self.bplcon0 & (HAM | DUAL_PLAYFIELD | HIRES) == HAM {
            let value = (number & 15) as u16;
            self.held = match number >> 4 {
                0 => self.palette[number],
                1 => self.held & 0xff0 | value,
                2 => self.held & 0x0ff | value << 8,
                _ => self.held & 0xf0f | value << 4,
            };
            self.held
        } else if number >= 32 {
            // Extra half-brite.
            self.palette[number - 32] >> 1 & 0x777
        } else {
            self.palette[number]
        };
        match sprite {
            Some((sprite, pair)) if bits == 0 || pair < priority[playfield] => self.palette[sprite],
            _ => color,
        }
    }

    pub fn start_line(&mut self) {
        self.staged = None;
        self.ready = [false; 2];
    }

    /// Copies the finished picture.
    pub fn take_frame(&self, frame: &mut [u16]) {
        frame.copy_from_slice(&self.canvas);
    }

    /// Place in the frame of the first pixel of a colour clock. The first few
    /// belong to the end of the line above.
    fn place(v: u16, h: u16) -> Option<usize> {
        (v as usize * LINE_CLOCKS as usize + h as usize)
            .checked_sub(LINE_START as usize)
            .map(|clocks| clocks * 4)
    }

    /// Draws the four high resolution pixels of one colour clock.
    pub fn draw(&mut self, v: u16, h: u16) {
        // The end of the line before still shows its sprites.
        if h == LINE_START {
            self.sprites_shown = false;
        }
        let mut colors = [self.palette[0]; 4];
        // The pixel counter starts again one clock after that of the beam, at 2.
        let first_x = if h == 0 { LINE_CLOCKS * 2 } else { h * 2 };
        // A write can still make a sprite start at the second pixel.
        let sprites = self.sprites_moving || self.late_write.is_some() || self.sprite_starts.contains(&(first_x / 2));
        let edge = (self.diwstrt & 0xff) / 2 == h || (self.diwstop & 0xff | 0x100) / 2 == h;
        let writes = self.late_write.is_some() || self.next_planes.is_some() || self.next_hires.is_some();
        if h != 0 && !sprites && !edge && !writes {
            self.sprites_shown |= std::mem::take(&mut self.show_sprites);
            self.draw_playfields(first_x, &mut colors);
            return self.put(v, h, colors);
        }
        if v == 0 && h == 0 {
            // Positions that no line reaches still match once in a frame.
            if (self.diwstop & 0xff | 0x100) > LINE_CLOCKS * 2 + 1 {
                self.in_window = false;
            }
            if self.diwstrt & 0xff < 2 {
                self.in_window = true;
            }
        }
        for i in 0..2 {
            let x = first_x + i;
            let hires = self.hires & HIRES != 0;
            if x == self.diwstrt & 0xff {
                self.in_window = true;
            }
            if x == self.diwstop & 0xff | 0x100 {
                self.in_window = false;
            }
            let visible = self.in_window;
            self.load_shifters(x, hires);
            let first = self.next_bits();
            let second = if hires { self.next_bits() } else { first };
            let sprite = if sprites {
                self.next_sprite_pixel(x)
            } else {
                SpritePixel::default()
            };
            self.finish_writes(i);
            let mut shown = [self.sprites_shown; 2];
            if i == 1 && std::mem::take(&mut self.show_sprites) {
                self.sprites_shown = true;
                shown[1] = true;
            }
            if !visible {
                // Sprites also collide under the border.
                if sprite.pairs != 0 {
                    self.detect_collisions(first, sprite.pairs);
                }
                self.held = self.palette[0];
                continue;
            }
            let fronts = shown.map(|shown| sprite.front.filter(|_| shown));
            let pair = &mut colors[i as usize * 2..][..2];
            self.detect_collisions(first, sprite.pairs);
            pair.fill(self.color(first, fronts[0]));
            if hires {
                self.detect_collisions(second, sprite.pairs);
            }
            if hires || fronts[0] != fronts[1] {
                pair[1] = self.color(second, fronts[1]);
            }
        }
        self.put(v, h, colors);
    }

    fn put(&mut self, v: u16, h: u16, colors: [u16; 4]) {
        if let Some(place) = Self::place(v, h) {
            self.canvas[place..place + 4].copy_from_slice(&colors);
        }
    }

    /// Does the same as `draw` for the usual case: no sprite, no edge of the
    /// window and no write takes effect in this colour clock.
    fn draw_playfields(&mut self, first_x: u16, colors: &mut [u16; 4]) {
        let hires = self.hires & HIRES != 0;
        if self.pixels == 0 && self.staged.is_none() && self.ready == [false; 2] {
            self.held = self.palette[0];
            if self.in_window {
                self.detect_collisions(0, 0);
            }
            return;
        }
        for (x, pair) in (first_x..).zip(colors.as_chunks_mut().0) {
            self.load_shifters(x, hires);
            let first = self.next_bits();
            let second = if hires { self.next_bits() } else { first };
            if !self.in_window {
                self.held = self.palette[0];
                continue;
            }
            self.detect_collisions(first, 0);
            *pair = [self.color(first, None); 2];
            if hires {
                self.detect_collisions(second, 0);
                pair[1] = self.color(second, None);
            }
        }
    }

    #[inline]
    fn load_shifters(&mut self, x: u16, hires: bool) {
        if let Some((words, from)) = self.staged {
            if x >= from {
                self.latched = words;
                self.ready = [true; 2];
                self.staged = None;
            }
        }
        if !self.ready[0] && !self.ready[1] {
            return;
        }
        // New words start at a multiple of a word plus the scroll distance.
        let mask = if hires { 7 } else { 15 };
        let planes = (self.planes >> 12 & 7).min(6) as usize;
        for playfield in 0..2 {
            let scroll = self.bplcon1 >> (4 * playfield) & 15;
            if self.ready[playfield] && x & mask == (scroll + 1) & mask {
                self.ready[playfield] = false;
                let others = [EVEN_PLANES, ODD_PLANES][playfield];
                self.pixels &= u128::from_ne_bytes([others as u8; 16]);
                for plane in (playfield..planes).step_by(2) {
                    self.pixels |= spread(self.latched[plane]) << plane;
                }
            }
        }
    }

    /// Shifts out one pixel and returns its bits, plane 1 first.
    fn next_bits(&mut self) -> usize {
        let bits = (self.pixels >> 120) as usize;
        self.pixels <<= 8;
        bits
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Draws one line with a word for plane 0 arriving in the given slots.
    fn line(bplcon0: u16, bplcon1: u16, words: &[(u16, u16)]) -> Vec<u16> {
        let mut denise = Denise::new();
        denise.palette[1] = 0xfff;
        (denise.bplcon0, denise.planes, denise.hires) = (bplcon0, bplcon0, bplcon0);
        denise.bplcon1 = bplcon1;
        (denise.diwstrt, denise.diwstop) = (0x2c81, 0x2cc1);
        for h in 0..LINE_CLOCKS {
            if let Some((_, word)) = words.iter().find(|(slot, _)| *slot == h) {
                denise.write_plane(0, *word, h);
            }
            denise.draw(1, h);
        }
        // From the start of the line counter.
        denise.canvas[FRAME_WIDTH - FRAME_START..][..FRAME_WIDTH].to_vec()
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
    fn sprite_data_can_arrive_in_the_clock_where_the_image_starts() {
        // Position 201 is the second pixel of clock 100, and 200 the first.
        for (control, expected) in [(1, vec![404, 405]), (0, vec![])] {
            let mut denise = Denise::new();
            denise.palette[17] = 0xfff;
            denise.in_window = true;
            (denise.diwstrt, denise.diwstop) = (0x2c81, 0x2cc1);
            for h in LINE_START..LINE_CLOCKS {
                match h {
                    50 => denise.write_late(0x140, 100),
                    51 => denise.write_late(0x142, control),
                    60 => denise.write_plane(0, 0, h),
                    100 => denise.write_late(0x144, 0x8000),
                    _ => {}
                }
                denise.draw(1, h);
            }
            let line = &denise.canvas[FRAME_WIDTH - FRAME_START..][..FRAME_WIDTH];
            assert_eq!(lit(line), expected, "control {control}");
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
