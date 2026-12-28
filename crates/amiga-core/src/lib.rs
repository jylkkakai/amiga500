//! Amiga 500 emulation core.
//!
//! This crate has no window, audio or file access, and is deterministic: the
//! same input always gives the same output.

mod agnus;
mod blitter;
pub mod bus;
mod cia;
mod copper;
pub mod cpu;
mod custom;
mod denise;
mod disk;
mod disk_dma;
mod drive;
mod hardware;
mod input;
mod machine;
mod memory;
mod paula;
mod sprites;

pub use bus::{Bus, FunctionCode, Lanes};
pub use cpu::Cpu;
pub use denise::{FRAME_HEIGHT, FRAME_WIDTH};
pub use disk::{Disk, DiskError, ADF_SIZE};
pub use hardware::Hardware;
pub use machine::Machine;
pub use memory::RomError;
