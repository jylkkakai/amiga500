//! Disks packed by the Disk Masher System, in DMS files.
//!
//! A header is followed by the tracks of the disk (both sides together), each
//! with a header of its own that tells how it is packed. The packers keep the
//! text they have seen from one track to the next, unless a flag says that the
//! next track starts afresh.

use crate::disk::{DiskError, ADF_SIZE};

pub(crate) const MAGIC: &[u8] = b"DMS!";
const HEADER: usize = 56;
const TRACK_MAGIC: &[u8] = b"TR";
const TRACK_HEADER: usize = 20;
/// Both sides of a cylinder.
const TRACK: usize = 2 * 11 * 512;
const TRACKS: usize = ADF_SIZE / TRACK;
/// Shorter tracks with an ordinary number hold notes, not a part of the disk.
const SHORTEST: usize = 2048;

/// Flag of a file that needs a password.
const ENCRYPTED: u16 = 2;

/// Flags of a track.
const KEEP_TEXT: u8 = 1;
const NEW_TREES: u8 = 2;
const RUNS: u8 = 4;

/// Unpacks a file to an ADF image.
pub(crate) fn unpack(file: &[u8]) -> Result<Vec<u8>, DiskError> {
    let header = file.get(..HEADER).ok_or(DiskError::TooShort)?;
    if crc(&header[4..54]) != word(header, 54) {
        return Err(DiskError::Damaged(None));
    }
    if word(header, 10) & ENCRYPTED != 0 {
        return Err(DiskError::Encrypted);
    }
    let mut adf = vec![0; ADF_SIZE];
    let expected = usize::from(word(header, 24)) << 16 | usize::from(word(header, 26));
    let mut total = 0;
    let mut found = false;
    let mut unpacker = Unpacker::new();
    let mut rest = &file[HEADER..];
    while rest.starts_with(TRACK_MAGIC) {
        let header = rest.get(..TRACK_HEADER).ok_or(DiskError::TooShort)?;
        let number = usize::from(word(header, 2));
        let damaged = DiskError::Damaged(Some(number));
        if crc(&header[..18]) != word(header, 18) {
            return Err(damaged);
        }
        let end = TRACK_HEADER + usize::from(word(header, 6));
        let data = rest.get(TRACK_HEADER..end).ok_or(DiskError::TooShort)?;
        rest = &rest[end..];
        let len = usize::from(word(header, 10));
        total += len;
        // Banners and descriptions have numbers from 80.
        if number >= TRACKS || len <= SHORTEST {
            continue;
        }
        if len > TRACK {
            return Err(DiskError::Track(number));
        }
        if crc(data) != word(header, 16) {
            return Err(damaged);
        }
        let (flags, mode) = (header[12], header[13]);
        if mode > 6 {
            return Err(DiskError::Track(number));
        }
        let track = unpacker.track(data, mode, flags, usize::from(word(header, 8)), len);
        let track = track.filter(|track| track.len() == len && sum(track) == word(header, 14));
        adf[number * TRACK..][..len].copy_from_slice(&track.ok_or(damaged)?);
        found = true;
    }
    // Notes that were added later are not in the length the header tells.
    if !found || total < expected {
        return Err(DiskError::TooShort);
    }
    Ok(adf)
}

fn word(data: &[u8], at: usize) -> u16 {
    u16::from_be_bytes([data[at], data[at + 1]])
}

fn sum(data: &[u8]) -> u16 {
    data.iter().fold(0, |sum, &byte| sum.wrapping_add(byte.into()))
}

/// CRC-16 with the polynomial $8005, lowest bit first.
fn crc(data: &[u8]) -> u16 {
    data.iter().fold(0, |crc, &byte| {
        (0..8).fold(crc ^ u16::from(byte), |crc, _| {
            crc >> 1 ^ if crc & 1 != 0 { 0xa001 } else { 0 }
        })
    })
}

/// The packed data, highest bit first. Zeros follow after its end, as some codes
/// at the end are cut short; the check sum finds data that is really missing.
struct Bits<'a> {
    data: &'a [u8],
    at: usize,
}

impl Bits<'_> {
    fn bit(&mut self) -> usize {
        let byte = self.data.get(self.at / 8).copied().unwrap_or(0);
        let bit = byte >> (7 - self.at % 8) & 1;
        self.at += 1;
        bit.into()
    }

    fn get(&mut self, count: usize) -> usize {
        (0..count).fold(0, |value, _| value << 1 | self.bit())
    }
}

/// Copies end at `size`, even in the middle.
struct Output {
    bytes: Vec<u8>,
    size: usize,
}

impl Output {
    fn full(&self) -> bool {
        self.bytes.len() >= self.size
    }
}

const TEXT: usize = 0x4000;

/// The text seen so far, in a ring of which each packer uses a part.
struct Text {
    ring: Vec<u8>,
}

impl Text {
    fn put(&mut self, at: &mut usize, mask: usize, byte: u8, output: &mut Output) {
        self.ring[*at & mask] = byte;
        *at = (*at + 1) & mask;
        output.bytes.push(byte);
    }

    /// Repeats `len` bytes from `back` + 1 bytes ago.
    fn copy(&mut self, at: &mut usize, mask: usize, back: usize, len: usize, output: &mut Output) {
        for _ in 0..len {
            if output.full() {
                break;
            }
            let byte = self.ring[at.wrapping_sub(back + 1) & mask];
            self.put(at, mask, byte, output);
        }
    }
}

struct Unpacker {
    text: Text,
    quick_at: usize,
    medium_at: usize,
    deep_at: usize,
    heavy_at: usize,
    deep: AdaptiveTree,
    /// How far back the last copy of the heavy packer was.
    heavy_back: usize,
    heavy_codes: Codes,
    heavy_distances: Codes,
}

impl Unpacker {
    fn new() -> Unpacker {
        Unpacker {
            text: Text { ring: vec![0; TEXT] },
            quick_at: 251,
            medium_at: 0x3fbe,
            deep_at: 0x3fc4,
            heavy_at: 0,
            deep: AdaptiveTree::new(),
            heavy_back: 0,
            heavy_codes: Codes::Single(0),
            heavy_distances: Codes::Single(0),
        }
    }

    /// `packed_len` is the length before runs of equal bytes are filled in.
    fn track(&mut self, data: &[u8], mode: u8, flags: u8, packed_len: usize, len: usize) -> Option<Vec<u8>> {
        let mut bits = Bits { data, at: 0 };
        let mut output = Output {
            bytes: Vec::with_capacity(packed_len),
            size: packed_len,
        };
        let track = match mode {
            0 => Some(data.to_vec()),
            1 => fill_runs(data, len),
            2 => {
                self.quick(&mut bits, &mut output);
                fill_runs(&output.bytes, len)
            }
            3 => {
                self.medium(&mut bits, &mut output);
                fill_runs(&output.bytes, len)
            }
            4 => {
                self.deep(&mut bits, &mut output);
                fill_runs(&output.bytes, len)
            }
            _ => {
                self.heavy(&mut bits, &mut output, flags & NEW_TREES != 0, mode == 6)?;
                if flags & RUNS != 0 {
                    fill_runs(&output.bytes, len)
                } else {
                    Some(output.bytes)
                }
            }
        };
        if flags & KEEP_TEXT == 0 {
            *self = Unpacker::new();
        }
        track
    }

    fn quick(&mut self, bits: &mut Bits, output: &mut Output) {
        const MASK: usize = 0xff;
        while !output.full() {
            if bits.bit() == 1 {
                let byte = bits.get(8) as u8;
                self.text.put(&mut self.quick_at, MASK, byte, output);
            } else {
                let len = bits.get(2) + 2;
                let back = bits.get(8);
                self.text.copy(&mut self.quick_at, MASK, back, len, output);
            }
        }
        self.quick_at = (self.quick_at + 5) & MASK;
    }

    fn medium(&mut self, bits: &mut Bits, output: &mut Output) {
        const MASK: usize = 0x3fff;
        while !output.full() {
            if bits.bit() == 1 {
                let byte = bits.get(8) as u8;
                self.text.put(&mut self.medium_at, MASK, byte, output);
            } else {
                let start = bits.get(8);
                let (high, len) = prefix(start);
                let next = (start << len | bits.get(len)) & 0xff;
                let back = distance(next, bits);
                self.text.copy(&mut self.medium_at, MASK, back, high + 3, output);
            }
        }
        self.medium_at = (self.medium_at + 66) & MASK;
    }

    fn deep(&mut self, bits: &mut Bits, output: &mut Output) {
        const MASK: usize = 0x3fff;
        while !output.full() {
            let symbol = self.deep.decode(bits);
            if symbol < 256 {
                self.text.put(&mut self.deep_at, MASK, symbol as u8, output);
            } else {
                let start = bits.get(8);
                let back = distance(start, bits);
                self.text.copy(&mut self.deep_at, MASK, back, symbol - 256 + 3, output);
            }
        }
        self.deep_at = (self.deep_at + 60) & MASK;
    }

    fn heavy(&mut self, bits: &mut Bits, output: &mut Output, new_trees: bool, large: bool) -> Option<()> {
        // The last distance code stands for the distance of the copy before.
        let (mask, same) = if large { (0x1fff, 14) } else { (0xfff, 13) };
        if new_trees {
            self.heavy_codes = Codes::read(bits, 9, 5)?;
            self.heavy_distances = Codes::read(bits, 5, 4)?;
        }
        while !output.full() {
            let symbol = self.heavy_codes.decode(bits)?;
            if symbol < 256 {
                self.text.put(&mut self.heavy_at, mask, symbol as u8, output);
                continue;
            }
            match self.heavy_distances.decode(bits)? {
                0 => self.heavy_back = 0,
                code if code < same => self.heavy_back = 1 << (code - 1) | bits.get(code - 1),
                code if code == same => {}
                _ => return None,
            }
            self.text
                .copy(&mut self.heavy_at, mask, self.heavy_back, symbol - 256 + 3, output);
        }
        Some(())
    }
}

/// $90 starts a run: a count and the byte, with count 0 for $90 itself and 255
/// for a longer count in two bytes after the byte.
fn fill_runs(data: &[u8], len: usize) -> Option<Vec<u8>> {
    let mut output = Vec::with_capacity(len);
    let mut data = data.iter().copied();
    while output.len() < len {
        let byte = data.next()?;
        if byte != 0x90 {
            output.push(byte);
            continue;
        }
        let mut count = usize::from(data.next()?);
        if count == 0 {
            output.push(0x90);
            continue;
        }
        let byte = data.next()?;
        if count == 255 {
            count = usize::from(data.next()?) << 8 | usize::from(data.next()?);
        }
        output.resize(output.len() + count, byte);
    }
    Some(output)
}

/// The value of the code that `byte` starts with, and the length of the code.
/// There are 64 values, and small ones have short codes.
fn prefix(byte: usize) -> (usize, usize) {
    match byte {
        0..=31 => (0, 3),
        32..=79 => (1 + (byte - 32) / 16, 4),
        80..=143 => (4 + (byte - 80) / 8, 5),
        144..=191 => (12 + (byte - 144) / 4, 6),
        192..=239 => (24 + (byte - 192) / 2, 7),
        _ => (48 + (byte - 240), 8),
    }
}

/// A code for the upper 6 bits of a distance, then the lower 8 bits. The first 8
/// bits of both have been read.
fn distance(start: usize, bits: &mut Bits) -> usize {
    let (high, len) = prefix(start);
    high << 8 | (start << len | bits.get(len)) & 0xff
}

/// The most that 5 bits can tell.
const LONGEST: usize = 31;

/// Huffman codes given by their lengths: shorter codes come first, and codes of
/// the same length are in the order of their symbols.
enum Codes {
    Single(usize),
    Table { counts: Vec<usize>, symbols: Vec<usize> },
}

impl Codes {
    fn read(bits: &mut Bits, count_bits: usize, len_bits: usize) -> Option<Codes> {
        let count = bits.get(count_bits);
        if count == 0 {
            return Some(Codes::Single(bits.get(count_bits)));
        }
        let lens: Vec<usize> = (0..count).map(|_| bits.get(len_bits)).collect();
        let mut counts = vec![0; LONGEST + 1];
        let mut symbols = Vec::new();
        for (len, same) in counts.iter_mut().enumerate().skip(1) {
            let start = symbols.len();
            symbols.extend((0..count).filter(|&symbol| lens[symbol] == len));
            *same = symbols.len() - start;
        }
        Some(Codes::Table { counts, symbols })
    }

    fn decode(&self, bits: &mut Bits) -> Option<usize> {
        let (counts, symbols) = match self {
            Codes::Single(symbol) => return Some(*symbol),
            Codes::Table { counts, symbols } => (counts, symbols),
        };
        // The code, and the first code of its length, whose symbol is at `start`.
        let (mut code, mut first, mut start) = (0, 0, 0);
        for count in &counts[1..] {
            code = code << 1 | bits.bit();
            first <<= 1;
            if code < first {
                return None;
            }
            if code - first < *count {
                return Some(symbols[start + code - first]);
            }
            first += count;
            start += count;
        }
        None
    }
}

/// 256 bytes, and copies of 3 to 60 bytes.
const SYMBOLS: usize = 256 + 58;
const NODES: usize = 2 * SYMBOLS - 1;
const ROOT: usize = NODES - 1;
const MOST_USES: u32 = 0x8000;

/// The Huffman tree of LZHUF, which changes with every symbol. Nodes are ordered
/// by how often they are used, and the two children of a node are neighbours.
struct AdaptiveTree {
    uses: [u32; NODES],
    parent: [usize; NODES],
    child: [Child; NODES],
    leaf: [usize; SYMBOLS],
}

#[derive(Clone, Copy)]
enum Child {
    Symbol(usize),
    /// The first of two nodes.
    Nodes(usize),
}

impl AdaptiveTree {
    fn new() -> AdaptiveTree {
        let mut tree = AdaptiveTree {
            uses: [1; NODES],
            parent: [ROOT; NODES],
            child: [Child::Symbol(0); NODES],
            leaf: [0; SYMBOLS],
        };
        for (symbol, child) in tree.child[..SYMBOLS].iter_mut().enumerate() {
            *child = Child::Symbol(symbol);
        }
        for node in SYMBOLS..NODES {
            let first = 2 * (node - SYMBOLS);
            tree.child[node] = Child::Nodes(first);
            tree.uses[node] = tree.uses[first] + tree.uses[first + 1];
        }
        tree.link();
        tree
    }

    /// Makes the way up fit the way down.
    fn link(&mut self) {
        for node in 0..NODES {
            self.adopt(node);
        }
    }

    fn adopt(&mut self, node: usize) {
        match self.child[node] {
            Child::Symbol(symbol) => self.leaf[symbol] = node,
            Child::Nodes(first) => self.parent[first..first + 2].fill(node),
        }
    }

    fn decode(&mut self, bits: &mut Bits) -> usize {
        let mut node = ROOT;
        loop {
            match self.child[node] {
                Child::Nodes(first) => node = first + bits.bit(),
                Child::Symbol(symbol) => {
                    self.count(symbol);
                    return symbol;
                }
            }
        }
    }

    fn count(&mut self, symbol: usize) {
        if self.uses[ROOT] == MOST_USES {
            self.rebuild();
        }
        let mut node = self.leaf[symbol];
        loop {
            self.uses[node] += 1;
            if node == ROOT {
                return;
            }
            // Change places with the last node that is now used less.
            let uses = self.uses[node];
            let less = self.uses[node + 1..].iter().take_while(|&&other| other < uses).count();
            if less > 0 {
                let other = node + less;
                self.uses.swap(node, other);
                self.child.swap(node, other);
                self.adopt(node);
                self.adopt(other);
                node = other;
            }
            node = self.parent[node];
        }
    }

    /// Halves all counts and makes a new tree from them.
    fn rebuild(&mut self) {
        let mut nodes: Vec<(u32, Child)> = (0..NODES)
            .filter(|&node| matches!(self.child[node], Child::Symbol(_)))
            .map(|node| (self.uses[node].div_ceil(2), self.child[node]))
            .collect();
        for first in (0..NODES - 1).step_by(2) {
            let uses = nodes[first].0 + nodes[first + 1].0;
            // After all that are used as much.
            let after = nodes.iter().rposition(|&(other, _)| other <= uses);
            nodes.insert(after.map_or(0, |last| last + 1), (uses, Child::Nodes(first)));
        }
        for (node, (uses, child)) in nodes.into_iter().enumerate() {
            self.uses[node] = uses;
            self.child[node] = child;
        }
        self.link();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Default)]
    struct Writer {
        bytes: Vec<u8>,
        len: usize,
    }

    impl Writer {
        fn put(&mut self, value: usize, count: usize) {
            for bit in (0..count).rev() {
                if self.len % 8 == 0 {
                    self.bytes.push(0);
                }
                *self.bytes.last_mut().unwrap() |= ((value >> bit & 1) as u8) << (7 - self.len % 8);
                self.len += 1;
            }
        }
    }

    /// One track: `mode`, `flags`, the length before runs are filled in, the data.
    fn track(number: u16, mode: u8, flags: u8, packed_len: usize, data: &[u8], plain: &[u8]) -> Vec<u8> {
        let mut track = TRACK_MAGIC.to_vec();
        for value in [number, 0, data.len() as u16, packed_len as u16, plain.len() as u16] {
            track.extend(value.to_be_bytes());
        }
        track.extend([flags, mode]);
        track.extend(sum(plain).to_be_bytes());
        track.extend(crc(data).to_be_bytes());
        track.extend(crc(&track).to_be_bytes());
        track.extend(data);
        track
    }

    fn file(flags: u16, len: usize, tracks: &[Vec<u8>]) -> Vec<u8> {
        let mut file = vec![0; HEADER];
        file[..4].copy_from_slice(MAGIC);
        file[10..12].copy_from_slice(&flags.to_be_bytes());
        file[24..28].copy_from_slice(&(len as u32).to_be_bytes());
        let check = crc(&file[4..54]);
        file[54..].copy_from_slice(&check.to_be_bytes());
        file.extend(tracks.concat());
        file
    }

    /// `ab`, then copies of what was two bytes before.
    fn alternating() -> Vec<u8> {
        b"ab".repeat(TRACK / 2)
    }

    fn unpacks(mode: u8, flags: u8, data: &[u8], plain: &[u8]) {
        let adf = unpack(&file(0, TRACK, &[track(0, mode, flags, plain.len(), data, plain)])).unwrap();
        assert!(adf[..TRACK] == *plain && adf[TRACK..].iter().all(|&byte| byte == 0));
    }

    #[test]
    fn crc_is_the_usual_one() {
        assert_eq!(crc(b"123456789"), 0xbb3d);
    }

    #[test]
    fn stored_and_runs() {
        let plain = alternating();
        unpacks(0, 0, &plain, &plain);
        let mut plain = vec![7; TRACK];
        plain[..5].copy_from_slice(&[0x90, 3, 5, 5, 5]);
        let rest = ((TRACK - 5) as u16).to_be_bytes();
        unpacks(1, 0, &[0x90, 0, 3, 0x90, 3, 5, 0x90, 255, 7, rest[0], rest[1]], &plain);
    }

    #[test]
    fn quick_and_medium() {
        let plain = alternating();
        let (mut quick, mut medium) = (Writer::default(), Writer::default());
        for writer in [&mut quick, &mut medium] {
            writer.put(1 << 8 | usize::from(b'a'), 9);
            writer.put(1 << 8 | usize::from(b'b'), 9);
        }
        for _ in 0..TRACK / 5 + 1 {
            // Five bytes from 1 + 1 back.
            quick.put(3 << 8 | 1, 11);
            // Three bytes: value 0 in 3 bits, then 6 + 2 upper and lower bits.
            medium.put(1, 1 + 3 + 3 + 8);
            medium.put(1, 1 + 3 + 3 + 8);
        }
        unpacks(2, 0, &quick.bytes, &plain);
        unpacks(3, 0, &medium.bytes, &plain);
    }

    /// Long enough for the tree to be made anew.
    #[test]
    fn deep() {
        let mut tree = AdaptiveTree::new();
        let mut unpacker = Unpacker::new();
        for round in 0..5 {
            let mut writer = Writer::default();
            let plain: Vec<u8> = (0..TRACK).map(|at| (at * at / 7 + round) as u8 & 0x7f).collect();
            for &byte in &plain {
                let mut node = tree.leaf[usize::from(byte)];
                let mut path = Vec::new();
                while node != ROOT {
                    let parent = tree.parent[node];
                    let Child::Nodes(first) = tree.child[parent] else {
                        panic!()
                    };
                    path.push(node - first);
                    node = parent;
                }
                path.iter().rev().for_each(|&bit| writer.put(bit, 1));
                tree.count(byte.into());
            }
            assert!(tree.uses.windows(2).all(|two| two[0] <= two[1]));
            assert!(unpacker.track(&writer.bytes, 4, KEEP_TEXT, TRACK, TRACK) == Some(plain));
        }
    }

    #[test]
    fn heavy() {
        for (mode, same) in [(5, 13), (6, 14)] {
            let mut writer = Writer::default();
            // Symbols up to 256: `a` has code 0, `b` 10 and copies of 3 bytes 11.
            writer.put(257, 9);
            for symbol in 0..257 {
                let len = match symbol {
                    97 => 1,
                    98 | 256 => 2,
                    _ => 0,
                };
                writer.put(len, 5);
            }
            // Distance 1 has code 0, and the same as before code 1.
            writer.put(same + 1, 5);
            for code in 0..=same {
                writer.put(usize::from(code == 1 || code == same), 4);
            }
            writer.put(0b010, 3);
            writer.put(0b110, 3);
            for _ in 0..TRACK / 3 {
                writer.put(0b111, 3);
            }
            unpacks(mode, NEW_TREES, &writer.bytes, &alternating());
        }
    }

    /// Real files have codes of up to 17 bits.
    #[test]
    fn long_codes() {
        let mut writer = Writer::default();
        writer.put(18, 9);
        (1..=17).chain([17]).for_each(|len| writer.put(len, 5));
        for symbol in 0..17 {
            writer.put((1 << (symbol + 1)) - 2, symbol + 1);
        }
        writer.put((1 << 17) - 1, 17);
        let mut bits = Bits {
            data: &writer.bytes,
            at: 0,
        };
        let codes = Codes::read(&mut bits, 9, 5).unwrap();
        for symbol in 0..18 {
            assert_eq!(codes.decode(&mut bits), Some(symbol));
        }
    }

    #[test]
    fn notes_are_not_on_the_disk() {
        let plain = alternating();
        let real = track(0, 0, 0, TRACK, &plain, &plain);
        let note = |number| track(number, 0, 0, 5, b"hello", b"hello");
        let adf = unpack(&file(0, TRACK, &[note(0xffff), note(0), real, note(80)])).unwrap();
        assert!(adf[..TRACK] == plain);
    }

    #[test]
    fn faults_are_found() {
        let plain = alternating();
        let real = track(0, 0, 0, TRACK, &plain, &plain);
        let good = file(0, TRACK, std::slice::from_ref(&real));
        for len in [4, HEADER, HEADER + 10, good.len() - 1] {
            assert_eq!(unpack(&good[..len]), Err(DiskError::TooShort));
        }
        assert_eq!(
            unpack(&file(0, 2 * TRACK, std::slice::from_ref(&real))),
            Err(DiskError::TooShort)
        );
        assert_eq!(unpack(&file(ENCRYPTED, TRACK, &[real])), Err(DiskError::Encrypted));
        for (at, fault) in [(20, None), (HEADER + 3, Some(1)), (HEADER + 100, Some(0))] {
            let mut bad = good.clone();
            bad[at] ^= 1;
            assert_eq!(unpack(&bad), Err(DiskError::Damaged(fault)));
        }
    }

    /// Data that makes no sense gives an error, not a crash or an endless loop.
    #[test]
    fn nonsense_does_no_harm() {
        let mut seed = 1u32;
        for round in 0..300 {
            let data: Vec<u8> = (0..500)
                .map(|_| {
                    seed = seed.wrapping_mul(1_103_515_245).wrapping_add(12345);
                    (seed >> 16) as u8
                })
                .collect();
            for mode in 0..=6 {
                Unpacker::new().track(&data, mode, round as u8 & 7, 0xffff, TRACK);
            }
        }
    }
}
