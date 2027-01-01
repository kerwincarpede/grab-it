use std::{
    fs::{File, OpenOptions},
    io::{self, Read, Seek, SeekFrom, Write},
    path::Path,
    time::Duration,
};

const HEADER: u64 = 8;
const LONG_HEADER: u64 = 16;
const SAMPLE_COUNT_AT: u64 = 4;
const LONGEST_MOVIE_HEADER: u64 = 112;

struct Part {
    kind: [u8; 4],
    body: u64,
    end: u64,
}

fn part_at(file: &mut File, at: u64, limit: u64) -> io::Result<Option<Part>> {
    if at + HEADER > limit {
        return Ok(None);
    }
    file.seek(SeekFrom::Start(at))?;
    let mut size = [0; 4];
    let mut kind = [0; 4];
    file.read_exact(&mut size)?;
    file.read_exact(&mut kind)?;
    let (header, length) = match u32::from_be_bytes(size) {
        1 if at + LONG_HEADER <= limit => {
            let mut long = [0; 8];
            file.read_exact(&mut long)?;
            (LONG_HEADER, u64::from_be_bytes(long))
        }
        length => (HEADER, u64::from(length)),
    };
    Ok(at
        .checked_add(length)
        .filter(|end| length >= header && *end <= limit)
        .map(|end| Part {
            kind,
            body: at + header,
            end,
        }))
}

pub fn is_cut_short(video: &Path) -> bool {
    let found = || -> io::Result<bool> {
        let mut file = File::open(video)?;
        let length = file.metadata()?.len();
        let mut at = 0;
        while let Some(part) = part_at(&mut file, at, u64::MAX)? {
            if part.end > length {
                return Ok(matches!(&part.kind, b"mdat" | b"moof"));
            }
            at = part.end;
        }
        Ok(false)
    };
    found().unwrap_or(false)
}

fn frames_in(file: &mut File, from: u64, to: u64) -> io::Result<u64> {
    let mut frames = 0;
    let mut at = from;
    while let Some(part) = part_at(file, at, to)? {
        frames += match &part.kind {
            b"traf" => frames_in(file, part.body, part.end)?,
            b"trun" if part.body + SAMPLE_COUNT_AT + 4 <= part.end => {
                file.seek(SeekFrom::Start(part.body + SAMPLE_COUNT_AT))?;
                let mut count = [0; 4];
                file.read_exact(&mut count)?;
                u64::from(u32::from_be_bytes(count))
            }
            _ => 0,
        };
        at = part.end;
    }
    Ok(frames)
}

pub fn keep_whole(video: &Path) -> io::Result<u64> {
    let mut file = OpenOptions::new().read(true).write(true).open(video)?;
    let length = file.metadata()?.len();
    let (mut at, mut whole) = (0, 0);
    let (mut announced, mut frames) = (0, 0);
    while let Some(part) = part_at(&mut file, at, length)? {
        match &part.kind {
            b"moof" => announced = frames_in(&mut file, part.body, part.end)?,
            b"mdat" if announced > 0 => {
                frames += std::mem::take(&mut announced);
                whole = part.end;
            }
            _ => {}
        }
        at = part.end;
    }
    if frames > 0 && whole < length {
        file.set_len(whole)?;
    }
    Ok(frames)
}

fn parts_in(file: &mut File, from: u64, to: u64) -> io::Result<Option<Vec<Part>>> {
    let mut parts = Vec::new();
    let mut at = from;
    while let Some(part) = part_at(file, at, to)? {
        at = part.end;
        parts.push(part);
    }
    Ok((at == to).then_some(parts))
}

fn movie_header(file: &mut File) -> io::Result<Option<Part>> {
    let end = file.metadata()?.len();
    let mut at = 0;
    while let Some(part) = part_at(file, at, end)? {
        match &part.kind {
            b"moof" => return Ok(None),
            b"moov" => {
                let parts = parts_in(file, part.body, part.end)?.unwrap_or_default();
                let fragmented = parts.iter().any(|part| &part.kind == b"mvex");
                let mut headers = parts.into_iter().filter(|part| &part.kind == b"mvhd");
                let header = headers.next().filter(|_| headers.next().is_none());
                return Ok(header.filter(|_| fragmented));
            }
            _ => at = part.end,
        }
    }
    Ok(None)
}

fn length_field(header: &[u8], length: Duration) -> Option<(usize, Vec<u8>)> {
    let (at, size) = match header.first()? {
        0 => (16, 4),
        1 => (24, 8),
        _ => return None,
    };
    let now = header.get(at..at + size)?;
    if now.iter().any(|byte| *byte != 0) && now.iter().any(|byte| *byte != 0xff) {
        return None;
    }
    let timescale = u32::from_be_bytes(header[at - 4..at].try_into().ok()?);
    let ticks = (length.as_secs_f64() * f64::from(timescale)).round() as u64;
    let bytes = if size == 4 {
        u32::try_from(ticks).ok()?.to_be_bytes().to_vec()
    } else {
        ticks.to_be_bytes().to_vec()
    };
    (timescale > 0).then_some((at, bytes))
}

pub fn write_length(video: &Path, length: Duration) -> io::Result<bool> {
    let mut file = OpenOptions::new().read(true).write(true).open(video)?;
    let Some(part) = movie_header(&mut file)? else {
        return Ok(false);
    };
    let mut header = Vec::new();
    file.seek(SeekFrom::Start(part.body))?;
    (&mut file)
        .take((part.end - part.body).min(LONGEST_MOVIE_HEADER))
        .read_to_end(&mut header)?;
    let Some((at, bytes)) = length_field(&header, length) else {
        return Ok(false);
    };
    file.seek(SeekFrom::Start(part.body + at as u64))?;
    file.write_all(&bytes)?;
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    fn part(kind: &[u8; 4], body: &[u8]) -> Vec<u8> {
        let mut bytes = (body.len() as u32 + 8).to_be_bytes().to_vec();
        bytes.extend(kind);
        bytes.extend(body);
        bytes
    }

    fn fragment(frames: u32) -> Vec<u8> {
        let mut run = vec![0; 4];
        run.extend(frames.to_be_bytes());
        run.extend([0; 12]);
        let track = [part(b"tfhd", &[0; 8]), part(b"trun", &run)].concat();
        let index = [part(b"mfhd", &[0; 8]), part(b"traf", &track)].concat();
        [part(b"moof", &index), part(b"mdat", &[7; 100])].concat()
    }

    #[test]
    fn a_cut_file_ends_at_its_last_whole_fragment() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("cut.mp4");
        let start = [part(b"ftyp", b"isom"), part(b"moov", &[0; 40])].concat();
        let two = [start.clone(), fragment(60), fragment(45)].concat();
        let third = fragment(60);
        for cut in [0, 5, 8, 30, third.len() - 101, third.len() - 1] {
            fs::write(&path, [&two, &third[..cut]].concat()).unwrap();
            assert_eq!(keep_whole(&path).unwrap(), 105);
            assert_eq!(fs::read(&path).unwrap(), two);
        }
        fs::write(&path, [&two[..], &third, &part(b"mfra", &[0; 8])].concat()).unwrap();
        assert_eq!(keep_whole(&path).unwrap(), 165);
    }

    #[test]
    fn a_file_without_a_whole_fragment_holds_no_frames() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("none.mp4");
        let start = [part(b"ftyp", b"isom"), part(b"moov", &[0; 40])].concat();
        for bytes in [
            Vec::new(),
            start.clone(),
            [&start[..], &fragment(60)[..90]].concat(),
            [start, part(b"mdat", &[0; 50])].concat(),
            vec![0; 64],
        ] {
            fs::write(&path, &bytes).unwrap();
            assert_eq!(keep_whole(&path).unwrap(), 0);
            assert_eq!(fs::read(&path).unwrap(), bytes);
        }
        assert!(keep_whole(&dir.path().join("missing.mp4")).is_err());
    }

    #[test]
    fn a_file_that_ends_inside_its_media_is_cut_short() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("cut.mp4");
        let start = [part(b"ftyp", b"isom"), part(b"moov", &[0; 40])].concat();
        let whole = [&start[..], &part(b"mdat", &[7; 100])].concat();
        let mut to_the_end = whole.clone();
        to_the_end[start.len()..start.len() + 4].fill(0);
        for (bytes, cut) in [
            (whole.clone(), false),
            (whole[..whole.len() - 1].to_vec(), true),
            (whole[..start.len() + 8].to_vec(), true),
            (to_the_end, false),
            ([&whole[..], b"left over bytes"].concat(), false),
            ([&start[..], &fragment(60)].concat(), false),
            (
                [&start[..], &fragment(60), &fragment(60)[..50]].concat(),
                true,
            ),
            (Vec::new(), false),
        ] {
            fs::write(&path, &bytes).unwrap();
            assert_eq!(is_cut_short(&path), cut, "{bytes:?}");
        }
        assert!(!is_cut_short(&dir.path().join("missing.mp4")));
    }

    fn header(version: u8, timescale: u32, length: &[u8]) -> Vec<u8> {
        let mut body = vec![version, 0, 0, 0];
        body.extend(vec![9; if version == 1 { 16 } else { 8 }]);
        body.extend(timescale.to_be_bytes());
        body.extend(length);
        body.extend([5; 80]);
        part(b"mvhd", &body)
    }

    fn in_fragments(header: &[u8]) -> Vec<u8> {
        let moov = [header, &part(b"trak", &[0; 50]), &part(b"mvex", &[0; 32])].concat();
        [part(b"ftyp", b"isom"), part(b"moov", &moov), fragment(60)].concat()
    }

    #[test]
    fn a_file_in_fragments_is_given_its_length() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("fragments.mp4");
        let length = Duration::from_micros(5_633_333);
        for (version, unknown, known) in [
            (0, vec![0; 4], 3_380_u32.to_be_bytes().to_vec()),
            (0, vec![0xff; 4], 3_380_u32.to_be_bytes().to_vec()),
            (1, vec![0; 8], 3_380_u64.to_be_bytes().to_vec()),
            (1, vec![0xff; 8], 3_380_u64.to_be_bytes().to_vec()),
        ] {
            fs::write(&path, in_fragments(&header(version, 600, &unknown))).unwrap();
            assert!(write_length(&path, length).unwrap());
            let expected = in_fragments(&header(version, 600, &known));
            assert_eq!(fs::read(&path).unwrap(), expected);
        }
    }

    #[test]
    fn a_file_that_is_not_understood_is_left_alone() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("other.mp4");
        let good = header(0, 1000, &[0; 4]);
        let whole = in_fragments(&good);
        let ordinary = [part(b"ftyp", b"isom"), part(b"moov", &good)].concat();
        for bytes in [
            Vec::new(),
            vec![0; 64],
            ordinary,
            whole[..100].to_vec(),
            [fragment(60), whole].concat(),
            in_fragments(&[]),
            in_fragments(&[&good[..], &good].concat()),
            in_fragments(&[&good[..], &[0; 9]].concat()),
            in_fragments(&good[..20]),
            in_fragments(&part(b"mvhd", &[0; 18])),
            in_fragments(&header(0, 0, &[0; 4])),
            in_fragments(&header(0, u32::MAX, &[0; 4])),
            in_fragments(&header(0, 1000, &[0, 0, 0, 7])),
            in_fragments(&header(2, 1000, &[0; 4])),
        ] {
            fs::write(&path, &bytes).unwrap();
            assert!(!write_length(&path, Duration::from_secs(5)).unwrap());
            assert_eq!(fs::read(&path).unwrap(), bytes);
        }
        assert!(write_length(&dir.path().join("missing.mp4"), Duration::ZERO).is_err());
    }
}
