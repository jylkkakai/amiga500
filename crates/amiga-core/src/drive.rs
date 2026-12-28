//! Floppy drive DF0. For now it never contains a disk.

const SELECT: u8 = 0x08;
const DIRECTION: u8 = 0x02;
const STEP: u8 = 0x01;
const LAST_CYLINDER: u8 = 81;

const NOT_CHANGED: u8 = 0x04;
const NOT_TRACK_0: u8 = 0x10;

pub(crate) struct Drive {
    /// Last value of CIA-B port B. All signals are active low.
    control: u8,
    cylinder: u8,
}

impl Drive {
    pub fn new() -> Drive {
        Drive {
            control: 0xff,
            cylinder: 0,
        }
    }

    pub fn set_control(&mut self, value: u8) {
        let stepped = self.control & STEP == 0 && value & STEP != 0;
        if stepped && value & SELECT == 0 {
            if value & DIRECTION != 0 {
                self.cylinder = self.cylinder.saturating_sub(1);
            } else {
                self.cylinder = (self.cylinder + 1).min(LAST_CYLINDER);
            }
        }
        self.control = value;
    }

    /// Bits 2-5 of CIA-A port A: disk change, write protect, track 0, ready.
    pub fn status(&self) -> u8 {
        let mut status = 0x3c;
        if self.control & SELECT == 0 {
            status &= !NOT_CHANGED;
            if self.cylinder == 0 {
                status &= !NOT_TRACK_0;
            }
        }
        status
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn step(drive: &mut Drive, direction: u8) {
        let base = !SELECT & !DIRECTION | direction;
        drive.set_control(base & !STEP);
        drive.set_control(base);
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
        assert_eq!(drive.status() & NOT_CHANGED, 0, "no disk");
    }
}
