use std::{
    collections::HashSet,
    fs::{self, File, OpenOptions},
    io::{self, Read, Write},
    path::{Path, PathBuf},
    time::{Duration, Instant, SystemTime},
};

use serde::{Deserialize, Serialize};
use tauri::Manager;

use crate::{
    audio::{self, Captured, Gap, Sound},
    ffmpeg,
    record::{self, SoundSource},
    rt::AppHandle,
};

const UNFINISHED_DIR: &str = "unfinished-recordings";
const ABANDONED_AFTER: Duration = Duration::from_secs(60 * 60);
const KEPT_FOR: Duration = Duration::from_secs(7 * 24 * 60 * 60);

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Track {
    source: SoundSource,
    wav: PathBuf,
    channels: u16,
    sample_rate: u32,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
enum Note {
    #[serde(rename_all = "camelCase")]
    Recording {
        video: PathBuf,
        fps: u32,
        remove_noise: bool,
        tracks: Vec<Track>,
    },
    Gap(Gap),
    Offset(usize, f64),
    Hole(usize, u64, u64),
}

pub struct Journal {
    file: File,
    path: PathBuf,
    gaps: usize,
    heard: Vec<(bool, usize)>,
}

impl Journal {
    pub fn start(
        dir: &Path,
        video: &Path,
        fps: u32,
        remove_noise: bool,
        sounds: &[Sound],
    ) -> io::Result<Self> {
        fs::create_dir_all(dir)?;
        let name = video.file_stem().unwrap_or_default().to_string_lossy();
        let path = dir.join(format!("{name}-{}.jsonl", std::process::id()));
        let file = audio::create_private(&path)?;
        let mut journal = Self {
            file,
            path,
            gaps: 0,
            heard: vec![(false, 0); sounds.len()],
        };
        let _ = journal.file.try_lock();
        journal.note(&Note::Recording {
            video: video.to_path_buf(),
            fps,
            remove_noise,
            tracks: sounds.iter().map(track_of).collect(),
        })?;
        Ok(journal)
    }

    fn note(&mut self, note: &Note) -> io::Result<()> {
        let mut line = serde_json::to_vec(note)?;
        line.push(b'\n');
        self.file.write_all(&line)
    }

    pub fn update(&mut self, started: Instant, gaps: &[Gap], sounds: &[Sound]) {
        let mut notes: Vec<Note> = gaps[self.gaps.min(gaps.len())..]
            .iter()
            .map(|gap| Note::Gap(*gap))
            .collect();
        self.gaps = gaps.len();
        for (index, (sound, (heard, holes))) in sounds.iter().zip(&mut self.heard).enumerate() {
            let (first_sample, new) = sound.noted(*holes);
            if let Some(first) = first_sample.filter(|_| !*heard) {
                *heard = true;
                notes.push(Note::Offset(index, audio::offset(started, first)));
            }
            *holes += new.len();
            notes.extend(new.iter().map(|(from, to)| Note::Hole(index, *from, *to)));
        }
        for note in &notes {
            if let Err(err) = self.note(note) {
                eprintln!("Grab-it: could not note how the recording goes on: {err}");
            }
        }
    }
}

impl Drop for Journal {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.path);
    }
}

fn track_of(sound: &Sound) -> Track {
    let (wav, channels, sample_rate) = sound.scratch();
    Track {
        source: SoundSource::of(sound.input()),
        wav,
        channels,
        sample_rate,
    }
}

#[derive(Debug)]
struct Heard {
    track: Track,
    offset: Option<f64>,
    holes: Vec<(u64, u64)>,
}

#[derive(Debug)]
struct Unfinished {
    video: PathBuf,
    fps: u32,
    remove_noise: bool,
    gaps: Vec<Gap>,
    tracks: Vec<Heard>,
}

impl Unfinished {
    fn read(text: &str) -> Option<Self> {
        let mut notes = text
            .lines()
            .map_while(|line| serde_json::from_str::<Note>(line).ok());
        let Some(Note::Recording {
            video,
            fps,
            remove_noise,
            tracks,
        }) = notes.next()
        else {
            return None;
        };
        let mut unfinished = Self {
            video,
            fps: fps.max(1),
            remove_noise,
            gaps: Vec::new(),
            tracks: tracks
                .into_iter()
                .map(|track| Heard {
                    track,
                    offset: None,
                    holes: Vec::new(),
                })
                .collect(),
        };
        for note in notes {
            match note {
                Note::Recording { .. } => {}
                Note::Gap(gap) => unfinished.gaps.push(gap),
                Note::Offset(index, offset) => {
                    if let Some(heard) = unfinished.tracks.get_mut(index) {
                        heard.offset = Some(offset);
                    }
                }
                Note::Hole(index, from, to) => {
                    if let Some(heard) = unfinished.tracks.get_mut(index)
                        && from < to
                    {
                        heard.holes.push((from, to));
                    }
                }
            }
        }
        Some(unfinished)
    }

    fn wavs(&self) -> impl Iterator<Item = &Path> {
        self.tracks.iter().map(|heard| heard.track.wav.as_path())
    }

    fn remove_sounds(&self) {
        for wav in self.wavs() {
            let _ = fs::remove_file(wav);
        }
    }

    fn captured(&self) -> io::Result<Vec<(SoundSource, Captured, f64)>> {
        let spare = self.video.parent().unwrap_or(&self.video);
        self.tracks
            .iter()
            .filter_map(
                |Heard {
                     track,
                     offset,
                     holes,
                 }| {
                    let offset = (*offset)?;
                    let sound = Captured::copy_of(
                        &track.wav,
                        (track.channels, track.sample_rate),
                        &self.gaps,
                        offset,
                        holes,
                        spare,
                    );
                    match sound {
                        Ok(sound) => Some(Ok((track.source, sound, offset))),
                        Err(err) if err.kind() == io::ErrorKind::NotFound => {
                            eprintln!("Grab-it: could not read {}: {err}", track.wav.display());
                            None
                        }
                        Err(err) => Some(Err(err)),
                    }
                },
            )
            .collect()
    }
}

enum Outcome {
    Finished(Duration),
    Nothing,
    Later(String),
}

fn finish(unfinished: &Unfinished, ffmpeg: &Path, noise_model: Option<&Path>) -> Outcome {
    let video = &unfinished.video;
    if !video.is_file() {
        return match video.parent() {
            Some(folder) if !folder.is_dir() => Outcome::Later("its folder is not there".into()),
            _ => Outcome::Nothing,
        };
    }
    if ffmpeg::probe_file(ffmpeg, video).audio {
        return Outcome::Nothing;
    }
    let recorded_at = fs::metadata(video).and_then(|video| video.modified());
    let length = match crate::fragments::keep_whole(video) {
        Ok(0) => return Outcome::Nothing,
        Ok(frames) => Duration::from_secs_f64(frames as f64 / f64::from(unfinished.fps)),
        Err(err) => return Outcome::Later(err.to_string()),
    };
    let captured = match unfinished.captured() {
        Ok(captured) => captured,
        Err(err) => return Outcome::Later(err.to_string()),
    };
    if captured.is_empty() {
        return Outcome::Nothing;
    }
    match record::add_left_behind(ffmpeg, video, captured, noise_model, unfinished.fps, length) {
        Ok(()) => {
            if let Ok(recorded_at) = recorded_at
                && let Err(err) = keep_date(video, recorded_at)
            {
                eprintln!(
                    "Grab-it: could not keep the date of {}: {err}",
                    video.display()
                );
            }
            Outcome::Finished(length)
        }
        Err(err) => Outcome::Later(err),
    }
}

fn keep_date(video: &Path, date: SystemTime) -> io::Result<()> {
    File::options().write(true).open(video)?.set_modified(date)
}

fn dir_in(app_data: &Path) -> PathBuf {
    app_data.join(UNFINISHED_DIR)
}

pub fn dir(app: &AppHandle) -> Option<PathBuf> {
    app.path().app_data_dir().ok().map(|data| dir_in(&data))
}

struct Held(File);

impl Drop for Held {
    fn drop(&mut self) {
        let _ = self.0.unlock();
    }
}

fn journals(dir: &Path) -> Vec<(PathBuf, Held, Option<Unfinished>)> {
    let Ok(entries) = fs::read_dir(dir) else {
        return Vec::new();
    };
    entries
        .flatten()
        .map(|entry| entry.path())
        .filter(|path| path.extension().is_some_and(|ending| ending == "jsonl"))
        .filter_map(|path| {
            let mut file = OpenOptions::new().read(true).write(true).open(&path).ok()?;
            file.try_lock().ok()?;
            let mut text = String::new();
            let read = file.read_to_string(&mut text);
            let held = Held(file);
            read.ok()?;
            Some((path, held, Unfinished::read(&text)))
        })
        .collect()
}

fn unchanged_for(path: &Path, age: Duration, now: SystemTime) -> bool {
    fs::metadata(path)
        .and_then(|meta| meta.modified())
        .ok()
        .and_then(|modified| now.duration_since(modified).ok())
        .is_some_and(|unchanged| unchanged >= age)
}

fn clear_abandoned(dir: &Path, scratch: &Path, now: SystemTime) {
    let mut awaited = HashSet::new();
    for (path, _lock, unfinished) in journals(dir) {
        let Some(unfinished) = unfinished else {
            let _ = fs::remove_file(path);
            continue;
        };
        if unchanged_for(&path, KEPT_FOR, now) {
            unfinished.remove_sounds();
            let _ = fs::remove_file(path);
        } else {
            awaited.extend(unfinished.wavs().map(Path::to_path_buf));
        }
    }
    let Ok(entries) = fs::read_dir(scratch) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if audio::is_scratch(&entry.file_name().to_string_lossy())
            && !awaited.contains(&path)
            && unchanged_for(&path, ABANDONED_AFTER, now)
        {
            let _ = fs::remove_file(path);
        }
    }
}

pub fn clear_abandoned_in_background(app_data: &Path) {
    let dir = dir_in(app_data);
    std::thread::spawn(move || clear_abandoned(&dir, &std::env::temp_dir(), SystemTime::now()));
}

fn finish_all(
    dir: &Path,
    ffmpeg: &Path,
    noise_model: Option<&Path>,
    in_use: impl Fn(&Path) -> bool,
    mut finished: impl FnMut(&Path, Duration),
) {
    for (path, _lock, unfinished) in journals(dir) {
        let Some(unfinished) = unfinished else {
            let _ = fs::remove_file(path);
            continue;
        };
        if in_use(&unfinished.video) {
            continue;
        }
        let model = noise_model.filter(|_| unfinished.remove_noise);
        match finish(&unfinished, ffmpeg, model) {
            Outcome::Later(err) => {
                eprintln!(
                    "Grab-it: could not add its sound to {} yet: {err}",
                    unfinished.video.display()
                );
                continue;
            }
            Outcome::Finished(length) => finished(&unfinished.video, length),
            Outcome::Nothing => {}
        }
        unfinished.remove_sounds();
        let _ = fs::remove_file(path);
    }
}

pub fn finish_left_behind(app: &AppHandle) {
    let (Some(dir), Some(ready)) = (dir(app), ffmpeg::ready(app)) else {
        return;
    };
    let noise_model = crate::noise::bundled_model(app);
    finish_all(
        &dir,
        &ready.path,
        noise_model.as_deref(),
        |video| crate::storage::is_in_use(app, video),
        |video, length| {
            crate::library::record_recording(app, video, length.as_millis() as u64);
        },
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{audio::WavWriter, ffmpeg::testing};

    fn track(source: SoundSource, wav: &Path) -> Track {
        Track {
            source,
            wav: wav.to_path_buf(),
            channels: 1,
            sample_rate: 48_000,
        }
    }

    fn write_journal(dir: &Path, notes: &[Note]) -> PathBuf {
        fs::create_dir_all(dir).unwrap();
        let path = dir.join("a-1.jsonl");
        let lines: Vec<String> = notes
            .iter()
            .map(|note| serde_json::to_string(note).unwrap())
            .collect();
        fs::write(&path, lines.join("\n") + "\n{\"gap\":{\"sta").unwrap();
        path
    }

    fn recording(video: &Path, tracks: Vec<Track>) -> Note {
        Note::Recording {
            video: video.to_path_buf(),
            fps: 30,
            remove_noise: false,
            tracks,
        }
    }

    fn half_written_wav(wav: &Path, samples: usize) {
        let mut writer = WavWriter::new(File::create(wav).unwrap(), 1, 48_000).unwrap();
        writer.write(&vec![8_000; samples]).unwrap();
    }

    fn recorded(ready: &ffmpeg::Ready, video: &Path, frames: usize) {
        let spec = ffmpeg::VideoSpec {
            input: (256, 256),
            input_format: ready.encoder.pixel_format(),
            output: (256, 256),
            fps: 30,
            bits_per_pixel: 0.1,
        };
        let mut out =
            ffmpeg::Video::start_recording(&ready.path, ready.encoder, &spec, video).unwrap();
        let mut frame = vec![90; spec.input_format.frame_bytes(256, 256)];
        for _ in 0..frames {
            out.write_raw(&mut frame).unwrap();
        }
        out.finish().unwrap();
    }

    #[test]
    fn the_sound_of_a_recording_that_was_cut_short_is_added_at_the_next_start() {
        let Some(ready) = testing::installed() else {
            return;
        };
        let dir = tempfile::tempdir().unwrap();
        let (video, wav) = (dir.path().join("a.mp4"), dir.path().join("mic.wav"));
        recorded(&ready, &video, 90);
        half_written_wav(&wav, 48_000 * 4);
        let journals = dir.path().join("journals");
        let journal = write_journal(
            &journals,
            &[
                recording(&video, vec![track(SoundSource::Microphone, &wav)]),
                Note::Offset(0, -0.1),
                Note::Gap(Gap {
                    start: Duration::from_secs(1),
                    length: Duration::from_millis(500),
                }),
            ],
        );
        let day = SystemTime::UNIX_EPOCH + Duration::from_secs(1_700_000_000);
        File::options()
            .write(true)
            .open(&video)
            .unwrap()
            .set_modified(day)
            .unwrap();
        let mut finished = Vec::new();
        finish_all(
            &journals,
            &ready.path,
            None,
            |_| false,
            |video, length| {
                finished.push((video.to_path_buf(), length));
            },
        );
        assert_eq!(finished, [(video.clone(), Duration::from_secs(3))]);
        let probe = ffmpeg::probe_file(&ready.path, &video);
        assert!(probe.audio);
        assert!(probe.duration_ms.unwrap().abs_diff(3000) < 100, "{probe:?}");
        assert!(testing::loudest(&ready.path, &video) > 0.1);
        assert_eq!(fs::metadata(&video).unwrap().modified().unwrap(), day);
        assert!(record::sound_path(&video).is_file());
        let sources = crate::recording_editor::audio_sources(&video, None);
        assert_eq!(sources.len(), 1);
        assert!(!wav.exists() && !journal.exists());
        assert!(!wav.with_extension("kept.wav").exists());
    }

    #[test]
    fn sound_waits_for_a_folder_that_is_away_but_not_for_a_deleted_recording() {
        let dir = tempfile::tempdir().unwrap();
        let wav = dir.path().join("mic.wav");
        for (video, waits) in [
            (dir.path().join("unplugged/a.mp4"), true),
            (dir.path().join("deleted.mp4"), false),
        ] {
            half_written_wav(&wav, 10);
            let tracks = vec![track(SoundSource::Microphone, &wav)];
            let journal = write_journal(dir.path(), &[recording(&video, tracks)]);
            finish_all(
                dir.path(),
                Path::new("unused"),
                None,
                |_| false,
                |_, _| panic!(),
            );
            assert_eq!((wav.exists(), journal.exists()), (waits, waits));
        }
    }

    #[test]
    fn a_recording_open_in_an_editor_waits_for_its_sound() {
        let dir = tempfile::tempdir().unwrap();
        let video = dir.path().join("a.mp4");
        fs::write(&video, b"video").unwrap();
        let wav = dir.path().join("a.wav");
        half_written_wav(&wav, 10);
        let track = track(SoundSource::Microphone, &wav);
        let journal = write_journal(dir.path(), &[recording(&video, vec![track])]);
        finish_all(
            dir.path(),
            Path::new("unused"),
            None,
            |path| path == video,
            |_, _| panic!(),
        );
        assert!(wav.exists() && journal.exists());
    }

    #[test]
    fn a_recording_under_way_in_another_copy_is_left_alone() {
        let dir = tempfile::tempdir().unwrap();
        let journal = write_journal(dir.path(), &[recording(Path::new("/gone/a.mp4"), vec![])]);
        let held = File::open(&journal).unwrap();
        held.try_lock().unwrap();
        assert!(super::journals(dir.path()).is_empty());
        held.unlock().unwrap();
        assert_eq!(super::journals(dir.path()).len(), 1);
    }

    #[test]
    fn abandoned_sound_is_removed_unless_a_recording_still_waits_for_it() {
        let dir = tempfile::tempdir().unwrap();
        let scratch = dir.path().join("tmp");
        fs::create_dir(&scratch).unwrap();
        let file = |name: &str| {
            let path = scratch.join(name);
            fs::write(&path, "sound").unwrap();
            path
        };
        let orphan = file("grab-it-microphone-12-0.wav");
        let awaited = file("grab-it-system-12-1.wav");
        let foreign = file("grab-it-notes.wav");
        let tracks = vec![track(SoundSource::System, &awaited)];
        write_journal(dir.path(), &[recording(Path::new("/gone/a.mp4"), tracks)]);
        let now = SystemTime::now();
        clear_abandoned(dir.path(), &scratch, now);
        assert!(orphan.exists(), "another copy may be writing it");
        clear_abandoned(dir.path(), &scratch, now + ABANDONED_AFTER * 2);
        assert!(!orphan.exists() && awaited.exists() && foreign.exists());
        clear_abandoned(dir.path(), &scratch, now + KEPT_FOR * 2);
        assert!(!awaited.exists() && foreign.exists());
        assert!(super::journals(dir.path()).is_empty());
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn a_recording_notes_what_its_sound_needs_and_forgets_it_once_it_ends() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let ffmpeg = dir.path().join("ffmpeg");
        fs::write(&ffmpeg, "#!/bin/sh\nprintf '%2000s' ''\nexec sleep 30\n").unwrap();
        fs::set_permissions(&ffmpeg, fs::Permissions::from_mode(0o755)).unwrap();
        let sounds = [Sound::start(&ffmpeg, audio::Input::System).unwrap()];
        let (wav, ..) = sounds[0].scratch();
        assert_eq!(
            fs::metadata(&wav).unwrap().permissions().mode() & 0o777,
            0o600
        );
        let deadline = Instant::now() + Duration::from_secs(10);
        while sounds[0].noted(0).0.is_none() && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(5));
        }
        let gap = Gap {
            start: Duration::from_secs(1),
            length: Duration::from_secs(2),
        };
        let journals = dir.path().join("journals");
        let mut journal =
            Journal::start(&journals, Path::new("/a/b.mp4"), 60, true, &sounds).unwrap();
        journal.update(Instant::now(), &[], &sounds);
        journal.update(Instant::now(), &[gap], &sounds);
        journal.update(Instant::now(), &[gap], &sounds);
        let noted = Unfinished::read(&fs::read_to_string(&journal.path).unwrap()).unwrap();
        assert_eq!((noted.fps, noted.remove_noise), (60, true));
        assert_eq!(noted.gaps, [gap]);
        let [
            Heard {
                track,
                offset: Some(_),
                holes,
            },
        ] = &noted.tracks[..]
        else {
            panic!("{noted:?}")
        };
        assert_eq!((&track.wav, track.source), (&wav, SoundSource::System));
        assert!(holes.is_empty());
        drop(journal);
        assert_eq!(fs::read_dir(&journals).unwrap().count(), 0);
    }
}
