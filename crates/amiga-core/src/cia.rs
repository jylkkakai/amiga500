//! 8520 Complex Interface Adapter. An A500 has two.

use crate::saved::saved;

const ICR_TIMER_A: u8 = 1;
const ICR_TIMER_B: u8 = 2;
const ICR_ALARM: u8 = 4;
const ICR_SERIAL: u8 = 8;
const ICR_FLAG: u8 = 16;

const CR_START: u8 = 0x01;
const CR_ONE_SHOT: u8 = 0x08;
const CR_LOAD: u8 = 0x10;
const CRA_COUNT_CNT: u8 = 0x20;
const CRA_SERIAL_OUT: u8 = 0x40;
const CRB_ALARM: u8 = 0x80;

#[derive(Clone, Debug)]
struct Timer {
    counter: u16,
    latch: u16,
    control: u8,
}

saved!(struct Timer { counter, latch, control });

impl Timer {
    fn new() -> Timer {
        Timer {
            counter: 0xffff,
            latch: 0xffff,
            control: 0,
        }
    }

    /// Counts once. Returns true on underflow, after `latch + 1` counts.
    fn count(&mut self) -> bool {
        if self.control & CR_START == 0 {
            return false;
        }
        if self.counter > 0 {
            self.counter -= 1;
            return false;
        }
        self.counter = self.latch;
        if self.control & CR_ONE_SHOT != 0 {
            self.control &= !CR_START;
        }
        true
    }

    fn write_low(&mut self, value: u8) {
        self.latch = self.latch & 0xff00 | value as u16;
    }

    /// The high byte also loads a stopped timer, and starts it in one-shot mode.
    fn write_high(&mut self, value: u8) {
        self.latch = self.latch & 0xff | (value as u16) << 8;
        if self.control & CR_ONE_SHOT != 0 {
            self.counter = self.latch;
            self.control |= CR_START;
        } else if self.control & CR_START == 0 {
            self.counter = self.latch;
        }
    }

    fn write_control(&mut self, value: u8) {
        if value & CR_LOAD != 0 {
            self.counter = self.latch;
        }
        self.control = value & !CR_LOAD;
    }
}

#[derive(Clone, Debug)]
pub(crate) struct Cia {
    /// Output registers and data direction of ports A and B.
    port: [u8; 2],
    direction: [u8; 2],
    /// Levels that the outside world puts on input pins.
    pub input: [u8; 2],
    timer_a: Timer,
    timer_b: Timer,
    /// 24-bit event counter, usually called time of day.
    tod: u32,
    tod_latch: Option<u32>,
    tod_stopped: bool,
    alarm: u32,
    serial: u8,
    /// The serial port has been switched to output and back.
    handshake: bool,
    icr_data: u8,
    icr_mask: u8,
}

saved!(struct Cia {
    port, direction, input, timer_a, timer_b, tod, tod_latch, tod_stopped, alarm, serial, handshake,
    icr_data, icr_mask,
});

impl Cia {
    pub fn new() -> Cia {
        Cia {
            port: [0; 2],
            direction: [0; 2],
            input: [0xff; 2],
            timer_a: Timer::new(),
            timer_b: Timer::new(),
            tod: 0,
            tod_latch: None,
            tod_stopped: true,
            alarm: 0,
            serial: 0,
            handshake: false,
            icr_data: 0,
            icr_mask: 0,
        }
    }

    /// A reset leaves the levels on the input pins alone.
    pub fn reset(&mut self) {
        *self = Cia {
            input: self.input,
            ..Cia::new()
        };
    }

    /// Level on the pins of port A (0) or B (1). Undriven pins are pulled up.
    pub fn pins(&self, port: usize) -> u8 {
        self.port[port] & self.direction[port] | self.input[port] & !self.direction[port]
    }

    pub fn irq(&self) -> bool {
        self.icr_data & self.icr_mask != 0
    }

    /// One cycle of the E clock.
    pub fn tick(&mut self) {
        let underflow_a = self.timer_a.control & CRA_COUNT_CNT == 0 && self.timer_a.count();
        if underflow_a {
            self.icr_data |= ICR_TIMER_A;
        }
        let count_b = match self.timer_b.control >> 5 & 3 {
            0 => true,
            // The CNT pin is not connected to anything that counts.
            1 => false,
            _ => underflow_a,
        };
        if count_b && self.timer_b.count() {
            self.icr_data |= ICR_TIMER_B;
        }
    }

    /// A pulse on the FLAG pin.
    pub fn flag(&mut self) {
        self.icr_data |= ICR_FLAG;
    }

    /// A byte has arrived at the serial port.
    pub fn receive(&mut self, byte: u8) {
        if self.timer_a.control & CRA_SERIAL_OUT == 0 {
            self.serial = byte;
            self.icr_data |= ICR_SERIAL;
        }
    }

    /// Whether the serial line has been pulled low since the last call, which
    /// is how a byte from the keyboard is confirmed.
    pub fn take_handshake(&mut self) -> bool {
        std::mem::take(&mut self.handshake)
    }

    /// A pulse on the TOD pin.
    pub fn tick_tod(&mut self) {
        if !self.tod_stopped {
            self.tod = (self.tod + 1) & 0xff_ffff;
            self.check_alarm();
        }
    }

    fn check_alarm(&mut self) {
        if self.tod == self.alarm {
            self.icr_data |= ICR_ALARM;
        }
    }

    pub fn read(&mut self, reg: u8) -> u8 {
        match reg {
            0 | 1 => self.pins(reg as usize),
            2 | 3 => self.direction[reg as usize - 2],
            4 => self.timer_a.counter as u8,
            5 => (self.timer_a.counter >> 8) as u8,
            6 => self.timer_b.counter as u8,
            7 => (self.timer_b.counter >> 8) as u8,
            // Reading the high byte freezes the value until the low byte is read.
            8 => self.tod_latch.take().unwrap_or(self.tod) as u8,
            9 => (self.tod_latch.unwrap_or(self.tod) >> 8) as u8,
            10 => (*self.tod_latch.get_or_insert(self.tod) >> 16) as u8,
            12 => self.serial,
            13 => {
                let value = self.icr_data | (self.irq() as u8) << 7;
                self.icr_data = 0;
                value
            }
            14 => self.timer_a.control,
            15 => self.timer_b.control,
            _ => 0xff,
        }
    }

    pub fn write(&mut self, reg: u8, value: u8) {
        match reg {
            0 | 1 => self.port[reg as usize] = value,
            2 | 3 => self.direction[reg as usize - 2] = value,
            4 => self.timer_a.write_low(value),
            5 => self.timer_a.write_high(value),
            6 => self.timer_b.write_low(value),
            7 => self.timer_b.write_high(value),
            8..=10 => {
                let shift = 8 * (reg as u32 - 8);
                let alarm = self.timer_b.control & CRB_ALARM != 0;
                let target = if alarm { &mut self.alarm } else { &mut self.tod };
                *target = *target & !(0xff << shift) | (value as u32) << shift;
                if !alarm {
                    // Writing stops the counter until the low byte is written.
                    self.tod_stopped = reg != 8;
                }
                self.check_alarm();
            }
            12 => self.serial = value,
            13 => {
                if value & 0x80 != 0 {
                    self.icr_mask |= value & 0x1f;
                } else {
                    self.icr_mask &= !value;
                }
            }
            14 => {
                self.handshake |= self.timer_a.control & !value & CRA_SERIAL_OUT != 0;
                self.timer_a.write_control(value);
            }
            15 => self.timer_b.write_control(value),
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ticks_until_irq(cia: &mut Cia, limit: u32) -> Option<u32> {
        (1..=limit).find(|_| {
            cia.tick();
            cia.irq()
        })
    }

    #[test]
    fn continuous_timer_underflows_every_latch_plus_one() {
        let mut cia = Cia::new();
        cia.write(13, 0x81);
        cia.write(4, 9);
        cia.write(5, 0);
        cia.write(14, 0x01);
        assert_eq!(ticks_until_irq(&mut cia, 100), Some(10));
        assert_eq!(cia.read(13), 0x81);
        assert!(!cia.irq(), "reading ICR clears it");
        assert_eq!(ticks_until_irq(&mut cia, 100), Some(10));
    }

    #[test]
    fn one_shot_timer_starts_on_high_byte_and_stops() {
        let mut cia = Cia::new();
        cia.write(13, 0x82);
        cia.write(15, 0x08);
        cia.write(6, 4);
        assert_eq!(ticks_until_irq(&mut cia, 50), None);
        cia.write(7, 0);
        assert_eq!(ticks_until_irq(&mut cia, 50), Some(5));
        assert_eq!(cia.read(15) & 1, 0);
        cia.read(13);
        assert_eq!(ticks_until_irq(&mut cia, 50), None);
    }

    #[test]
    fn timer_b_counts_timer_a() {
        let mut cia = Cia::new();
        cia.write(13, 0x82);
        cia.write(4, 4);
        cia.write(5, 0);
        cia.write(6, 2);
        cia.write(7, 0);
        cia.write(15, 0x41);
        cia.write(14, 0x01);
        assert_eq!(ticks_until_irq(&mut cia, 100), Some(15));
    }

    #[test]
    fn masked_sources_are_recorded_without_irq() {
        let mut cia = Cia::new();
        cia.write(4, 0);
        cia.write(5, 0);
        cia.write(14, 0x01);
        cia.tick();
        assert!(!cia.irq());
        assert_eq!(cia.read(13), 0x01);
    }

    #[test]
    fn tod_latches_and_raises_alarm() {
        let mut cia = Cia::new();
        cia.write(13, 0x84);
        cia.write(15, 0x80);
        for (reg, value) in [(10, 0x01), (9, 0x00), (8, 0x01)] {
            cia.write(reg, value);
        }
        cia.write(15, 0);
        for (reg, value) in [(10, 0x00), (9, 0xff), (8, 0xff)] {
            cia.write(reg, value);
        }
        cia.read(13);
        assert_eq!(cia.read(10), 0x00);
        cia.tick_tod();
        assert!(!cia.irq());
        assert_eq!(
            (cia.read(9), cia.read(8)),
            (0xff, 0xff),
            "value from when the high byte was read"
        );
        assert_eq!((cia.read(10), cia.read(9), cia.read(8)), (1, 0, 0));
        cia.tick_tod();
        assert!(cia.irq());
    }

    #[test]
    fn ports_mix_outputs_and_inputs() {
        let mut cia = Cia::new();
        assert_eq!(cia.pins(0), 0xff, "pins are pulled up after reset");
        cia.write(2, 0x0f);
        cia.write(0, 0x05);
        cia.input[0] = 0x3f;
        assert_eq!(cia.read(0), 0x35);
    }
}
