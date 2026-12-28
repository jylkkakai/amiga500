//! Amiga 500 emulation core.
//!
//! This crate has no window, audio or file access, and is deterministic: the
//! same input always gives the same output.

pub mod bus;
pub mod cpu;

pub use bus::{Bus, FunctionCode, Lanes};
pub use cpu::Cpu;
