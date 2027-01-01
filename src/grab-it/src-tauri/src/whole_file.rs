use std::{
    fs, io,
    io::Write,
    path::{Path, PathBuf},
    sync::atomic::{AtomicU64, Ordering},
};

static WRITTEN: AtomicU64 = AtomicU64::new(0);

pub struct WholeFile {
    tmp: PathBuf,
    target: PathBuf,
}

impl WholeFile {
    pub fn write(target: &Path, bytes: &[u8]) -> io::Result<Self> {
        let target = fs::canonicalize(target).unwrap_or_else(|_| target.to_path_buf());
        let (tmp, mut file) = loop {
            let n = WRITTEN.fetch_add(1, Ordering::Relaxed);
            let tmp = target.with_file_name(format!(".grab-it-{}-{n}.tmp", std::process::id()));
            match fs::File::create_new(&tmp) {
                Ok(file) => break (tmp, file),
                Err(err) if err.kind() == io::ErrorKind::AlreadyExists => {}
                Err(err) => return Err(err),
            }
        };
        let whole = Self { tmp, target };
        file.write_all(bytes)?;
        file.sync_all()?;
        Ok(whole)
    }

    pub fn put_in_place(self) -> io::Result<()> {
        fs::rename(&self.tmp, &self.target)
    }
}

impl Drop for WholeFile {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.tmp);
    }
}

pub fn replace(target: &Path, bytes: &[u8]) -> io::Result<()> {
    WholeFile::write(target, bytes)?.put_in_place()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn names(dir: &Path) -> Vec<String> {
        let mut names: Vec<_> = fs::read_dir(dir)
            .unwrap()
            .map(|entry| entry.unwrap().file_name().into_string().unwrap())
            .collect();
        names.sort();
        names
    }

    #[test]
    fn the_old_file_stays_until_the_new_one_is_whole() {
        let dir = tempfile::tempdir().unwrap();
        let target = dir.path().join("photo.pdf");
        fs::write(&target, b"old").unwrap();
        let whole = WholeFile::write(&target, b"new").unwrap();
        assert_eq!(fs::read(&target).unwrap(), b"old");
        drop(whole);
        assert_eq!(fs::read(&target).unwrap(), b"old");
        assert_eq!(names(dir.path()), ["photo.pdf"]);
        replace(&target, b"new").unwrap();
        assert_eq!(fs::read(&target).unwrap(), b"new");
        assert_eq!(names(dir.path()), ["photo.pdf"]);
    }

    #[test]
    fn nothing_is_left_behind_when_the_file_cannot_be_put_in_place() {
        let dir = tempfile::tempdir().unwrap();
        let target = dir.path().join("taken");
        fs::create_dir(&target).unwrap();
        fs::write(target.join("kept"), b"kept").unwrap();
        assert!(replace(&target, b"new").is_err());
        assert_eq!(names(dir.path()), ["taken"]);
        assert!(replace(&dir.path().join("gone/photo.pdf"), b"new").is_err());
    }

    #[cfg(unix)]
    #[test]
    fn a_link_still_points_at_the_file_it_did() {
        let dir = tempfile::tempdir().unwrap();
        let (real, link) = (dir.path().join("real.png"), dir.path().join("link.png"));
        fs::write(&real, b"old").unwrap();
        std::os::unix::fs::symlink(&real, &link).unwrap();
        replace(&link, b"new").unwrap();
        assert!(link.is_symlink());
        assert_eq!(fs::read(&real).unwrap(), b"new");
    }
}
