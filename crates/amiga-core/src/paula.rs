//! Paula's interrupt controller.

use crate::saved::saved;

pub(crate) mod irq {
    pub const TBE: u16 = 1 << 0;
    pub const DSKBLK: u16 = 1 << 1;
    pub const PORTS: u16 = 1 << 3;
    pub const VERTB: u16 = 1 << 5;
    pub const BLIT: u16 = 1 << 6;
    /// The first of the four sound channels.
    pub const AUD0: u16 = 1 << 7;
    pub const DSKSYN: u16 = 1 << 12;
    pub const EXTER: u16 = 1 << 13;
    pub const MASTER: u16 = 1 << 14;
}

/// CPU level of each interrupt source, from bit 0.
const LEVELS: [u8; 14] = [1, 1, 1, 2, 3, 3, 3, 4, 4, 4, 4, 5, 5, 6];

#[derive(Clone, Default)]
pub(crate) struct Paula {
    pub intena: u16,
    pub intreq: u16,
    pub adkcon: u16,
}

saved!(struct Paula { intena, intreq, adkcon });

/// Registers whose bit 15 says whether the other bits are set or cleared.
pub(crate) fn set_clear(register: &mut u16, value: u16) {
    if value & 0x8000 != 0 {
        *register |= value & 0x7fff;
    } else {
        *register &= !value;
    }
}

impl Paula {
    pub fn level(&self) -> u8 {
        if self.intena & irq::MASTER == 0 {
            return 0;
        }
        let active = self.intena & self.intreq & 0x3fff;
        match active.checked_ilog2() {
            Some(bit) => LEVELS[bit as usize],
            None => 0,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn highest_enabled_request_sets_the_level() {
        let mut paula = Paula {
            intreq: 0x3fff,
            ..Paula::default()
        };
        assert_eq!(paula.level(), 0);
        for (bit, level) in LEVELS.iter().enumerate() {
            paula.intena = 1 << bit;
            assert_eq!(paula.level(), 0, "master enable is off");
            paula.intena |= irq::MASTER;
            assert_eq!(paula.level(), *level);
        }
        paula.intena = 0x7fff;
        assert_eq!(paula.level(), 6);
    }

    #[test]
    fn set_and_clear() {
        let mut register = 0x0011;
        set_clear(&mut register, 0x8100);
        assert_eq!(register, 0x0111);
        set_clear(&mut register, 0x0010);
        assert_eq!(register, 0x0101);
    }
}
