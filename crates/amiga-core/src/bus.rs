//! The connection between the CPU and the rest of the machine.

/// Which halves of the 16-bit data bus take part in an access.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Lanes {
    /// Both bytes.
    Word,
    /// The even byte, on data lines 8-15 (UDS).
    Upper,
    /// The odd byte, on data lines 0-7 (LDS).
    Lower,
}

/// The function code the CPU puts on FC0-FC2.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum FunctionCode {
    UserData = 1,
    UserProgram = 2,
    SupervisorData = 5,
    SupervisorProgram = 6,
}

/// Everything the CPU can see.
///
/// The bus owns time. `read` and `write` each take four CPU cycles plus any
/// wait states the implementation adds, and `idle` takes the given number.
/// Addresses are 24 bits and always even; `lanes` selects a single byte.
pub trait Bus {
    fn read(&mut self, addr: u32, lanes: Lanes, fc: FunctionCode) -> u16;

    /// For byte writes the byte is present in both halves of `data`.
    fn write(&mut self, addr: u32, data: u16, lanes: Lanes, fc: FunctionCode);

    /// The CPU works internally without using the bus.
    fn idle(&mut self, cycles: u32);

    /// A four-cycle access to an odd address. The CPU never asserts the address
    /// strobe, so no device responds.
    fn misaligned(&mut self, _addr: u32, _write: bool, _fc: FunctionCode) {
        self.idle(4);
    }

    /// Current interrupt request level, 0-7.
    fn interrupt_level(&mut self) -> u8 {
        0
    }

    /// Four-cycle interrupt acknowledge. Returns the vector number. The default
    /// is autovectoring, as used by the Amiga.
    fn acknowledge_interrupt(&mut self, level: u8) -> u8 {
        self.idle(4);
        24 + level
    }

    /// The `RESET` instruction pulls the reset line of external devices.
    fn reset_devices(&mut self) {}
}
