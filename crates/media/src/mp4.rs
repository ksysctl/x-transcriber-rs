//! Start delays from MP4/MOV edit lists, which symphonia 0.6.1 ignores.

use std::{
    fs::File,
    io::{self, Read, Seek, SeekFrom},
    ops::Range,
};

struct Atom {
    kind: [u8; 4],
    body: Range<u64>,
}

/// The atoms directly inside `range`. Stops at the first malformed one.
fn atoms(file: &mut File, range: Range<u64>) -> io::Result<Vec<Atom>> {
    let mut found = Vec::new();
    let mut at = range.start;
    while range.end.saturating_sub(at) >= 8 {
        let head: [u8; 8] = read(file, at)?;
        let (mut size, mut header) = (u64::from(be32(&head)), 8);
        if size == 1 {
            size = u64::from_be_bytes(read(file, at + 8)?);
            header = 16;
        } else if size == 0 {
            size = range.end - at; // the last atom may run to the end
        }
        if size < header || size > range.end - at {
            break;
        }
        found.push(Atom {
            kind: [head[4], head[5], head[6], head[7]],
            body: at + header..at + size,
        });
        at += size;
    }
    Ok(found)
}

fn read<const N: usize>(file: &mut File, at: u64) -> io::Result<[u8; N]> {
    let mut bytes = [0; N];
    file.seek(SeekFrom::Start(at))?;
    file.read_exact(&mut bytes)?;
    Ok(bytes)
}

fn be32(bytes: &[u8]) -> u32 {
    bytes[..4]
        .iter()
        .fold(0, |n, byte| n << 8 | u32::from(*byte))
}

fn child(file: &mut File, parent: &Range<u64>, kind: &[u8; 4]) -> io::Result<Option<Range<u64>>> {
    let children = atoms(file, parent.clone())?;
    Ok(children
        .into_iter()
        .find(|a| a.kind == *kind)
        .map(|a| a.body))
}

/// Length of the empty edits at the start of a track, in movie time units.
fn empty_edits(file: &mut File, track: &Range<u64>) -> io::Result<u64> {
    let Some(edits) = child(file, track, b"edts")? else {
        return Ok(0);
    };
    let Some(list) = child(file, &edits, b"elst")? else {
        return Ok(0);
    };
    let head: [u8; 8] = read(file, list.start)?;
    let mut delay = 0u64;
    for i in 0..u64::from(be32(&head[4..])) {
        // An empty edit has a media time of -1.
        let (duration, empty) = if head[0] == 1 {
            let entry: [u8; 16] = read(file, list.start + 8 + i * 20)?;
            let duration = u64::from(be32(&entry)) << 32 | u64::from(be32(&entry[4..]));
            (duration, entry[8..] == [0xff; 8])
        } else {
            let entry: [u8; 8] = read(file, list.start + 8 + i * 12)?;
            (u64::from(be32(&entry)), entry[4..] == [0xff; 4])
        };
        if !empty {
            break;
        }
        delay = delay.saturating_add(duration);
    }
    Ok(delay)
}

/// Seconds between the start of the movie and the start of the track `track_id`.
pub(crate) fn start_delay(file: &mut File, track_id: u32) -> io::Result<f64> {
    let end = file.metadata()?.len();
    let Some(movie) = child(file, &(0..end), b"moov")? else {
        return Ok(0.0);
    };
    let Some(header) = child(file, &movie, b"mvhd")? else {
        return Ok(0.0);
    };
    let version = read::<1>(file, header.start)?[0];
    let timescale_at = if version == 1 { 20 } else { 12 };
    let timescale = be32(&read::<4>(file, header.start + timescale_at)?);

    let (mut own, mut earliest) = (0, u64::MAX);
    for track in atoms(file, movie)?.iter().filter(|a| a.kind == *b"trak") {
        let delay = empty_edits(file, &track.body)?;
        earliest = earliest.min(delay);
        if let Some(header) = child(file, &track.body, b"tkhd")? {
            let version = read::<1>(file, header.start)?[0];
            let id_at = if version == 1 { 20 } else { 12 };
            if be32(&read::<4>(file, header.start + id_at)?) == track_id {
                own = delay;
            }
        }
    }
    // Players start at the earliest track.
    Ok(own.saturating_sub(earliest) as f64 / f64::from(timescale.max(1)))
}
