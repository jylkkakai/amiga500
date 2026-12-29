//! The serial port. Nothing is connected, so it only sends.

use crate::paula::irq;
use crate::saved::saved;
use crate::Hardware;

/// Bits of SERDATR.
const BUFFER_EMPTY: u16 = 1 << 13;
const SHIFTER_EMPTY: u16 = 1 << 12;
/// The input line, which is high while nobody sends.
const INPUT: u16 = 1 << 11;

#[derive(Clone, Default)]
pub(crate) struct Serial {
    /// Colour clocks per bit, less one.
    pub period: u16,
    /// A word that waits until the one before it is sent.
    buffer: Option<u16>,
    /// The bits that are still to be sent, the next one lowest, and the colour
    /// clocks until then.
    shifter: Option<(u16, u16)>,
    /// Asks for an interrupt in the next clock.
    interrupt: bool,
}

saved!(struct Serial { period, buffer, shifter, interrupt });

impl Serial {
    pub fn status(&self) -> u16 {
        INPUT | (self.buffer.is_none() as u16 * BUFFER_EMPTY) | (self.shifter.is_none() as u16 * SHIFTER_EMPTY)
    }

    pub fn write(&mut self, word: u16) {
        self.buffer = Some(word);
    }

    /// Runs for one colour clock. Returns whether the buffer has become empty.
    /// The chip knows no word length: it sends until only zeros are left, so the
    /// stop bit is the highest one in the word.
    fn tick(&mut self) -> bool {
        self.shifter = match self.shifter {
            Some((bits, clocks @ 1..)) => Some((bits, clocks - 1)),
            Some((bits @ 1.., 0)) => Some((bits >> 1, self.period & 0x7fff)),
            _ => None,
        };
        if self.shifter.is_some() || self.buffer.is_none() {
            return false;
        }
        // The start bit comes first.
        self.shifter = self.buffer.take().map(|word| (word, self.period & 0x7fff));
        true
    }
}

impl Hardware {
    pub(crate) fn serial_clock(&mut self) {
        if std::mem::take(&mut self.serial.interrupt) {
            self.paula.intreq |= irq::TBE;
        }
        self.serial.interrupt = self.serial.tick();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Clocks until each status after writing two words.
    fn send(period: u16, word: u16) -> (usize, usize) {
        let mut serial = Serial {
            period,
            ..Serial::default()
        };
        assert_eq!(serial.status(), 0x3800);
        serial.write(word);
        assert!(serial.tick(), "the first word goes to the shifter at once");
        assert_eq!(serial.status(), 0x2800);
        serial.write(word);
        assert_eq!(serial.status(), 0x0800);
        let mut clocks = 0..;
        let second = clocks.find(|_| serial.tick()).unwrap() + 1;
        let end = clocks
            .find(|_| {
                serial.tick();
                serial.status() == 0x3800
            })
            .unwrap();
        (second, end + 1 - second)
    }

    #[test]
    fn sends_until_the_highest_bit() {
        // A start bit, eight data bits and a stop bit.
        assert_eq!(send(0, 0x1ff), (10, 10));
        assert_eq!(send(371, 0x141), (3720, 3720));
        assert_eq!(send(1, 0x001), (4, 4));
    }
}
