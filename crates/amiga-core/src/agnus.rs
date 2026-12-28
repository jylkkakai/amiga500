//! Agnus: beam position, DMA control and bitplane DMA.

pub(crate) mod dma {
    /// The first of the four sound channels.
    pub const AUDIO0: u16 = 1 << 0;
    pub const DISK: u16 = 1 << 4;
    pub const SPRITES: u16 = 1 << 5;
    pub const BLITTER: u16 = 1 << 6;
    pub const COPPER: u16 = 1 << 7;
    pub const BITPLANES: u16 = 1 << 8;
    pub const MASTER: u16 = 1 << 9;
    pub const BLITTER_NASTY: u16 = 1 << 10;
}

/// Colour clocks per line and lines per frame, PAL.
pub(crate) const LINE_CLOCKS: u16 = 227;
const LONG_FRAME: u16 = 313;
/// What VHPOSR says, compared with the DMA slot.
const BEAM_AHEAD: u16 = 4;

pub(crate) const HIRES: u16 = 0x8000;
const INTERLACE: u16 = 0x0004;

/// DMA slots that always refresh memory.
const REFRESH: [u16; 4] = [1, 3, 5, 226];

const FIRST_FETCH: u16 = 0x18;
const LAST_FETCH: u16 = 0xd8;

/// Plane fetched in each slot of an eight-slot unit. Zero is a free slot.
const LORES_ORDER: [u8; 8] = [0, 4, 6, 2, 0, 3, 5, 1];
const HIRES_ORDER: [u8; 8] = [4, 2, 3, 1, 4, 2, 3, 1];

pub(crate) enum BeamEvent {
    None,
    Line,
    Frame,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Fetch {
    /// Not started on this line yet.
    Before,
    Active {
        slot: u8,
        last: bool,
    },
    Done,
}

#[derive(Clone)]
pub(crate) struct Agnus {
    pub v: u16,
    pub h: u16,
    /// Set during a frame of 313 lines, clear during one of 312.
    pub long_frame: bool,
    /// The same for the frame before.
    pub last_frame_long: bool,
    pub dmacon: u16,
    pub bplcon0: u16,
    pub bpl_pointers: [u32; 6],
    /// Modulos of the odd and the even planes.
    pub bpl_modulos: [i16; 2],
    pub diwstrt: u16,
    pub diwstop: u16,
    pub ddfstrt: u16,
    pub ddfstop: u16,
    /// The beam is between the top and bottom of the display window.
    pub in_window: bool,
    fetch: Fetch,
}

impl Agnus {
    pub fn new() -> Agnus {
        Agnus {
            v: 0,
            h: 0,
            long_frame: true,
            last_frame_long: true,
            dmacon: 0,
            bplcon0: 0,
            bpl_pointers: [0; 6],
            bpl_modulos: [0; 2],
            diwstrt: 0,
            diwstop: 0,
            ddfstrt: 0,
            ddfstop: 0,
            in_window: false,
            fetch: Fetch::Before,
        }
    }

    pub fn dma_enabled(&self, channel: u16) -> bool {
        let needed = dma::MASTER | channel;
        self.dmacon & needed == needed
    }

    pub fn is_refresh(&self) -> bool {
        REFRESH.contains(&self.h)
    }

    pub fn vposr(&self) -> u16 {
        (self.long_frame as u16) << 15 | self.v >> 8
    }

    /// The horizontal position is ahead of the DMA slots, and the vertical one
    /// is late by two clocks.
    pub fn vhposr(&self) -> u16 {
        let (v, h) = self.beam(BEAM_AHEAD);
        let lines = self.lines();
        let v = if h < 2 { (v + lines - 1) % lines } else { v };
        v << 8 | h
    }

    /// The position a few clocks from now.
    pub fn beam(&self, ahead: u16) -> (u16, u16) {
        let h = self.h + ahead;
        if h < LINE_CLOCKS {
            (self.v, h)
        } else {
            ((self.v + 1) % self.lines(), h - LINE_CLOCKS)
        }
    }

    fn lines(&self) -> u16 {
        LONG_FRAME - !self.long_frame as u16
    }

    /// Changes the position of the beam, as VPOSW and VHPOSW do.
    pub fn set_v(&mut self, v: u16) {
        self.v = v;
        self.update_window();
    }

    /// Opens or closes the display window if the beam is on one of its edges.
    pub fn update_window(&mut self) {
        let start = self.diwstrt >> 8;
        let stop = self.diwstop >> 8;
        // The missing top bit of the stop position is the inverse of bit 7.
        let stop = stop | (!stop & 0x80) << 1;
        if self.v == start {
            self.in_window = true;
        }
        if self.v == stop {
            self.in_window = false;
        }
    }

    /// Moves the beam to the next colour clock.
    pub fn advance(&mut self) -> BeamEvent {
        self.h += 1;
        if self.h < LINE_CLOCKS {
            return BeamEvent::None;
        }
        self.h = 0;
        self.v += 1;
        self.fetch = Fetch::Before;
        if self.v < self.lines() {
            self.update_window();
            return BeamEvent::Line;
        }
        self.v = 0;
        self.last_frame_long = self.long_frame;
        if self.bplcon0 & INTERLACE != 0 {
            self.long_frame = !self.long_frame;
        }
        self.in_window = false;
        self.update_window();
        BeamEvent::Frame
    }

    /// Seven planes in low resolution fetch only four. Denise shows six, two of
    /// them from whatever is in their data registers.
    fn planes(&self) -> u8 {
        match self.bplcon0 >> 12 & 7 {
            7 => 4,
            planes => planes as u8,
        }
    }

    fn fetch_starts(&self, h: u16) -> bool {
        self.fetch == Fetch::Before
            && h == (self.ddfstrt & 0xfc).max(FIRST_FETCH)
            && self.in_window
            && self.dma_enabled(dma::BITPLANES)
    }

    /// Whether bitplane DMA leaves this slot to the sprites. It takes all of
    /// theirs, not only those that it uses, and one more before it starts.
    pub fn sprites_allowed(&self) -> bool {
        !matches!(self.fetch, Fetch::Active { .. }) && !self.fetch_starts(self.h + 1)
    }

    /// Runs the bitplane sequencer for this slot. Returns the plane (from 0)
    /// and the address to fetch, if any.
    pub fn bitplane_slot(&mut self) -> Option<(usize, u32)> {
        if self.fetch_starts(self.h) {
            self.fetch = Fetch::Active {
                slot: 0,
                last: self.is_last_unit(self.h),
            };
        }
        let Fetch::Active { slot, last } = self.fetch else {
            return None;
        };
        self.fetch = match (slot, last) {
            (7, true) => Fetch::Done,
            (7, false) => Fetch::Active {
                slot: 0,
                last: self.is_last_unit(self.h + 1),
            },
            _ => Fetch::Active { slot: slot + 1, last },
        };

        let hires = self.bplcon0 & HIRES != 0;
        let plane = if hires { HIRES_ORDER } else { LORES_ORDER }[slot as usize];
        if plane == 0 || plane > self.planes() || !self.dma_enabled(dma::BITPLANES) {
            return None;
        }
        let index = plane as usize - 1;
        let addr = self.bpl_pointers[index];
        let mut next = addr.wrapping_add(2);
        if last && (!hires || slot >= 4) {
            next = next.wrapping_add_signed(self.bpl_modulos[index & 1] as i32);
        }
        self.bpl_pointers[index] = next;
        Some((index, addr))
    }

    /// The unit that starts at or after DDFSTOP is the last one of the line.
    fn is_last_unit(&self, h: u16) -> bool {
        h >= (self.ddfstop & 0xfc).min(LAST_FETCH)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Fetches of one line as (slot, plane, address).
    fn fetch_line(agnus: &mut Agnus) -> Vec<(u16, usize, u32)> {
        let mut fetches = Vec::new();
        loop {
            if let Some((plane, addr)) = agnus.bitplane_slot() {
                fetches.push((agnus.h, plane, addr));
            }
            if !matches!(agnus.advance(), BeamEvent::None) {
                return fetches;
            }
        }
    }

    fn display(bplcon0: u16, ddfstrt: u16, ddfstop: u16) -> Agnus {
        let mut agnus = Agnus::new();
        agnus.dmacon = dma::MASTER | dma::BITPLANES;
        agnus.bplcon0 = bplcon0;
        (agnus.ddfstrt, agnus.ddfstop) = (ddfstrt, ddfstop);
        (agnus.diwstrt, agnus.diwstop) = (0x2c81, 0x2cc1);
        agnus.set_v(0x2c);
        agnus
    }

    #[test]
    fn lores_line_fetches_twenty_words() {
        let mut agnus = display(0x2000, 0x38, 0xd0);
        agnus.bpl_pointers = [0x1000, 0x2000, 0, 0, 0, 0];
        agnus.bpl_modulos = [10, -40];
        let fetches = fetch_line(&mut agnus);
        assert_eq!(fetches.len(), 40);
        assert_eq!(fetches[0], (0x3b, 1, 0x2000));
        assert_eq!(fetches[1], (0x3f, 0, 0x1000));
        assert_eq!(agnus.bpl_pointers[0], 0x1000 + 40 + 10);
        assert_eq!(agnus.bpl_pointers[1], 0x2000);
    }

    #[test]
    fn hires_line_fetches_forty_words() {
        let mut agnus = display(0x9000, 0x3c, 0xd4);
        agnus.bpl_modulos = [4, 0];
        let fetches = fetch_line(&mut agnus);
        assert_eq!(fetches.len(), 40);
        assert_eq!((fetches[0].0, fetches[1].0), (0x3f, 0x43));
        assert_eq!(agnus.bpl_pointers[0], 80 + 4);
    }

    #[test]
    fn window_covers_256_lines() {
        let mut agnus = display(0x1000, 0x38, 0xd0);
        agnus.v = 0;
        agnus.in_window = false;
        let lines = (0..313).filter(|_| !fetch_line(&mut agnus).is_empty()).count();
        assert_eq!(lines, 256);
    }

    #[test]
    fn interlace_alternates_frame_length() {
        let frame = |agnus: &mut Agnus| {
            let mut clocks = 1;
            while !matches!(agnus.advance(), BeamEvent::Frame) {
                clocks += 1;
            }
            clocks / LINE_CLOCKS as u32
        };
        let mut agnus = Agnus::new();
        assert_eq!((frame(&mut agnus), frame(&mut agnus)), (313, 313));
        agnus.bplcon0 = INTERLACE;
        assert_eq!(
            (frame(&mut agnus), frame(&mut agnus), frame(&mut agnus)),
            (313, 312, 313)
        );
    }
}
