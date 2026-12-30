//! Floppy drives.

use crate::disk::{Disk, MFM_BITS};
use crate::saved::saved;

// CIA-B port B. All signals are active low.
const MOTOR: u8 = 0x80;
const SELECT: u8 = 0x08;
const SELECT_SECOND: u8 = 0x10;
const LOWER_HEAD: u8 = 0x04;
const DIRECTION: u8 = 0x02;
const STEP: u8 = 0x01;
const LAST_CYLINDER: u8 = 79;

// CIA-A port A, active low too.
const NOT_CHANGED: u8 = 0x04;
const NOT_PROTECTED: u8 = 0x08;
const NOT_TRACK_0: u8 = 0x10;
const NOT_READY: u8 = 0x20;

#[derive(Clone)]
pub(crate) struct Drive {
    disk: Option<Disk>,
    control: u8,
    motor: bool,
    cylinder: u8,
    /// Position of the head on the track, in bits.
    position: usize,
    /// The disk has been removed since the head last moved with a disk in.
    disk_changed: bool,
}

saved!(struct Drive { disk, control, motor, cylinder, position, disk_changed });

impl Drive {
    pub fn new() -> Drive {
        Drive {
            disk: None,
            control: 0xff,
            motor: false,
            cylinder: 0,
            position: 0,
            disk_changed: true,
        }
    }

    /// Puts a disk in and returns the one that was there.
    pub fn insert(&mut self, disk: Option<Disk>) -> Option<Disk> {
        self.disk_changed = true;
        std::mem::replace(&mut self.disk, disk)
    }

    pub fn disk(&self) -> Option<&Disk> {
        self.disk.as_ref()
    }

    pub fn disk_mut(&mut self) -> Option<&mut Disk> {
        self.disk.as_mut()
    }

    pub fn selected(&self) -> bool {
        self.control & SELECT == 0
    }

    pub fn motor(&self) -> bool {
        self.motor
    }

    pub fn set_control(&mut self, value: u8) {
        let was_selected = self.selected();
        let stepped = self.control & STEP == 0 && value & STEP != 0;
        self.control = value;
        if !self.selected() {
            return;
        }
        // The drive looks at the motor line at the moment it is selected.
        if !was_selected {
            self.motor = value & MOTOR == 0;
        }
        if stepped {
            if value & DIRECTION != 0 {
                self.cylinder = self.cylinder.saturating_sub(1);
            } else {
                self.cylinder = (self.cylinder + 1).min(LAST_CYLINDER);
            }
            if self.disk.is_some() {
                self.disk_changed = false;
            }
        }
    }

    /// Bits 2-5 of CIA-A port A: disk change, write protect, track 0, ready.
    pub fn status(&self) -> u8 {
        let mut status = NOT_CHANGED | NOT_PROTECTED | NOT_TRACK_0 | NOT_READY;
        if !self.selected() {
            return status;
        }
        if self.disk_changed {
            status &= !NOT_CHANGED;
        }
        if self.disk.as_ref().is_some_and(Disk::write_protected) {
            status &= !NOT_PROTECTED;
        }
        if self.cylinder == 0 {
            status &= !NOT_TRACK_0;
        }
        if self.motor && self.disk.is_some() {
            status &= !NOT_READY;
        }
        status
    }

    fn track(&self) -> usize {
        self.cylinder as usize * 2 + (self.control & LOWER_HEAD == 0) as usize
    }

    /// The disk moves on by one bit. Returns true at the index hole, if the drive
    /// is selected.
    pub fn rotate(&mut self) -> bool {
        if !self.motor || self.disk.is_none() {
            return false;
        }
        self.position = (self.position + 1) % MFM_BITS;
        self.position == 0 && self.selected()
    }

    pub fn read_bit(&mut self) -> bool {
        let (track, position) = (self.track(), self.position);
        let active = self.selected() && self.motor;
        active && self.disk.as_mut().is_some_and(|disk| disk.read_bit(track, position))
    }

    pub fn write_bit(&mut self, bit: bool) {
        let (track, position) = (self.track(), self.position);
        if !self.selected() || !self.motor {
            return;
        }
        if let Some(disk) = self.disk.as_mut().filter(|disk| !disk.write_protected()) {
            disk.write_bit(track, position, bit);
        }
    }

    pub fn finish_write(&mut self) {
        let track = self.track();
        if let Some(disk) = &mut self.disk {
            disk.finish_write(track);
        }
    }
}

/// The external drive DF1. A saved state has it only if it is connected.
#[derive(Clone)]
pub(crate) struct SecondDrive {
    pub drive: Drive,
    pub next_disk: Option<(Disk, u32)>,
}

saved!(struct SecondDrive { drive, next_disk });

impl SecondDrive {
    pub fn new() -> SecondDrive {
        SecondDrive {
            drive: Drive::new(),
            next_disk: None,
        }
    }

    /// The same lines as for DF0, except that it has its own select line.
    pub fn set_control(&mut self, value: u8) {
        let selected = value & SELECT_SECOND == 0;
        self.drive
            .set_control(if selected { value & !SELECT } else { value | SELECT });
    }

    /// While the motor is off, external drives tell what they are, one bit each
    /// time they are selected. An ordinary drive gives only ones, as ready.
    pub fn status(&self) -> u8 {
        let status = self.drive.status();
        if self.drive.selected() && !self.drive.motor() {
            return status & !NOT_READY;
        }
        status
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::disk::ADF_SIZE;

    const IDLE: u8 = !SELECT;

    fn step(drive: &mut Drive, direction: u8) {
        let base = IDLE & !DIRECTION | direction;
        drive.set_control(base & !STEP);
        drive.set_control(base);
    }

    fn disk() -> Option<Disk> {
        Disk::from_adf(&vec![0; ADF_SIZE]).ok()
    }

    #[test]
    fn steps_and_reports_track_0() {
        let mut drive = Drive::new();
        assert_eq!(drive.status(), 0x3c, "an unselected drive drives no lines");
        step(&mut drive, 0);
        step(&mut drive, 0);
        assert_eq!(drive.status() & NOT_TRACK_0, NOT_TRACK_0);
        for _ in 0..3 {
            step(&mut drive, DIRECTION);
        }
        assert_eq!(drive.status() & NOT_TRACK_0, 0);
    }

    #[test]
    fn disk_change_clears_on_a_step_with_a_disk() {
        let mut drive = Drive::new();
        step(&mut drive, 0);
        assert_eq!(drive.status() & NOT_CHANGED, 0, "no disk");
        drive.insert(disk());
        assert_eq!(drive.status() & NOT_CHANGED, 0, "not stepped yet");
        step(&mut drive, 0);
        assert_eq!(drive.status() & NOT_CHANGED, NOT_CHANGED);
        assert!(drive.insert(None).is_some());
        assert_eq!(drive.status() & NOT_CHANGED, 0);
    }

    #[test]
    fn motor_follows_its_line_only_when_selected() {
        let mut drive = Drive::new();
        drive.insert(disk());
        drive.set_control(!MOTOR);
        assert!(!drive.motor());
        drive.set_control(!MOTOR & !SELECT);
        assert!(drive.motor());
        assert_eq!(drive.status() & NOT_READY, 0);
        drive.set_control(!SELECT);
        assert!(drive.motor(), "the line is only looked at on selection");
        drive.set_control(0xff);
        drive.set_control(!SELECT);
        assert!(!drive.motor());
    }

    #[test]
    fn second_drive_has_its_own_select_line_and_tells_its_type() {
        let mut second = SecondDrive::new();
        second.set_control(!SELECT & !MOTOR);
        assert!(!second.drive.motor());
        assert_eq!(second.status(), 0x3c);
        second.set_control(!SELECT_SECOND);
        assert_eq!(second.status() & NOT_READY, 0, "its type, without a disk");
        second.set_control(0xff);
        second.set_control(!SELECT_SECOND & !MOTOR);
        assert!(second.drive.motor());
        assert_eq!(second.status() & NOT_READY, NOT_READY, "no disk");
        second.drive.insert(disk());
        assert_eq!(second.status() & NOT_READY, 0);
    }

    #[test]
    fn index_pulse_comes_once_per_turn() {
        let mut drive = Drive::new();
        drive.insert(disk());
        drive.set_control(!MOTOR & !SELECT);
        assert_eq!((0..MFM_BITS * 3).filter(|_| drive.rotate()).count(), 3);
    }

    #[test]
    fn write_protection() {
        let mut drive = Drive::new();
        let mut protected = disk().unwrap();
        protected.set_write_protected(true);
        drive.insert(Some(protected));
        drive.set_control(!MOTOR & !SELECT);
        assert_eq!(drive.status() & NOT_PROTECTED, 0);
        let before = drive.read_bit();
        drive.write_bit(!before);
        assert_eq!(drive.read_bit(), before);
    }
}
