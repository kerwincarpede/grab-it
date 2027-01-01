use std::{
    fs::{File, OpenOptions},
    io::{self, Read, Seek, SeekFrom},
    path::Path,
};

const HEADER: u64 = 8;
const LONG_HEADER: u64 = 16;
const SAMPLE_COUNT_AT: u64 = 4;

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
}
