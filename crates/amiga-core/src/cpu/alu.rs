//! Arithmetic and condition codes, without any bus activity.

use super::decode::{Alu, Shift, Size};

use crate::saved::saved;

/// The condition code register.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Flags {
    pub x: bool,
    pub n: bool,
    pub z: bool,
    pub v: bool,
    pub c: bool,
}

saved!(struct Flags { x, n, z, v, c });

impl Flags {
    pub fn to_bits(self) -> u16 {
        (self.x as u16) << 4 | (self.n as u16) << 3 | (self.z as u16) << 2 | (self.v as u16) << 1 | self.c as u16
    }

    pub fn from_bits(bits: u16) -> Flags {
        Flags {
            x: bits & 16 != 0,
            n: bits & 8 != 0,
            z: bits & 4 != 0,
            v: bits & 2 != 0,
            c: bits & 1 != 0,
        }
    }

    /// N and Z from the value, V and C cleared, X kept.
    pub fn set_logic(&mut self, value: u32, size: Size) {
        self.set_nz(value, size);
        self.v = false;
        self.c = false;
    }

    pub fn set_nz(&mut self, value: u32, size: Size) {
        self.n = value & size.sign_bit() != 0;
        self.z = value & size.mask() == 0;
    }

    /// Evaluates one of the sixteen condition codes.
    pub fn test(self, cc: u8) -> bool {
        let base = match cc >> 1 {
            0 => true,
            1 => !self.c && !self.z,
            2 => !self.c,
            3 => !self.z,
            4 => !self.v,
            5 => !self.n,
            6 => self.n == self.v,
            _ => !self.z && self.n == self.v,
        };
        base != (cc & 1 == 1)
    }

    /// `dst op src`. Comparison returns the difference without touching X.
    pub fn alu(&mut self, op: Alu, dst: u32, src: u32, size: Size) -> u32 {
        match op {
            Alu::Add => self.add(dst, src, false, size),
            Alu::Sub => self.sub(dst, src, false, size),
            Alu::Cmp => {
                let x = self.x;
                let result = self.sub(dst, src, false, size);
                self.x = x;
                result
            }
            Alu::Or => self.logic(dst | src, size),
            Alu::And => self.logic(dst & src, size),
            Alu::Eor => self.logic(dst ^ src, size),
        }
    }

    fn logic(&mut self, value: u32, size: Size) -> u32 {
        self.set_logic(value, size);
        value & size.mask()
    }

    fn add(&mut self, dst: u32, src: u32, carry: bool, size: Size) -> u32 {
        let (dst, src) = (dst & size.mask(), src & size.mask());
        let wide = dst as u64 + src as u64 + carry as u64;
        let result = wide as u32 & size.mask();
        self.set_nz(result, size);
        self.v = (dst ^ result) & (src ^ result) & size.sign_bit() != 0;
        self.c = wide > size.mask() as u64;
        self.x = self.c;
        result
    }

    fn sub(&mut self, dst: u32, src: u32, borrow: bool, size: Size) -> u32 {
        let (dst, src) = (dst & size.mask(), src & size.mask());
        let result = dst.wrapping_sub(src).wrapping_sub(borrow as u32) & size.mask();
        self.set_nz(result, size);
        self.v = (dst ^ src) & (dst ^ result) & size.sign_bit() != 0;
        self.c = (src as u64 + borrow as u64) > dst as u64;
        self.x = self.c;
        result
    }

    /// ADDX, SUBX and NEGX: Z is only ever cleared.
    pub fn extended(&mut self, sub: bool, dst: u32, src: u32, size: Size) -> u32 {
        let z = self.z;
        let x = self.x;
        let result = if sub {
            self.sub(dst, src, x, size)
        } else {
            self.add(dst, src, x, size)
        };
        self.z &= z;
        result
    }

    /// ABCD. N and V are officially undefined; these are the values the chip
    /// produces, also for digits above nine.
    pub fn abcd(&mut self, dst: u8, src: u8) -> u8 {
        let (a, b) = (dst as u32, src as u32);
        let sum = a + b + self.x as u32;
        let binary_carry = ((a & b) | (!sum & a) | (!sum & b)) & 0x88;
        let decimal_carry = ((sum + 0x66) ^ sum) & 0x110;
        let carries = binary_carry | decimal_carry >> 1;
        let result = sum + carries - (carries >> 2);
        self.finish_bcd(result, binary_carry | (sum & !result), !sum & result)
    }

    /// SBCD, and NBCD with `dst` zero.
    pub fn sbcd(&mut self, dst: u8, src: u8) -> u8 {
        let (a, b) = (dst as u32, src as u32);
        let diff = a.wrapping_sub(b).wrapping_sub(self.x as u32);
        let borrows = ((!a & b) | (diff & !a) | (diff & b)) & 0x88;
        let result = diff.wrapping_sub(borrows - (borrows >> 2));
        self.finish_bcd(result, borrows | (!diff & result), diff & !result)
    }

    fn finish_bcd(&mut self, result: u32, carry: u32, overflow: u32) -> u8 {
        self.c = carry & 0x80 != 0;
        self.x = self.c;
        self.v = overflow & 0x80 != 0;
        self.n = result & 0x80 != 0;
        self.z &= result & 0xff == 0;
        result as u8
    }

    pub fn shift(&mut self, kind: Shift, left: bool, value: u32, count: u32, size: Size) -> u32 {
        let msb = size.sign_bit();
        let mut v = value & size.mask();
        self.v = false;
        // Without a shift, C is cleared, except that ROXL and ROXR copy X.
        self.c = kind == Shift::RotateX && self.x;
        for _ in 0..count {
            let out = v & if left { msb } else { 1 } != 0;
            let sign = v & msb != 0;
            let fill = match kind {
                Shift::Arithmetic => !left && sign,
                Shift::Logical => false,
                Shift::RotateX => self.x,
                Shift::Rotate => out,
            };
            v = if left {
                (v << 1 | fill as u32) & size.mask()
            } else {
                v >> 1 | if fill { msb } else { 0 }
            };
            self.c = out;
            if kind != Shift::Rotate {
                self.x = out;
            }
            if kind == Shift::Arithmetic && left {
                self.v |= (v & msb != 0) != sign;
            }
        }
        self.set_nz(v, size);
        v
    }
}

/// Internal cycles of MULU and MULS after the operand has been fetched.
pub fn mul_cycles(src: u16, signed: bool) -> u32 {
    let pattern = if signed { (src << 1) ^ src } else { src };
    34 + 2 * pattern.count_ones()
}

/// Total cycles of DIVU including the final prefetch, excluding the operand.
/// The microcode takes a different path per quotient bit.
pub fn divu_cycles(dividend: u32, divisor: u16) -> u32 {
    let high_divisor = (divisor as u32) << 16;
    let mut rest = dividend;
    let mut half_cycles = 38;
    for _ in 0..15 {
        let carry = rest & 0x8000_0000 != 0;
        rest <<= 1;
        if carry {
            rest = rest.wrapping_sub(high_divisor);
        } else if rest >= high_divisor {
            rest -= high_divisor;
            half_cycles += 1;
        } else {
            half_cycles += 2;
        }
    }
    half_cycles * 2
}

/// Total cycles of DIVS, like [`divu_cycles`].
pub fn divs_cycles(dividend: i32, divisor: i16) -> u32 {
    let sign = (dividend < 0) as u32;
    let (a, b) = (dividend.unsigned_abs(), divisor.unsigned_abs() as u32);
    if a >> 16 >= b {
        return (8 + sign) * 2;
    }
    let zeros = ((a / b) >> 1 & 0x7fff).count_zeros() - 17;
    let signs = match (divisor < 0, dividend < 0) {
        (false, false) => 60,
        (false, true) => 63,
        (true, false) => 61,
        (true, true) => 62,
    };
    (signs + zeros) * 2
}
