use std::{
    fs::File,
    io::ErrorKind,
    path::Path,
    time::{Duration, Instant},
};

use image::ImageError;

const FIRST_RETRY: Duration = Duration::from_secs(5);
const LAST_RETRY: Duration = Duration::from_secs(300);

pub fn is_away(err: &ImageError, path: &Path) -> bool {
    let unreachable = match err {
        ImageError::IoError(err) => !matches!(
            err.kind(),
            ErrorKind::UnexpectedEof | ErrorKind::InvalidData | ErrorKind::InvalidInput
        ),
        _ => false,
    };
    unreachable || File::open(path).is_err()
}

#[derive(Debug, Default)]
pub struct Away {
    ids: Vec<i64>,
    tries: u32,
    again: Option<Instant>,
}

impl Away {
    pub fn add(&mut self, id: i64, now: Instant) {
        self.ids.push(id);
        let delay = FIRST_RETRY
            .saturating_mul(2u32.saturating_pow(self.tries))
            .min(LAST_RETRY);
        self.again.get_or_insert(now + delay);
    }

    pub fn is_first_try(&self) -> bool {
        self.tries == 0
    }

    pub fn ids(&mut self, now: Instant) -> &[i64] {
        if self.again.is_some_and(|again| again <= now) {
            self.ids.clear();
            self.again = None;
            self.tries += 1;
        }
        &self.ids
    }

    pub fn queue_is_empty(&mut self) -> Option<Instant> {
        if self.ids.is_empty() {
            self.tries = 0;
        }
        self.again
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_file_that_cannot_be_reached_is_away_and_a_broken_one_is_not() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("capture.png");
        let open = || image::open(&path).unwrap_err();
        let gone = open();
        assert!(is_away(&gone, &path));
        std::fs::write(&path, include_bytes!("../icons/32x32.png")).unwrap();
        assert!(is_away(&gone, &path));
        let whole = std::fs::read(&path).unwrap();
        for broken in [&b"not a picture"[..], &[], &whole[..whole.len() / 2]] {
            std::fs::write(&path, broken).unwrap();
            assert!(!is_away(&open(), &path), "{:?}", open());
        }
    }

    #[test]
    fn captures_that_are_away_are_tried_again_less_and_less_often() {
        let mut away = Away::default();
        let mut now = Instant::now();
        assert_eq!(away.queue_is_empty(), None);
        for seconds in [5, 10, 20, 40, 80, 160, 300, 300] {
            away.add(7, now);
            away.add(8, now + Duration::from_secs(1));
            assert_eq!(away.ids(now + Duration::from_secs(seconds - 1)), [7, 8]);
            let again = now + Duration::from_secs(seconds);
            assert_eq!(away.queue_is_empty(), Some(again));
            now = again;
            assert!(away.ids(now).is_empty());
        }
        assert!(!away.is_first_try());
        assert_eq!(away.queue_is_empty(), None);
        assert!(away.is_first_try());
    }
}
