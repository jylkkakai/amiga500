//! Saves the complete state of the machine as bytes, and loads it again.
//!
//! Every part of the machine lists its fields once, with [`saved!`]. A missing
//! or an extra field does not compile. The names and types of all fields form
//! the layout; a state with another layout is refused.

use std::collections::VecDeque;
use std::fmt;

const MAGIC: &[u8; 8] = b"A500STAT";
/// Increase this if the same fields get another meaning.
const VERSION: u64 = 1;

#[derive(Debug, PartialEq, Eq)]
pub enum StateError {
    NotAState,
    OtherVersion,
    OtherRom,
    Damaged,
}

impl fmt::Display for StateError {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        f.write_str(match self {
            StateError::NotAState => "this is not a saved state",
            StateError::OtherVersion => "this state was saved by another version of the emulator",
            StateError::OtherRom => "this state was saved with another Kickstart ROM",
            StateError::Damaged => "the saved state is damaged",
        })
    }
}

impl std::error::Error for StateError {}

pub(crate) trait Saved: Sized {
    fn save(&self, out: &mut Vec<u8>);
    /// Takes the value off the front. Returns `None` if that is impossible.
    fn load(input: &mut &[u8]) -> Option<Self>;
    /// Describes the type, so that a change of it is noticed.
    fn layout(out: &mut String);
}

/// Implements [`Saved`] for a struct with all its fields, or for an enum
/// without data with all its variants. Fields after `without` are saved in
/// another way, and get their default when the rest is loaded.
macro_rules! saved {
    (struct $name:ident { $($field:ident),* $(,)? } $(without { $($other:ident),* })?) => {
        impl crate::saved::Saved for $name {
            fn save(&self, out: &mut Vec<u8>) {
                $(crate::saved::Saved::save(&self.$field, out);)*
            }
            fn load(input: &mut &[u8]) -> Option<Self> {
                Some($name {
                    $($field: crate::saved::Saved::load(input)?,)*
                    $($($other: Default::default(),)*)?
                })
            }
            fn layout(out: &mut String) {
                // Gives the type of a field to the compiler.
                fn field<S, T: crate::saved::Saved>(_: fn(&S) -> &T, out: &mut String) {
                    T::layout(out);
                }
                out.push_str(stringify!($name));
                $(
                    out.push_str(concat!(" ", stringify!($field), ":"));
                    field(|whole: &$name| &whole.$field, out);
                )*
                out.push(';');
            }
        }
    };
    (enum $name:ident { $($variant:ident),* $(,)? }) => {
        impl crate::saved::Saved for $name {
            fn save(&self, out: &mut Vec<u8>) {
                out.push(match self { $($name::$variant => $name::$variant as u8),* });
            }
            fn load(input: &mut &[u8]) -> Option<Self> {
                let byte = <u8 as crate::saved::Saved>::load(input)?;
                [$($name::$variant),*].into_iter().find(|&variant| variant as u8 == byte)
            }
            fn layout(out: &mut String) {
                out.push_str(concat!(stringify!($name $($variant)*), ";"));
            }
        }
    };
}
pub(crate) use saved;

macro_rules! saved_numbers {
    ($($number:ident)*) => {$(
        impl Saved for $number {
            fn save(&self, out: &mut Vec<u8>) {
                out.extend(self.to_le_bytes());
            }
            fn load(input: &mut &[u8]) -> Option<Self> {
                let (bytes, rest) = input.split_first_chunk()?;
                *input = rest;
                Some($number::from_le_bytes(*bytes))
            }
            fn layout(out: &mut String) {
                out.push_str(stringify!($number));
            }
        }
    )*};
}
saved_numbers!(u8 u16 u32 u64 u128 i16 i32 f32 f64);

impl Saved for usize {
    fn save(&self, out: &mut Vec<u8>) {
        (*self as u64).save(out);
    }
    fn load(input: &mut &[u8]) -> Option<Self> {
        u64::load(input)?.try_into().ok()
    }
    fn layout(out: &mut String) {
        out.push_str("usize");
    }
}

impl Saved for bool {
    fn save(&self, out: &mut Vec<u8>) {
        out.push(*self as u8);
    }
    fn load(input: &mut &[u8]) -> Option<Self> {
        match u8::load(input)? {
            0 => Some(false),
            1 => Some(true),
            _ => None,
        }
    }
    fn layout(out: &mut String) {
        out.push_str("bool");
    }
}

impl<T: Saved> Saved for Option<T> {
    fn save(&self, out: &mut Vec<u8>) {
        self.is_some().save(out);
        if let Some(value) = self {
            value.save(out);
        }
    }
    fn load(input: &mut &[u8]) -> Option<Self> {
        Some(if bool::load(input)? {
            Some(T::load(input)?)
        } else {
            None
        })
    }
    fn layout(out: &mut String) {
        out.push('?');
        T::layout(out);
    }
}

impl<T: Saved, U: Saved> Saved for (T, U) {
    fn save(&self, out: &mut Vec<u8>) {
        self.0.save(out);
        self.1.save(out);
    }
    fn load(input: &mut &[u8]) -> Option<Self> {
        Some((T::load(input)?, U::load(input)?))
    }
    fn layout(out: &mut String) {
        out.push('(');
        T::layout(out);
        out.push(',');
        U::layout(out);
        out.push(')');
    }
}

fn load_many<T: Saved>(count: usize, input: &mut &[u8]) -> Option<Vec<T>> {
    // Everything takes at least a byte.
    if count > input.len() {
        return None;
    }
    (0..count).map(|_| T::load(input)).collect()
}

impl<T: Saved, const N: usize> Saved for [T; N] {
    fn save(&self, out: &mut Vec<u8>) {
        self.iter().for_each(|value| value.save(out));
    }
    fn load(input: &mut &[u8]) -> Option<Self> {
        load_many(N, input)?.try_into().ok()
    }
    fn layout(out: &mut String) {
        out.push_str(&format!("[{N}]"));
        T::layout(out);
    }
}

/// Large arrays never pass over the stack.
impl<T: Saved, const N: usize> Saved for Box<[T; N]> {
    fn save(&self, out: &mut Vec<u8>) {
        (**self).save(out);
    }
    fn load(input: &mut &[u8]) -> Option<Self> {
        load_many(N, input)?.into_boxed_slice().try_into().ok()
    }
    fn layout(out: &mut String) {
        <[T; N]>::layout(out);
    }
}

impl<T: Saved> Saved for Vec<T> {
    fn save(&self, out: &mut Vec<u8>) {
        self.len().save(out);
        self.iter().for_each(|value| value.save(out));
    }
    fn load(input: &mut &[u8]) -> Option<Self> {
        let count = usize::load(input)?;
        load_many(count, input)
    }
    fn layout(out: &mut String) {
        out.push_str("[]");
        T::layout(out);
    }
}

impl<T: Saved> Saved for VecDeque<T> {
    fn save(&self, out: &mut Vec<u8>) {
        self.len().save(out);
        self.iter().for_each(|value| value.save(out));
    }
    fn load(input: &mut &[u8]) -> Option<Self> {
        Vec::load(input).map(Vec::into)
    }
    fn layout(out: &mut String) {
        Vec::<T>::layout(out);
    }
}

/// FNV-1a. This finds damage, not bad intentions.
pub(crate) fn hash(bytes: impl IntoIterator<Item = u8>) -> u64 {
    bytes.into_iter().fold(0xcbf2_9ce4_8422_2325, |hash, byte| {
        (hash ^ byte as u64).wrapping_mul(0x100_0000_01b3)
    })
}

fn layout_hash<T: Saved>() -> u64 {
    let mut layout = String::new();
    T::layout(&mut layout);
    hash(layout.bytes()) ^ VERSION
}

/// The value with a header, and a checksum at the end.
pub(crate) fn pack<T: Saved>(value: &T, rom: u64) -> Vec<u8> {
    let mut out = MAGIC.to_vec();
    layout_hash::<T>().save(&mut out);
    rom.save(&mut out);
    value.save(&mut out);
    let sum = hash(out.iter().copied());
    sum.save(&mut out);
    out
}

pub(crate) fn unpack<T: Saved>(bytes: &[u8], rom: u64) -> Result<T, StateError> {
    let mut input = bytes.strip_prefix(MAGIC).ok_or(StateError::NotAState)?;
    let (content, sum) = bytes.split_last_chunk().ok_or(StateError::Damaged)?;
    if hash(content.iter().copied()) != u64::from_le_bytes(*sum) {
        return Err(StateError::Damaged);
    }
    if u64::load(&mut input) != Some(layout_hash::<T>()) {
        return Err(StateError::OtherVersion);
    }
    if u64::load(&mut input) != Some(rom) {
        return Err(StateError::OtherRom);
    }
    let value = T::load(&mut input).ok_or(StateError::Damaged)?;
    if input.len() != sum.len() {
        return Err(StateError::Damaged);
    }
    Ok(value)
}
