//! Mouse and keyboard.

use std::collections::VecDeque;

use crate::saved::saved;

/// Fastest movement per frame that software can still follow.
const MAX_STEP: i32 = 100;

/// The mouse in port 1.
#[derive(Clone, Default)]
pub(crate) struct Mouse {
    /// Movement that software has not seen yet.
    waiting: [i32; 2],
    counters: [u8; 2],
    pub left: bool,
    pub right: bool,
}

saved!(struct Mouse { waiting, counters, left, right });

impl Mouse {
    pub fn move_by(&mut self, x: i32, y: i32) {
        self.waiting[0] += x;
        self.waiting[1] += y;
    }

    /// Passes on movement once per frame, because the counters only have eight
    /// bits and software works with differences.
    pub fn start_frame(&mut self) {
        for (waiting, counter) in self.waiting.iter_mut().zip(&mut self.counters) {
            let step = (*waiting).clamp(-MAX_STEP, MAX_STEP);
            *waiting -= step;
            *counter = counter.wrapping_add(step as u8);
        }
    }

    /// JOY0DAT.
    pub fn joydat(&self) -> u16 {
        u16::from_be_bytes([self.counters[1], self.counters[0]])
    }
}

/// What a joystick with one button is doing.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Joystick {
    pub up: bool,
    pub down: bool,
    pub left: bool,
    pub right: bool,
    pub fire: bool,
}

saved!(struct Joystick { up, down, left, right, fire });

impl Joystick {
    /// JOY1DAT. The switches appear as if they were a mouse that has moved.
    pub(crate) fn joydat(&self) -> u16 {
        let pair = |high: bool, low: bool| (high as u16) << 1 | (high ^ low) as u16;
        pair(self.left, self.up) << 8 | pair(self.right, self.down)
    }
}

const POWER_UP_START: u8 = 0xfd;
const POWER_UP_END: u8 = 0xfe;
const KEY_UP: u8 = 0x80;

/// About one millisecond per byte, in colour clocks.
const SEND_TIME: u32 = 3547;
/// After 143 milliseconds without a handshake, the byte is sent again.
const TIMEOUT: u32 = 507_000;

const CONTROL: u8 = 0x63;
const LEFT_AMIGA: u8 = 0x66;
const RIGHT_AMIGA: u8 = 0x67;

/// The keyboard has its own processor and sends one byte per key event. The
/// Amiga has to confirm each.
#[derive(Clone)]
pub(crate) struct Keyboard {
    queue: VecDeque<u8>,
    down: u128,
    /// The first byte in the queue has been sent but not confirmed.
    sent: bool,
    timer: u32,
}

saved!(struct Keyboard { queue, down, sent, timer });

impl Keyboard {
    pub fn new() -> Keyboard {
        let queue = VecDeque::from([POWER_UP_START, POWER_UP_END]);
        Keyboard {
            queue,
            down: 0,
            sent: false,
            timer: SEND_TIME,
        }
    }

    /// A key goes down or up. Returns true if Control and both Amiga keys are
    /// down, which resets the computer.
    pub fn key(&mut self, code: u8, down: bool) -> bool {
        let mask = 1u128 << (code & 0x7f);
        if (self.down & mask != 0) != down {
            self.down ^= mask;
            self.queue.push_back(code & 0x7f | if down { 0 } else { KEY_UP });
        }
        down && [CONTROL, LEFT_AMIGA, RIGHT_AMIGA]
            .iter()
            .all(|key| self.down >> key & 1 == 1)
    }

    /// The Amiga has confirmed the last byte.
    pub fn handshake(&mut self) {
        if self.sent {
            self.queue.pop_front();
            self.sent = false;
            self.timer = SEND_TIME;
        }
    }

    /// One colour clock. Returns a byte for the serial port of CIA-A, in the
    /// form it has on the wire: rotated and inverted.
    pub fn tick(&mut self) -> Option<u8> {
        let &code = self.queue.front()?;
        self.timer -= 1;
        if self.timer > 0 {
            return None;
        }
        self.sent = true;
        self.timer = TIMEOUT;
        Some(!code.rotate_left(1))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn next_byte(keyboard: &mut Keyboard, limit: u32) -> Option<u8> {
        (0..limit).find_map(|_| keyboard.tick())
    }

    #[test]
    fn mouse_movement_is_spread_over_frames() {
        let mut mouse = Mouse::default();
        mouse.move_by(250, -3);
        mouse.start_frame();
        assert_eq!(mouse.joydat(), 0xfd64);
        mouse.start_frame();
        mouse.start_frame();
        mouse.start_frame();
        assert_eq!(mouse.joydat(), 0xfdfa);
    }

    #[test]
    fn keys_wait_for_the_handshake() {
        let mut keyboard = Keyboard::new();
        for code in [POWER_UP_START, POWER_UP_END] {
            assert_eq!(next_byte(&mut keyboard, SEND_TIME), Some(!code.rotate_left(1)));
            keyboard.handshake();
        }
        keyboard.key(0x45, true);
        keyboard.key(0x45, true);
        keyboard.key(0x45, false);
        assert_eq!(next_byte(&mut keyboard, SEND_TIME), Some(!0x8a));
        assert_eq!(next_byte(&mut keyboard, SEND_TIME * 2), None);
        assert_eq!(next_byte(&mut keyboard, TIMEOUT), Some(!0x8a), "sent again");
        keyboard.handshake();
        assert_eq!(next_byte(&mut keyboard, SEND_TIME), Some(!0x8b));
        keyboard.handshake();
        assert_eq!(next_byte(&mut keyboard, TIMEOUT), None, "held keys do not repeat");
    }

    #[test]
    fn reset_combination() {
        let mut keyboard = Keyboard::new();
        assert!(!keyboard.key(CONTROL, true));
        assert!(!keyboard.key(LEFT_AMIGA, true));
        assert!(keyboard.key(RIGHT_AMIGA, true));
        assert!(!keyboard.key(RIGHT_AMIGA, false));
    }
}
