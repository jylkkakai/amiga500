//! Floppy disks: ADF images and the MFM code that is on the actual disk.

use std::fmt;

use crate::dms;
use crate::saved::saved;

const SECTOR: usize = 512;
const SECTORS: usize = 11;
const TRACK: usize = SECTOR * SECTORS;
pub(crate) const TRACKS: usize = 160;
pub const ADF_SIZE: usize = TRACK * TRACKS;

/// Bytes on a track: one turn takes 0.2 seconds, at 2 microseconds per bit.
const MFM_TRACK: usize = 12668;
pub(crate) const MFM_BITS: usize = MFM_TRACK * 8;
const SYNC: u16 = 0x4489;
const DATA_BITS: u32 = 0x5555_5555;

/// Extended ADF images start with this, two bytes of zeros and the number of
/// tracks. Then every track has a header: its type in 4 bytes, the bytes it
/// takes in the file in 4, and its length in bits in 4. The tracks follow.
const EXTENDED: &[u8] = b"UAE-1ADF";
const EXTENDED_HEADER: usize = 12;
const TRACK_HEADER: usize = 12;
const NORMAL: u32 = 0;
const RAW: u32 = 1;

#[derive(Debug, PartialEq, Eq)]
pub enum DiskError {
    /// The size in bytes, which is not that of an ADF image.
    Size(usize),
    /// The extended image ends too early.
    TooShort,
    /// The number of a track of a kind or length that is not supported.
    Track(usize),
    /// A check sum in a DMS file is wrong: that of a track, or of the file header.
    Damaged(Option<usize>),
    /// A DMS file that needs a password.
    Encrypted,
}

impl fmt::Display for DiskError {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        match self {
            DiskError::Size(size) => {
                write!(f, "a disk image must have {ADF_SIZE} bytes, but this file has {size}")
            }
            DiskError::TooShort => write!(f, "the disk image is not complete"),
            DiskError::Track(track) => write!(f, "track {track} of the disk image is of a kind that is not supported"),
            DiskError::Damaged(Some(track)) => write!(f, "track {track} of the DMS file is damaged"),
            DiskError::Damaged(None) => write!(f, "the DMS file is damaged"),
            DiskError::Encrypted => write!(f, "DMS files with a password are not supported"),
        }
    }
}

impl std::error::Error for DiskError {}

/// A double density disk.
#[derive(Clone)]
pub struct Disk {
    sectors: Vec<u8>,
    /// MFM code of tracks that have been used since the disk was inserted.
    tracks: Vec<Option<Vec<u8>>>,
    write_protected: bool,
    changed: bool,
}

saved!(struct Disk { sectors, tracks, write_protected, changed });

impl Disk {
    pub fn from_adf(adf: &[u8]) -> Result<Disk, DiskError> {
        if adf.len() != ADF_SIZE {
            return Err(DiskError::Size(adf.len()));
        }
        Ok(Disk {
            sectors: adf.to_vec(),
            tracks: vec![None; TRACKS],
            write_protected: false,
            changed: false,
        })
    }

    /// An empty disk as AmigaDOS formats it.
    pub fn formatted(name: &str) -> Disk {
        Disk::from_adf(&format(name)).expect("the size is right")
    }

    /// Reads a plain or an extended ADF image, or a DMS file.
    pub fn from_image(image: &[u8]) -> Result<Disk, DiskError> {
        if image.starts_with(dms::MAGIC) {
            return Disk::from_adf(&dms::unpack(image)?);
        }
        if !image.starts_with(EXTENDED) {
            return Disk::from_adf(image);
        }
        let part = |start: usize, len: usize| {
            let end = start.checked_add(len).ok_or(DiskError::TooShort)?;
            image.get(start..end).ok_or(DiskError::TooShort)
        };
        // The drive does not reach tracks after the last.
        let count = (long(part(8, 4)?) & 0xffff) as usize;
        if count < TRACKS {
            return Err(DiskError::Track(count));
        }
        let mut disk = Disk::from_adf(&vec![0; ADF_SIZE])?;
        let mut start = EXTENDED_HEADER + count * TRACK_HEADER;
        for track in 0..TRACKS {
            let header = part(EXTENDED_HEADER + track * TRACK_HEADER, TRACK_HEADER)?;
            // The upper half is reserved.
            let kind = long(&header[..4]) & 0xffff;
            let (len, bits) = (long(&header[4..8]) as usize, long(&header[8..]) as usize);
            let data = part(start, len)?;
            start += len;
            match (kind, len, bits) {
                (NORMAL, TRACK, _) => disk.sectors[track * TRACK..][..TRACK].copy_from_slice(data),
                (RAW, MFM_TRACK, MFM_BITS) => {
                    disk.tracks[track] = Some(data.to_vec());
                    disk.finish_write(track);
                }
                (RAW, 0, _) => disk.tracks[track] = Some(vec![0; MFM_TRACK]),
                _ => return Err(DiskError::Track(track)),
            }
        }
        disk.changed = false;
        Ok(disk)
    }

    /// Everything on the disk: an ADF image if that can hold it, or else an
    /// extended one. Some games write tracks in a format of their own.
    pub fn image(&self) -> Vec<u8> {
        let raw: Vec<Option<&Vec<u8>>> = (0..TRACKS).map(|track| self.raw_track(track)).collect();
        if raw.iter().all(Option::is_none) {
            return self.sectors.clone();
        }
        let mut image = EXTENDED.to_vec();
        image.extend((TRACKS as u32).to_be_bytes());
        for mfm in &raw {
            let (kind, len) = mfm.map_or((NORMAL, TRACK), |mfm| (RAW, mfm.len()));
            // Normal tracks have the length of their data here.
            for value in [kind, len as u32, len as u32 * 8] {
                image.extend(value.to_be_bytes());
            }
        }
        for (mfm, sectors) in raw.iter().zip(self.sectors.chunks(TRACK)) {
            image.extend(mfm.map_or(sectors, |mfm| mfm));
        }
        image
    }

    /// The MFM code of a track if its sectors are not all there is to it.
    fn raw_track(&self, track: usize) -> Option<&Vec<u8>> {
        let mfm = self.tracks[track].as_ref()?;
        // Quick for tracks that have only been read.
        let untouched = *mfm == encode_track(track as u8, &self.sectors[track * TRACK..][..TRACK]);
        (!untouched && !is_normal(&decode_track(track as u8, mfm))).then_some(mfm)
    }

    /// The sectors as a plain ADF image, including everything written so far
    /// except tracks in other formats.
    pub fn adf(&self) -> &[u8] {
        &self.sectors
    }

    pub fn set_write_protected(&mut self, write_protected: bool) {
        self.write_protected = write_protected;
    }

    pub fn write_protected(&self) -> bool {
        self.write_protected
    }

    /// Whether sectors have changed since the last call.
    pub fn take_changed(&mut self) -> bool {
        std::mem::take(&mut self.changed)
    }

    fn track(&mut self, track: usize) -> &mut Vec<u8> {
        let sectors = &self.sectors[track * TRACK..][..TRACK];
        self.tracks[track].get_or_insert_with(|| encode_track(track as u8, sectors))
    }

    pub(crate) fn read_bit(&mut self, track: usize, position: usize) -> bool {
        self.track(track)[position / 8] << (position % 8) & 0x80 != 0
    }

    pub(crate) fn write_bit(&mut self, track: usize, position: usize, bit: bool) {
        let byte = &mut self.track(track)[position / 8];
        let mask = 0x80 >> (position % 8);
        *byte = *byte & !mask | if bit { mask } else { 0 };
    }

    /// Takes over the sectors of a track that has been written. Sectors that
    /// cannot be read keep their old contents in the ADF image.
    pub(crate) fn finish_write(&mut self, track: usize) {
        let Some(mfm) = &self.tracks[track] else { return };
        let found = decode_track(track as u8, mfm);
        self.changed |= !is_normal(&found);
        for (sector, data) in found {
            let target = &mut self.sectors[track * TRACK + sector * SECTOR..][..SECTOR];
            if target != data {
                target.copy_from_slice(&data);
                self.changed = true;
            }
        }
    }
}

/// The old file system: a root block in the middle of the disk, and next to it
/// a bitmap of the free blocks.
fn format(name: &str) -> Vec<u8> {
    const ROOT: usize = 880;
    const BITMAP: usize = ROOT + 1;
    let mut adf = vec![0; ADF_SIZE];
    let mut put = |block: usize, offset: usize, value: u32| {
        adf[block * SECTOR + offset..][..4].copy_from_slice(&value.to_be_bytes());
    };
    put(0, 0, u32::from_be_bytes(*b"DOS\0"));
    put(ROOT, 0, 2);
    // The size of the hash table, which is still empty.
    put(ROOT, 12, 72);
    // The bitmap is valid and is here.
    put(ROOT, 312, u32::MAX);
    put(ROOT, 316, BITMAP as u32);
    put(ROOT, 508, 1);
    // A set bit is a free block. The two boot blocks have no bit.
    let mut free = [0u32; SECTOR / 4];
    for block in (2..ADF_SIZE / SECTOR).filter(|&block| block != ROOT && block != BITMAP) {
        free[1 + (block - 2) / 32] |= 1 << ((block - 2) % 32);
    }
    for (i, bits) in free.into_iter().enumerate() {
        put(BITMAP, i * 4, bits);
    }
    let name = &name.as_bytes()[..name.len().min(30)];
    let place = &mut adf[ROOT * SECTOR + 432..];
    place[0] = name.len() as u8;
    place[1..][..name.len()].copy_from_slice(name);
    // All longs of a block add up to zero.
    for (block, offset) in [(ROOT, 20), (BITMAP, 0)] {
        let block = &mut adf[block * SECTOR..][..SECTOR];
        let sum = block.chunks(4).map(long).fold(0, u32::wrapping_add);
        block[offset..][..4].copy_from_slice(&sum.wrapping_neg().to_be_bytes());
    }
    adf
}

fn long(bytes: &[u8]) -> u32 {
    u32::from_be_bytes(bytes.try_into().unwrap())
}

/// Splits data into its odd and its even bits, odd bits first.
fn split(data: &[u8]) -> Vec<u32> {
    let longs = || data.chunks(4).map(long);
    longs()
        .map(|value| value >> 1 & DATA_BITS)
        .chain(longs().map(|value| value & DATA_BITS))
        .collect()
}

fn checksum(longs: &[u32]) -> u32 {
    longs.iter().fold(0, |sum, value| sum ^ value) & DATA_BITS
}

/// Builds the MFM code of a track in the format of trackdisk.device.
fn encode_track(track: u8, sectors: &[u8]) -> Vec<u8> {
    let mut mfm = Vec::with_capacity(MFM_TRACK);
    // Adds data bits with their clock bits, which are set between two zeros.
    let put = |mfm: &mut Vec<u8>, longs: &[u32]| {
        for &bits in longs {
            let before = mfm.last().map_or(0, |&byte| byte as u32 & 1);
            let clock = !(bits << 1 | bits >> 1 | before << 31) & !DATA_BITS;
            mfm.extend((bits | clock).to_be_bytes());
        }
    };
    for (sector, data) in sectors.chunks(SECTOR).enumerate() {
        put(&mut mfm, &[0]);
        mfm.extend([0x44, 0x89, 0x44, 0x89]);
        let info = [0xff, track, sector as u8, (SECTORS - sector) as u8];
        let mut header = split(&info);
        header.extend([0; 8]);
        let data = split(data);
        put(&mut mfm, &header);
        put(&mut mfm, &split(&checksum(&header).to_be_bytes()));
        put(&mut mfm, &split(&checksum(&data).to_be_bytes()));
        put(&mut mfm, &data);
    }
    while mfm.len() < MFM_TRACK {
        put(&mut mfm, &[0]);
    }
    mfm
}

/// Reads bits from a track, which is a ring.
struct Head<'a> {
    mfm: &'a [u8],
    position: usize,
}

impl Head<'_> {
    fn bits(&mut self, count: usize) -> u32 {
        (0..count).fold(0, |value, _| {
            let position = self.position % MFM_BITS;
            self.position += 1;
            value << 1 | (self.mfm[position / 8] >> (7 - position % 8) & 1) as u32
        })
    }

    fn longs(&mut self, count: usize) -> Vec<u32> {
        (0..count).map(|_| self.bits(32) & DATA_BITS).collect()
    }
}

fn join(longs: &[u32]) -> Vec<u8> {
    let (odd, even) = longs.split_at(longs.len() / 2);
    odd.iter()
        .zip(even)
        .flat_map(|(odd, even)| (odd << 1 | even).to_be_bytes())
        .collect()
}

/// Whether all sectors of a track have been found.
fn is_normal(found: &[(usize, Vec<u8>)]) -> bool {
    (0..SECTORS).all(|sector| found.iter().any(|&(number, _)| number == sector))
}

/// Finds all intact sectors of a track, at any bit position.
fn decode_track(track: u8, mfm: &[u8]) -> Vec<(usize, Vec<u8>)> {
    let mut sectors = Vec::new();
    let mut window = 0u32;
    for start in 0..MFM_BITS + 32 {
        window = window << 1 | Head { mfm, position: start }.bits(1);
        if window != (SYNC as u32) << 16 | SYNC as u32 {
            continue;
        }
        let mut head = Head {
            mfm,
            position: start + 1,
        };
        let header = head.longs(10);
        let header_sum = long(&join(&head.longs(2)));
        let data_sum = long(&join(&head.longs(2)));
        let info = join(&header[..2]);
        let intact = checksum(&header) == header_sum && info[0] == 0xff && info[1] == track;
        if !intact || info[2] as usize >= SECTORS {
            continue;
        }
        let data = head.longs(SECTOR / 2);
        if checksum(&data) == data_sum {
            sectors.push((info[2] as usize, join(&data)));
        }
    }
    sectors
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pattern() -> Vec<u8> {
        (0..ADF_SIZE)
            .map(|i| (i * 7 + i / 512 * 13 + i / 65536) as u8)
            .collect()
    }

    #[test]
    fn every_track_survives_encoding() {
        let adf = pattern();
        for track in 0..TRACKS {
            let sectors = &adf[track * TRACK..][..TRACK];
            let mfm = encode_track(track as u8, sectors);
            assert_eq!(mfm.len(), MFM_TRACK);
            let decoded = decode_track(track as u8, &mfm);
            assert!(decoded.len() >= SECTORS);
            for (sector, data) in decoded {
                assert_eq!(data, &sectors[sector * SECTOR..][..SECTOR]);
            }
        }
    }

    #[test]
    fn mfm_never_has_two_ones_or_four_zeros_in_a_row() {
        let mfm = encode_track(5, &pattern()[..TRACK]);
        let mut head = Head { mfm: &mfm, position: 0 };
        let bits: Vec<u32> = (0..MFM_BITS).map(|_| head.bits(1)).collect();
        assert!(!bits.windows(2).any(|w| w == [1, 1]));
        assert!(!bits.windows(4).any(|w| w == [0; 4]));
    }

    #[test]
    fn written_tracks_reach_the_image_at_any_position() {
        let mut disk = Disk::from_adf(&vec![0; ADF_SIZE]).unwrap();
        let adf = pattern();
        let mfm = encode_track(7, &adf[7 * TRACK..][..TRACK]);
        let mut source = Head { mfm: &mfm, position: 0 };
        for i in 0..MFM_BITS {
            disk.write_bit(7, (i + 12345) % MFM_BITS, source.bits(1) == 1);
        }
        disk.finish_write(7);
        assert_eq!(disk.adf()[7 * TRACK..][..TRACK], adf[7 * TRACK..][..TRACK]);
        assert!(disk.take_changed());
        assert!(!disk.take_changed());
    }

    #[test]
    fn a_damaged_sector_keeps_its_old_contents() {
        let mut disk = Disk::from_adf(&pattern()).unwrap();
        let before = disk.adf().to_vec();
        for position in 1000..1100 {
            disk.write_bit(0, position, false);
        }
        disk.finish_write(0);
        assert!(disk.adf() == before);
    }

    #[test]
    fn rejects_other_sizes() {
        assert_eq!(Disk::from_adf(&[0; 100]).err(), Some(DiskError::Size(100)));
    }

    #[test]
    fn tracks_in_other_formats_survive() {
        let mut disk = Disk::from_adf(&pattern()).unwrap();
        assert!(disk.image() == pattern(), "a plain image is enough");
        // Track 3 gets one long block without the usual sectors.
        for position in 0..MFM_BITS {
            disk.write_bit(3, position, position % 5 == 0);
        }
        disk.finish_write(3);
        assert!(disk.take_changed());
        let image = disk.image();
        assert!(image.starts_with(EXTENDED));
        let mut copy = Disk::from_image(&image).unwrap();
        assert!(!copy.take_changed());
        assert!((0..MFM_BITS).all(|position| copy.read_bit(3, position) == (position % 5 == 0)));
        for track in [0, 2, 4, 159] {
            assert_eq!(
                copy.adf()[track * TRACK..][..TRACK],
                pattern()[track * TRACK..][..TRACK]
            );
        }
        assert!(copy.image() == image);

        // With normal sectors again, the plain image is back.
        let mfm = encode_track(3, &pattern()[3 * TRACK..][..TRACK]);
        let mut source = Head { mfm: &mfm, position: 0 };
        for position in 0..MFM_BITS {
            copy.write_bit(3, position, source.bits(1) == 1);
        }
        copy.finish_write(3);
        assert!(copy.image() == pattern());
    }

    #[test]
    fn rejects_broken_extended_images() {
        let mut disk = Disk::from_adf(&pattern()).unwrap();

        disk.tracks[3] = Some(vec![0; MFM_TRACK]);
        let image = disk.image();
        for len in [8, 11, 12, 100, image.len() - 1] {
            assert_eq!(Disk::from_image(&image[..len]).err(), Some(DiskError::TooShort));
        }
        let mut other = image.clone();
        // The length in bits of track 3.
        other[EXTENDED_HEADER + 3 * TRACK_HEADER + 11] ^= 8;
        assert_eq!(Disk::from_image(&other).err(), Some(DiskError::Track(3)));
    }
}
