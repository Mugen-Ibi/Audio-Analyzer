//! Symphonia 0.6 does not apply MP4 edit lists. A common audio-only file
//! has one rate-1 edit skipping AAC encoder priming and ending before padding.
//! Apply that case only. No recursion, no variable-size payload allocations,
//! and all seeks are bounded by both the parent atom and the physical file.

use std::{
    fs::File,
    io::{Read, Seek, SeekFrom},
    ops::Range,
};

#[derive(Clone, Copy)]
struct Atom {
    body: u64,
    end: u64,
}

impl Atom {
    fn find(mut self, file: &mut File, name: &[u8; 4]) -> Option<Self> {
        for _ in 0..1024 {
            let header = self.read::<8>(file, 0)?;
            let size = u32::from_be_bytes(header[..4].try_into().ok()?);
            let (bytes, prefix) = match size {
                0 => (self.end - self.body, 8),
                1 => (u64::from_be_bytes(self.read(file, 8)?), 16),
                n => (u64::from(n), 8),
            };
            let end = self.body.checked_add(bytes)?;
            if bytes < prefix || end > self.end {
                return None;
            }
            if &header[4..] == name {
                return Some(Self {
                    body: self.body + prefix,
                    end,
                });
            }
            self.body = end;
        }
        None
    }

    fn read<const N: usize>(self, file: &mut File, offset: u64) -> Option<[u8; N]> {
        let pos = self.body.checked_add(offset)?;
        if pos.checked_add(N as u64)? > self.end {
            return None;
        }
        file.seek(SeekFrom::Start(pos)).ok()?;
        let mut buf = [0; N];
        file.read_exact(&mut buf).ok()?;
        Some(buf)
    }

    // mvhd and mdhd timescale, or tkhd track ID, following the two dates.
    fn after_dates(self, file: &mut File) -> Option<u32> {
        let offset = match self.read::<1>(file, 0)?[0] {
            0 => 12,
            1 => 20,
            _ => return None,
        };
        Some(u32::from_be_bytes(self.read(file, offset)?))
    }
}

pub(super) fn presentation(
    file: &mut File,
    id: u32,
    rate: u32,
    frames: usize,
) -> Option<Range<usize>> {
    let root = Atom {
        body: 0,
        end: file.metadata().ok()?.len(),
    };
    if &root.read::<4>(file, 4)? != b"ftyp" {
        return None;
    }
    let mut movie = root.find(file, b"moov")?;
    let clock = u64::from(movie.find(file, b"mvhd")?.after_dates(file)?);
    if clock == 0 {
        return None;
    }
    for _ in 0..64 {
        let track = movie.find(file, b"trak")?;
        movie.body = track.end;
        if track.find(file, b"tkhd")?.after_dates(file)? != id {
            continue;
        }
        let media = track.find(file, b"mdia")?.find(file, b"mdhd")?;
        if media.after_dates(file)? != rate {
            return None;
        }
        let edit = track.find(file, b"edts")?.find(file, b"elst")?;
        if u32::from_be_bytes(edit.read(file, 4)?) != 1 {
            return None;
        }
        let (duration, start, speed) = match edit.read::<1>(file, 0)?[0] {
            0 => (
                u64::from(u32::from_be_bytes(edit.read(file, 8)?)),
                i64::from(i32::from_be_bytes(edit.read(file, 12)?)),
                16,
            ),
            1 => (
                u64::from_be_bytes(edit.read(file, 8)?),
                i64::from_be_bytes(edit.read(file, 16)?),
                24,
            ),
            _ => return None,
        };
        if u32::from_be_bytes(edit.read(file, speed)?) != 0x0001_0000 {
            return None;
        }
        let start = usize::try_from(start).ok()?;
        let count = duration.checked_mul(rate.into())?.checked_add(clock / 2)? / clock;
        let end = start.checked_add(usize::try_from(count).ok()?)?;
        return (start < end && end <= frames).then_some(start..end);
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    fn atom(name: &[u8; 4], children: Vec<u8>) -> Vec<u8> {
        let mut out = ((children.len() + 8) as u32).to_be_bytes().to_vec();
        out.extend(name);
        out.extend(children);
        out
    }
    fn header(name: &[u8; 4], value: u32, long: bool) -> Vec<u8> {
        let mut data = vec![0; if long { 20 } else { 12 }];
        data[0] = u8::from(long);
        data.extend(value.to_be_bytes());
        atom(name, data)
    }
    fn movie(long: bool, start: i64, len: u64, rate: u32, speed: u32) -> Vec<u8> {
        let mut edit = vec![u8::from(long), 0, 0, 0, 0, 0, 0, 1];
        if long {
            edit.extend(len.to_be_bytes());
            edit.extend(start.to_be_bytes());
        } else {
            edit.extend((len as u32).to_be_bytes());
            edit.extend((start as i32).to_be_bytes());
        }
        edit.extend(speed.to_be_bytes());
        let first = atom(b"trak", header(b"tkhd", 1, long));
        let second = atom(
            b"trak",
            [
                header(b"tkhd", 2, long),
                atom(b"mdia", header(b"mdhd", rate, long)),
                atom(b"edts", atom(b"elst", edit)),
            ]
            .concat(),
        );
        [
            atom(b"ftyp", vec![0; 4]),
            atom(
                b"moov",
                [header(b"mvhd", 1000, long), first, second].concat(),
            ),
        ]
        .concat()
    }
    fn parse(bytes: &[u8], frames: usize) -> Option<Range<usize>> {
        let mut file = tempfile::tempfile().unwrap();
        file.write_all(bytes).unwrap();
        presentation(&mut file, 2, 48000, frames)
    }
    #[test]
    fn edit_selects_the_matched_track_in_both_versions() {
        for long in [true, false] {
            let data = movie(long, 1024, 4000, 48000, 65536);
            assert_eq!(parse(&data, 193536), Some(1024..193024));
            assert_eq!(parse(&data, 193023), None);
            for length in [0, 1, 7, 8, 14, 22, data.len() - 1] {
                assert_eq!(parse(&data[..length], 193536), None);
            }
            let mut wide = data.clone();
            wide.splice(0..4, 1u32.to_be_bytes());
            wide.splice(8..8, 20u64.to_be_bytes());
            assert_eq!(parse(&wide, 193536), Some(1024..193024));
            wide[8..16].copy_from_slice(&u64::MAX.to_be_bytes());
            assert_eq!(parse(&wide, 193536), None);
        }
    }
    #[test]
    fn unsupported_rates_empty_edits_and_invalid_atom_bounds_are_ignored() {
        for invalid in [
            movie(true, -1, 4000, 48000, 65536),
            movie(true, 0, u64::MAX, 48000, 65536),
            movie(true, 1, 10, 44100, 65536),
            movie(false, 1, 10, 48000, 65535),
            movie(false, 0, 0, 48000, 65536),
        ] {
            assert_eq!(parse(&invalid, 193536), None);
        }
        let mut invalid = movie(false, 0, 100, 48000, 65536);
        invalid[..4].copy_from_slice(&7u32.to_be_bytes());
        assert_eq!(parse(&invalid, 193536), None);
    }
}
