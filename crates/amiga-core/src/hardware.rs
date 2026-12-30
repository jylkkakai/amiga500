//! Everything on the bus except the CPU, and the clock that drives it.

use crate::agnus::{Agnus, BeamEvent};
use crate::audio::Audio;
use crate::blitter::Blitter;
use crate::bus::{Bus, FunctionCode, Lanes};
use crate::cia::Cia;
use crate::copper::Copper;
use crate::denise::{Denise, FRAME_HEIGHT, FRAME_WIDTH};
use crate::disk::Disk;
use crate::disk_dma::{DiskController, BIT_CLOCKS};
use crate::drive::{Drive, SecondDrive};
use crate::input::{Joystick, Keyboard, Mouse};
use crate::memory::{Memory, RomError};
use crate::paula::{irq, Paula};
use crate::saved::saved;
use crate::serial::Serial;
use crate::sprites::{SpriteDma, LAST_SPRITE_SLOT, NEXT_LINE};

/// Colour clocks per cycle of the E clock, which drives the CIAs.
const E_CLOCK: u64 = 5;

/// Colour clocks from an interrupt request until the CPU can see it.
const INTERRUPT_DELAY: u32 = 2;

/// Frames for which the drive stays empty when disks are changed. AmigaDOS looks
/// every 2.5 seconds, and keeps using what it remembers of the old disk if it
/// has not seen an empty drive.
const DISK_CHANGE_FRAMES: u32 = 150;

/// What an address selects.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Region {
    Chip,
    Slow,
    Custom,
    Cia,
    Rom,
    Nothing,
}

#[derive(Clone)]
pub struct Hardware {
    pub(crate) memory: Memory,
    pub(crate) agnus: Agnus,
    pub(crate) copper: Copper,
    pub(crate) blitter: Blitter,
    pub(crate) denise: Denise,
    pub(crate) paula: Paula,
    pub(crate) audio: Audio,
    pub(crate) serial: Serial,
    pub(crate) disk: DiskController,
    pub(crate) sprites: [SpriteDma; 8],
    pub(crate) mouse: Mouse,
    pub(crate) joystick: Joystick,
    pub(crate) keyboard: Keyboard,
    pub(crate) cia_a: Cia,
    pub(crate) cia_b: Cia,
    pub(crate) drive: Drive,
    /// The disk that goes in after this many frames.
    next_disk: Option<(Disk, u32)>,
    pub(crate) second_drive: Option<SecondDrive>,
    /// Colour clocks since power on.
    clock: u64,
    /// A write to a bitplane or sprite pointer in the last colour clock.
    pub(crate) pointer_write: Option<(u16, u16)>,
    /// Line and colour clock of the first pixels that are not drawn yet.
    undrawn: (u16, u16),
    /// The last colour clock, or the one that is running.
    last_h: u16,
    /// The interrupt level after each of the last eight colour clocks, four bits
    /// each, the latest lowest.
    interrupt_levels: u32,
    frame: Vec<u16>,
    sound: Vec<[f32; 2]>,
    frames: u64,
}

saved!(struct Hardware {
    memory, agnus, copper, blitter, denise, paula, audio, serial, disk, sprites, mouse, joystick,
    keyboard, cia_a, cia_b, drive, next_disk, clock, pointer_write, undrawn, last_h,
    interrupt_levels, frame, sound, frames,
} without { second_drive });

impl Hardware {
    pub(crate) fn new(rom: &[u8]) -> Result<Hardware, RomError> {
        Ok(Hardware {
            memory: Memory::new(rom)?,
            agnus: Agnus::new(),
            copper: Copper::new(),
            blitter: Blitter::new(),
            denise: Denise::new(),
            paula: Paula::default(),
            audio: Audio::default(),
            serial: Serial::default(),
            disk: DiskController::new(),
            sprites: Default::default(),
            mouse: Mouse::default(),
            joystick: Joystick::default(),
            keyboard: Keyboard::new(),
            cia_a: Cia::new(),
            cia_b: Cia::new(),
            drive: Drive::new(),
            next_disk: None,
            second_drive: None,
            clock: 0,
            pointer_write: None,
            undrawn: (0, 0),
            last_h: 0,
            interrupt_levels: 0,
            frame: vec![0; FRAME_WIDTH * FRAME_HEIGHT],
            sound: Vec::new(),
            frames: 0,
        })
    }

    /// The last complete picture, as 12-bit colours, `FRAME_WIDTH` per line.
    pub fn frame(&self) -> &[u16] {
        &self.frame
    }

    /// Whether the last picture had 313 lines rather than 312. If this changes
    /// with every picture, the display is interlaced: long pictures have the
    /// upper line of each pair, short ones the lower.
    pub fn frame_is_long(&self) -> bool {
        self.agnus.last_frame_long
    }

    /// The sound of the last complete picture, left and right from -1 to 1, with
    /// `AUDIO_RATE` samples per second.
    pub fn sound(&self) -> &[[f32; 2]] {
        &self.sound
    }

    /// Number of complete pictures since power on.
    pub fn frames(&self) -> u64 {
        self.frames
    }

    /// Colour clocks since power on.
    pub fn clock(&self) -> u64 {
        self.clock
    }

    /// The power LED, which CIA-A turns on with a low level.
    pub fn power_led(&self) -> bool {
        self.cia_a.pins(0) & 2 == 0
    }

    /// Connects the external drive DF1. Kickstart only finds it after a reset.
    pub fn connect_second_drive(&mut self) {
        let pins = self.cia_b.pins(1);
        self.second_drive.get_or_insert_with(SecondDrive::new).set_control(pins);
    }

    pub fn has_second_drive(&self) -> bool {
        self.second_drive.is_some()
    }

    /// The drives that are connected.
    pub(crate) fn drives(&mut self) -> impl Iterator<Item = &mut Drive> {
        let second = self.second_drive.as_mut().map(|second| &mut second.drive);
        std::iter::once(&mut self.drive).chain(second)
    }

    /// DF0 or DF1, and the disk that goes in soon.
    fn drive_mut(&mut self, number: usize) -> Option<(&mut Drive, &mut Option<(Disk, u32)>)> {
        match number {
            0 => Some((&mut self.drive, &mut self.next_disk)),
            1 => self
                .second_drive
                .as_mut()
                .map(|second| (&mut second.drive, &mut second.next_disk)),
            _ => None,
        }
    }

    fn drive(&self, number: usize) -> Option<&Drive> {
        match number {
            0 => Some(&self.drive),
            1 => self.second_drive.as_ref().map(|second| &second.drive),
            _ => None,
        }
    }

    /// The light on DF0 or DF1.
    pub fn drive_led(&self, number: usize) -> bool {
        self.drive(number).is_some_and(Drive::motor)
    }

    /// Puts a disk into DF0 or DF1, or takes it out. Returns the old one. A drive
    /// that is not connected takes no disk.
    pub fn insert_disk(&mut self, number: usize, disk: Option<Disk>) -> Option<Disk> {
        let (drive, next_disk) = self.drive_mut(number)?;
        *next_disk = None;
        drive.insert(disk)
    }

    /// Takes out the disk and puts in another one after three seconds, as a
    /// person would.
    pub fn change_disk(&mut self, number: usize, disk: Disk) {
        if let Some((drive, next_disk)) = self.drive_mut(number) {
            drive.insert(None);
            *next_disk = Some((disk, DISK_CHANGE_FRAMES));
        }
    }

    pub fn disk(&self, number: usize) -> Option<&Disk> {
        self.drive(number)?.disk()
    }

    /// The disk in the drive, or else the one that goes in soon.
    pub fn disk_mut(&mut self, number: usize) -> Option<&mut Disk> {
        let (drive, next_disk) = self.drive_mut(number)?;
        let next = next_disk.as_mut().map(|(disk, _)| disk);
        drive.disk_mut().or(next)
    }

    /// Moves the mouse, in steps of about 1/200 inch.
    pub fn move_mouse(&mut self, x: i32, y: i32) {
        self.mouse.move_by(x, y);
    }

    pub fn set_mouse_buttons(&mut self, left: bool, right: bool) {
        self.mouse.left = left;
        self.mouse.right = right;
    }

    /// Moves the joystick in port 2.
    pub fn set_joystick(&mut self, joystick: Joystick) {
        self.joystick = joystick;
    }

    /// Kickstart appears at address 0 until CIA-A turns the overlay off.
    fn overlay(&self) -> bool {
        self.cia_a.pins(0) & 1 != 0
    }

    fn region(&self, addr: u32) -> Region {
        match addr >> 16 {
            0x00..=0x1f if self.overlay() => Region::Rom,
            0x00..=0x1f => Region::Chip,
            0xa0..=0xbf => Region::Cia,
            0xc0..=0xc7 => Region::Slow,
            // The register block repeats where no expansion RAM answers.
            0xc8..=0xd7 | 0xde..=0xdf => Region::Custom,
            0xf8..=0xff => Region::Rom,
            _ => Region::Nothing,
        }
    }

    /// Reads memory without side effects or time passing, for debugging.
    /// Registers read as zero.
    pub fn peek(&self, addr: u32) -> u16 {
        match self.region(addr & 0xff_ffff) {
            Region::Chip => self.memory.chip(addr),
            Region::Slow => self.memory.slow(addr),
            Region::Rom => self.memory.rom(addr),
            _ => 0,
        }
    }

    /// Runs all chips for one colour clock and gives its bus slot to the first
    /// that wants it. Returns whether the slot was left for the CPU.
    fn tick(&mut self, cpu_waiting: bool) -> bool {
        self.last_h = self.agnus.h;
        let taken = self.fixed_slot();
        let taken = self.copper_slot(taken) || taken;
        let taken = self.blitter_slot(taken, cpu_waiting) || taken;
        let second_motor = || self.second_drive.as_ref().is_some_and(|second| second.drive.motor());
        if (self.drive.motor() || second_motor()) && self.clock.is_multiple_of(BIT_CLOCKS) {
            self.disk_bit();
        }
        self.audio_clock();
        self.serial_clock();
        if let Some(byte) = self.keyboard.tick() {
            self.cia_a.receive(byte);
        }
        self.clock += 1;
        if self.clock.is_multiple_of(E_CLOCK) {
            self.cia_a.tick();
            self.cia_b.tick();
        }
        match self.agnus.advance() {
            BeamEvent::None => {}
            BeamEvent::Line => self.start_line(),
            BeamEvent::Frame => {
                self.start_line();
                self.start_frame();
            }
        }
        if self.cia_a.irq() {
            self.paula.intreq |= irq::PORTS;
        }
        if self.cia_b.irq() {
            self.paula.intreq |= irq::EXTER;
        }
        self.interrupt_levels = self.interrupt_levels << 4 | self.paula.level() as u32;
        !taken
    }

    /// Draws the pixels of the colour clocks before the last one. Needed before
    /// anything changes that they depend on. The last one already shows what
    /// the CPU writes at its end.
    pub(crate) fn draw(&mut self) {
        self.draw_until(self.last_h);
    }

    fn draw_until(&mut self, end: u16) {
        let (v, start) = self.undrawn;
        if start < end {
            self.denise.draw(v, start..end);
            self.undrawn.1 = end;
        }
    }

    /// Moves the beam, as VPOSW and VHPOSW do.
    pub(crate) fn set_beam(&mut self, v: u16, h: u16) {
        self.draw_until(self.agnus.h);
        self.agnus.h = h;
        self.agnus.set_v(v);
        self.undrawn = (v, h);
        self.copper.wake();
        self.last_h = h;
    }

    /// DMA that has a fixed place in the line, and what the sprites decide.
    fn fixed_slot(&mut self) -> bool {
        self.remember_sprite_dma();
        let fetch = self.agnus.bitplane_slot();
        // The slots of the other channels are at the start and end of a line.
        let taken = if (LAST_SPRITE_SLOT + 1..NEXT_LINE).contains(&self.agnus.h) {
            self.finish_pointer_write(fetch.map(|(plane, _)| 0x0e0 + plane as u16 * 4));
            false
        } else {
            self.other_fixed_slot(fetch.map(|(plane, _)| plane))
        };
        if let Some((plane, addr)) = fetch {
            let word = self.memory.chip(addr);
            self.write_plane(plane, word);
        }
        taken || fetch.is_some()
    }

    #[inline(never)]
    fn other_fixed_slot(&mut self, plane: Option<usize>) -> bool {
        let taken = if let Some(plane) = plane {
            self.finish_pointer_write(Some(0x0e0 + plane as u16 * 4));
            true
        } else {
            let sprite = self.sprite_slot();
            self.finish_pointer_write(sprite.map(|number| 0x120 + number * 4));
            sprite.is_some() || self.agnus.is_refresh() || self.disk_slot() || self.audio_slot()
        };
        self.sprite_clock();
        taken
    }

    /// Only the data for plane 0 changes what Denise shows.
    pub(crate) fn write_plane(&mut self, plane: usize, word: u16) {
        if plane == 0 {
            self.draw();
        }
        self.denise.write_plane(plane, word, self.agnus.h);
    }

    #[inline(never)]
    fn start_line(&mut self) {
        self.draw_until(self.last_h + 1);
        self.undrawn = (self.agnus.v, 0);
        self.last_h = 0;
        self.denise.start_line();
        self.audio.start_line();
        self.cia_b.tick_tod();
    }

    #[cold]
    #[inline(never)]
    fn start_frame(&mut self) {
        self.denise.take_frame(&mut self.frame);
        self.audio.take_samples(&mut self.sound);
        for number in 0..2 {
            let Some((drive, next_disk)) = self.drive_mut(number) else {
                break;
            };
            match next_disk.take() {
                Some((disk, frames)) if frames > 1 => *next_disk = Some((disk, frames - 1)),
                Some((disk, _)) => _ = drive.insert(Some(disk)),
                None => {}
            }
        }
        self.frames += 1;
        self.cia_a.tick_tod();
        self.mouse.start_frame();
        self.copper.start_frame();
        self.paula.intreq |= irq::VERTB;
    }

    /// The first half of a bus cycle, then waiting until the data can move.
    fn wait_for(&mut self, region: Region) {
        self.tick(false);
        match region {
            // Slow RAM is on the same bus as the custom chips.
            Region::Chip | Region::Slow | Region::Custom => while !self.tick(true) {},
            Region::Cia => {
                self.wait_for_e_clock();
                self.tick(false);
            }
            Region::Rom | Region::Nothing => {
                self.tick(false);
            }
        }
    }

    /// The CIAs answer in step with the E clock, so an access takes from 10 to
    /// 18 CPU cycles.
    fn wait_for_e_clock(&mut self) {
        for _ in 0..3 {
            self.tick(false);
        }
        while !self.clock.is_multiple_of(E_CLOCK) {
            self.tick(false);
        }
    }

    /// The CIAs are selected by address lines 12 and 13, and may be both.
    fn read_cia(&mut self, addr: u32, lanes: Lanes) -> u16 {
        let reg = (addr >> 8 & 15) as u8;
        let mut word = 0xffff;
        if addr & 0x1000 == 0 && lanes != Lanes::Upper {
            // Bit 6 is the left mouse button and bit 7 the joystick button.
            let buttons = (!self.joystick.fire as u8) << 7 | (!self.mouse.left as u8) << 6;
            let second = self.second_drive.as_ref().map_or(0xff, SecondDrive::status);
            // Any drive can pull a line low.
            self.cia_a.input[0] = 0x03 | buttons | self.drive.status() & second;
            word = word & 0xff00 | self.cia_a.read(reg) as u16;
        }
        if addr & 0x2000 == 0 && lanes != Lanes::Lower {
            word = word & 0xff | (self.cia_b.read(reg) as u16) << 8;
        }
        word
    }

    fn control_drives(&mut self, pins: u8) {
        self.drive.set_control(pins);
        if let Some(second) = &mut self.second_drive {
            second.set_control(pins);
        }
    }

    fn write_cia(&mut self, addr: u32, data: u16, lanes: Lanes) {
        let reg = (addr >> 8 & 15) as u8;
        if addr & 0x1000 == 0 && lanes != Lanes::Upper {
            self.cia_a.write(reg, data as u8);
            if self.cia_a.take_handshake() {
                self.keyboard.handshake();
            }
        }
        if addr & 0x2000 == 0 && lanes != Lanes::Lower {
            self.cia_b.write(reg, (data >> 8) as u8);
            self.control_drives(self.cia_b.pins(1));
        }
    }
}

impl Bus for Hardware {
    fn read(&mut self, addr: u32, lanes: Lanes, _: FunctionCode) -> u16 {
        let region = self.region(addr);
        self.wait_for(region);
        match region {
            Region::Chip => self.memory.chip(addr),
            Region::Slow => self.memory.slow(addr),
            Region::Custom => self.read_custom(addr as u16 & 0x1fe),
            Region::Cia => self.read_cia(addr, lanes),
            Region::Rom => self.memory.rom(addr),
            Region::Nothing => 0xffff,
        }
    }

    fn write(&mut self, addr: u32, data: u16, lanes: Lanes, _: FunctionCode) {
        let region = self.region(addr);
        self.wait_for(region);
        let word = match region {
            Region::Chip => self.memory.chip_mut(addr),
            Region::Slow => self.memory.slow_mut(addr),
            // The chips ignore byte selection and see the byte twice.
            Region::Custom => {
                self.write_custom(addr as u16 & 0x1fe, data);
                // Paula has it in this clock already, as if the Copper wrote it.
                self.interrupt_levels = self.interrupt_levels & !15 | self.paula.level() as u32;
                return;
            }
            Region::Cia => return self.write_cia(addr, data, lanes),
            Region::Rom | Region::Nothing => return,
        };
        *word = match lanes {
            Lanes::Word => data,
            Lanes::Upper => *word & 0xff | data & 0xff00,
            Lanes::Lower => *word & 0xff00 | data & 0xff,
        };
    }

    fn idle(&mut self, cycles: u32) {
        debug_assert!(cycles % 2 == 0, "the CPU always works in whole colour clocks");
        for _ in 0..cycles / 2 {
            self.tick(false);
        }
    }

    fn interrupt_level(&mut self) -> u8 {
        (self.interrupt_levels >> (4 * INTERRUPT_DELAY) & 7) as u8
    }

    fn acknowledge_interrupt(&mut self, level: u8) -> u8 {
        self.idle(4);
        24 + level
    }

    fn reset_devices(&mut self) {
        self.cia_a.reset();
        self.cia_b.reset();
        self.control_drives(0xff);
        self.agnus.dmacon = 0;
        self.paula = Paula::default();
        self.serial = Serial::default();
        self.audio.reset();
        self.disk.set_length(0, 0);
        self.write_custom(0x100, 0);
    }
}
