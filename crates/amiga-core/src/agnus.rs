//! Agnus: beam position, DMA control and bitplane DMA.

use crate::saved::saved;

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

/// Registers that reach bitplane DMA with a delay.
#[derive(Clone, Copy)]
pub(crate) enum Late {
    Bplcon0,
    Dmacon,
    DdfStart,
    DdfStop,
    DiwStart,
    DiwStop,
    OddModulo,
    EvenModulo,
}

/// Clocks from a write until bitplane DMA sees it, by [`Late`].
const LATE_CLOCKS: [u8; 8] = [4, 5, 5, 5, 3, 3, 2, 2];

#[derive(Clone)]
pub(crate) struct Agnus {
    pub v: u16,
    pub h: u16,
    /// Set during a frame of 313 lines, clear during one of 312.
    pub long_frame: bool,
    /// The same for the frame before.
    pub last_frame_long: bool,
    pub dmacon: u16,
    /// Whether sprite DMA was on at the start of each of the last clocks, the
    /// latest in the lowest bit.
    pub sprite_dma: u8,
    pub bplcon0: u16,
    pub bpl_pointers: [u32; 6],
    /// Modulos of the odd and the even planes.
    /// The beam is between the top and bottom of the display window.
    pub in_window: bool,
    /// Slot of the running fetch unit, and whether it is the last of the line.
    fetch: Option<(u8, bool)>,
    /// DDFSTOP or the hardware limit was reached during the fetch.
    stopping: bool,
    /// Set at the first possible slot of a line, cleared by the end of a fetch.
    line_enabled: bool,
    /// Clocks that a register write still needs, and its value.
    late: [(u8, u16); 8],
    /// Clocks until all of them have taken effect.
    late_clocks: u8,
    /// Register values as bitplane DMA sees them, by [`Late`].
    seen: [u16; 8],
}

saved!(struct Agnus {
    v, h, long_frame, last_frame_long, dmacon, sprite_dma, bplcon0, bpl_pointers, in_window, fetch,
    stopping, line_enabled, late, late_clocks, seen,
});

impl Agnus {
    pub fn new() -> Agnus {
        Agnus {
            v: 0,
            h: 0,
            long_frame: true,
            last_frame_long: true,
            dmacon: 0,
            sprite_dma: 0,
            bplcon0: 0,
            bpl_pointers: [0; 6],
            in_window: false,
            fetch: None,
            stopping: false,
            line_enabled: false,
            late: [(0, 0); 8],
            late_clocks: 0,
            seen: [0; 8],
        }
    }

    /// Writes a register that bitplane DMA only sees some clocks later.
    pub fn write_late(&mut self, register: Late, value: u16) {
        let i = register as usize;
        if self.late[i].0 > 0 {
            self.seen[i] = self.late[i].1;
        }
        self.late[i] = (LATE_CLOCKS[i], value);
        self.late_clocks = self.late_clocks.max(LATE_CLOCKS[i]);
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

    /// The horizontal position is ahead of the DMA slots.
    pub fn vhposr(&self) -> u16 {
        let (v, h) = self.seen_beam(BEAM_AHEAD);
        v << 8 | h
    }

    /// The position a few clocks from now as registers and the Copper see it:
    /// the line changes two clocks late.
    pub fn seen_beam(&self, ahead: u16) -> (u16, u16) {
        let (v, h) = self.beam(ahead);
        let lines = self.lines();
        (if h < 2 { (v + lines - 1) % lines } else { v }, h)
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
        let start = self.seen[Late::DiwStart as usize] >> 8;
        let stop = self.seen[Late::DiwStop as usize] >> 8;
        // The missing top bit of the stop position is the inverse of bit 7.
        let stop = stop | (!stop & 0x80) << 1;
        if self.v == start {
            self.in_window = true;
        }
        // The last line of a picture always closes it.
        if self.v == stop || self.v + 1 == self.lines() {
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
        match self.seen[Late::Bplcon0 as usize] >> 12 & 7 {
            7 => 4,
            // More than four planes in high resolution fetch nothing.
            5.. if self.seen[Late::Bplcon0 as usize] & HIRES != 0 => 0,
            planes => planes as u8,
        }
    }

    fn bitplanes_enabled(&self) -> bool {
        let needed = dma::MASTER | dma::BITPLANES;
        self.seen[Late::Dmacon as usize] & needed == needed
    }

    fn fetch_starts(&self, h: u16) -> bool {
        self.fetch.is_none()
            && (self.line_enabled || h == FIRST_FETCH)
            && h == self.seen[Late::DdfStart as usize] & 0xfc
            // The comparison misses the clock before the value changes.
            && self.late[Late::DdfStart as usize].0 != 1
            && self.in_window
            && self.bitplanes_enabled()
    }

    /// Whether bitplane DMA leaves this slot to the sprites. It takes all of
    /// theirs, not only those that it uses, and one more before it starts.
    pub fn sprites_allowed(&self) -> bool {
        self.fetch.is_none() && !self.fetch_starts(self.h + 1)
    }

    fn finish_writes(&mut self) {
        let mut window_changed = false;
        for (i, (late, seen)) in self.late.iter_mut().zip(&mut self.seen).enumerate() {
            if late.0 > 0 {
                late.0 -= 1;
                if late.0 == 0 {
                    *seen = late.1;
                    window_changed |= i == Late::DiwStart as usize || i == Late::DiwStop as usize;
                }
            }
        }
        if window_changed {
            self.update_window();
        }
    }

    /// Runs the bitplane sequencer for this slot. Returns the plane (from 0)
    /// and the address to fetch, if any.
    pub fn bitplane_slot(&mut self) -> Option<(usize, u32)> {
        if self.late_clocks > 0 {
            self.late_clocks -= 1;
            self.finish_writes();
        }
        if self.h == FIRST_FETCH {
            self.line_enabled = true;
        }
        if self.fetch.is_some() {
            self.stopping |= self.h == self.seen[Late::DdfStop as usize] & 0xfc || self.h == LAST_FETCH;
            if !self.in_window && matches!(self.fetch, Some((0 | 1, false))) {
                self.end_fetch();
            }
        } else if self.fetch_starts(self.h) {
            self.fetch = Some((0, false));
            self.stopping = false;
        }
        let (slot, last) = self.fetch?;
        let last = if slot == 0 { self.stopping } else { last };
        if slot < 7 {
            self.fetch = Some((slot + 1, last));
        } else if last {
            self.end_fetch();
        } else {
            self.fetch = Some((0, false));
        }

        let hires = self.seen[Late::Bplcon0 as usize] & HIRES != 0;
        let order = if hires { &HIRES_ORDER } else { &LORES_ORDER };
        let plane = order[slot as usize & 7];
        if plane == 0 || plane > self.planes() || !self.bitplanes_enabled() {
            return None;
        }
        let index = plane as usize - 1;
        let addr = self.bpl_pointers[index];
        let mut next = addr.wrapping_add(2);
        if last && (!hires || slot >= 4) {
            let modulo = self.seen[Late::OddModulo as usize + (index & 1)] as i16;
            next = next.wrapping_add_signed(modulo as i32);
        }
        self.bpl_pointers[index] = next;
        Some((index, addr))
    }

    fn end_fetch(&mut self) {
        self.fetch = None;
        self.line_enabled = false;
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
        let dmacon = dma::MASTER | dma::BITPLANES;
        agnus.seen = [bplcon0, dmacon, ddfstrt, ddfstop, 0x2c81, 0x2cc1, 0, 0];
        agnus.set_v(0x2c);
        agnus
    }

    #[test]
    fn lores_line_fetches_twenty_words() {
        let mut agnus = display(0x2000, 0x38, 0xd0);
        agnus.bpl_pointers = [0x1000, 0x2000, 0, 0, 0, 0];
        agnus.seen[6..].copy_from_slice(&[10, -40i16 as u16]);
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
        agnus.seen[6] = 4;
        let fetches = fetch_line(&mut agnus);
        assert_eq!(fetches.len(), 40);
        assert_eq!((fetches[0].0, fetches[1].0), (0x3f, 0x43));
        assert_eq!(agnus.bpl_pointers[0], 80 + 4);
    }

    /// First and last slot of the fetches on some lines.
    fn extents(ddfstrt: u16, ddfstop: u16, lines: usize) -> Vec<Option<(u16, u16)>> {
        let mut agnus = display(0x1000, ddfstrt, ddfstop);
        let line = |_| {
            let fetches = fetch_line(&mut agnus);
            Some((fetches.first()?.0, fetches.last()?.0))
        };
        (0..lines).map(line).collect()
    }

    #[test]
    fn last_line_closes_the_window() {
        let mut agnus = display(0x1000, 0x38, 0xd0);
        // Line $174, which no picture has.
        agnus.seen[Late::DiwStop as usize] = 0x74c1;
        agnus.set_v(agnus.lines() - 2);
        assert_eq!(fetch_line(&mut agnus).len(), 20);
        assert_eq!(fetch_line(&mut agnus).len(), 0);
    }

    #[test]
    fn stop_position_only_counts_after_the_start() {
        assert_eq!(extents(0x80, 0x88, 1), [Some((0x87, 0x8f))]);
        for stop in [0x78, 0x80, 0xfc] {
            assert_eq!(extents(0x80, stop, 1), [Some((0x87, 0xdf))]);
        }
    }

    #[test]
    fn early_start_position_works_on_every_second_line() {
        let lines = extents(0x10, 0xb0, 5);
        let fetched: Vec<_> = lines.iter().map(Option::is_some).collect();
        assert_eq!(fetched, [false, true, false, true, false]);
    }

    #[test]
    fn start_at_the_hardware_limit_runs_through_the_next_line() {
        let lines = extents(0xd8, 0xd8, 3);
        assert_eq!(lines[0], Some((0xdf, 0xdf)));
        assert!(lines[1].unwrap().0 < 0x18);
        assert_eq!(lines[2].unwrap().1, 0xdf);
    }

    #[test]
    fn start_position_is_blind_while_it_changes() {
        // Only the write that changes the value one clock after the start
        // position hides it.
        for (written_at, starts) in [(0x3c, false), (0x3b, true), (0x3d, true)] {
            let mut agnus = display(0x1000, 0x40, 0xb0);
            let mut fetched = false;
            for _ in 0..0x60 {
                fetched |= agnus.bitplane_slot().is_some();
                if agnus.h == written_at {
                    agnus.write_late(Late::DdfStart, 0x40);
                }
                agnus.advance();
            }
            assert_eq!(fetched, starts, "{written_at:x}");
        }
    }

    #[test]
    fn five_planes_in_high_resolution_fetch_nothing() {
        assert!(!fetch_line(&mut display(0xc000, 0x3c, 0xd4)).is_empty());
        assert!(fetch_line(&mut display(0xd000, 0x3c, 0xd4)).is_empty());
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
