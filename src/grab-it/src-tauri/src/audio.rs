#[cfg(target_os = "macos")]
mod system_mac;

use std::{
    fs::{self, File},
    io::{self, BufReader, BufWriter, Read, Seek, SeekFrom, Write},
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex, MutexGuard,
        atomic::{AtomicU32, AtomicU64, Ordering},
    },
    time::{Duration, Instant},
};

use crate::rt::AppHandle;
use serde::{Deserialize, Serialize};

#[cfg(any(target_os = "macos", target_os = "windows"))]
const START_TIMEOUT: Duration = Duration::from_secs(5);

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Input {
    Microphone(Option<String>),
    System,
}

impl Input {
    pub fn what(&self) -> &'static str {
        match self {
            Self::Microphone(_) => "the microphone",
            Self::System => "the system sound",
        }
    }

    fn silent(&self) -> &'static str {
        match self {
            Self::Microphone(_) => "the microphone sent no sound",
            Self::System => "the computer played no sound",
        }
    }

    fn tag(&self) -> &'static str {
        match self {
            Self::Microphone(_) => "microphone",
            Self::System => "system",
        }
    }

    fn gaps(&self) -> Gaps {
        match self {
            Self::System => Gaps::Fill,
            Self::Microphone(_) if cfg!(target_os = "windows") => Gaps::FillJumps,
            Self::Microphone(_) => Gaps::Ignore,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
enum Gaps {
    Ignore,
    Fill,
    FillJumps,
}

pub fn system_available() -> bool {
    #[cfg(target_os = "macos")]
    {
        system_mac::available()
    }
    #[cfg(any(target_os = "linux", target_os = "windows"))]
    {
        true
    }
    #[cfg(not(any(target_os = "linux", target_os = "macos", target_os = "windows")))]
    {
        false
    }
}

#[tauri::command]
#[specta::specta]
pub fn recording_system_audio() -> bool {
    system_available()
}

const SILENCE_AFTER: Duration = Duration::from_millis(100);
const CATCHES_UP_WITHIN: Duration = Duration::from_secs(1);
const LOSS_AFTER: Duration = Duration::from_millis(5);
const LOST_AFTER: Duration = Duration::from_secs(3);

#[derive(Debug, Clone, PartialEq, Eq, Serialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct MicrophoneInfo {
    pub id: String,
    pub name: String,
    pub is_default: bool,
}

pub struct WavWriter<W: Write + Seek> {
    out: W,
    data_bytes: u32,
}

const WAV_HEADER_BYTES: u32 = 44;

impl WavWriter<BufWriter<File>> {
    #[cfg_attr(not(target_os = "linux"), allow(dead_code))]
    fn truncate(&mut self, data_bytes: u64) -> io::Result<()> {
        self.out.flush()?;
        let end = u64::from(WAV_HEADER_BYTES) + data_bytes;
        self.out.get_ref().set_len(end)?;
        self.out.seek(SeekFrom::Start(end))?;
        self.data_bytes = u32::try_from(data_bytes).unwrap_or(u32::MAX);
        Ok(())
    }

    fn keep_written(self, frame_bytes: u64, at_most: u64) -> io::Result<u64> {
        let (mut file, _unwritten) = self.out.into_parts();
        let header = u64::from(WAV_HEADER_BYTES);
        let written = file.metadata()?.len().saturating_sub(header).min(at_most);
        let data_bytes = written / frame_bytes * frame_bytes;
        file.set_len(header + data_bytes)?;
        if let Err(err) = write_sizes(&mut file, u32::try_from(data_bytes).unwrap_or(u32::MAX)) {
            eprintln!("Grab-it: could not note the length of the sound: {err}");
        }
        Ok(data_bytes)
    }
}

fn write_sizes<W: Write + Seek>(out: &mut W, data_bytes: u32) -> io::Result<()> {
    out.seek(SeekFrom::Start(4))?;
    out.write_all(&(data_bytes.saturating_add(WAV_HEADER_BYTES - 8)).to_le_bytes())?;
    out.seek(SeekFrom::Start(40))?;
    out.write_all(&data_bytes.to_le_bytes())?;
    out.seek(SeekFrom::End(0))?;
    Ok(())
}

impl<W: Write + Seek> WavWriter<W> {
    pub fn new(mut out: W, channels: u16, sample_rate: u32) -> io::Result<Self> {
        let block_align = channels * 2;
        let mut header = Vec::with_capacity(WAV_HEADER_BYTES as usize);
        header.extend_from_slice(b"RIFF");
        header.extend_from_slice(&0u32.to_le_bytes());
        header.extend_from_slice(b"WAVEfmt ");
        header.extend_from_slice(&16u32.to_le_bytes());
        header.extend_from_slice(&1u16.to_le_bytes());
        header.extend_from_slice(&channels.to_le_bytes());
        header.extend_from_slice(&sample_rate.to_le_bytes());
        header.extend_from_slice(&(sample_rate * u32::from(block_align)).to_le_bytes());
        header.extend_from_slice(&block_align.to_le_bytes());
        header.extend_from_slice(&16u16.to_le_bytes());
        header.extend_from_slice(b"data");
        header.extend_from_slice(&0u32.to_le_bytes());
        out.write_all(&header)?;
        Ok(Self { out, data_bytes: 0 })
    }

    pub fn write(&mut self, samples: &[i16]) -> io::Result<()> {
        let mut buf = [0u8; 4096];
        for chunk in samples.chunks(buf.len() / 2) {
            for (dst, sample) in buf.as_chunks_mut::<2>().0.iter_mut().zip(chunk) {
                *dst = sample.to_le_bytes();
            }
            self.write_bytes(&buf[..chunk.len() * 2])?;
        }
        Ok(())
    }

    pub fn write_silence(&mut self, sample_count: usize) -> io::Result<()> {
        const ZEROS: [u8; 4096] = [0u8; 4096];
        let mut remaining = sample_count.saturating_mul(2);
        while remaining > 0 {
            let n = remaining.min(ZEROS.len());
            self.write_bytes(&ZEROS[..n])?;
            remaining -= n;
        }
        Ok(())
    }

    pub fn write_bytes(&mut self, bytes: &[u8]) -> io::Result<()> {
        self.out.write_all(bytes)?;
        self.data_bytes = self
            .data_bytes
            .saturating_add(u32::try_from(bytes.len()).unwrap_or(u32::MAX));
        Ok(())
    }

    pub fn finish(mut self) -> io::Result<W> {
        write_sizes(&mut self.out, self.data_bytes)?;
        self.out.flush()?;
        Ok(self.out)
    }
}

struct Late {
    from: u64,
    by: Duration,
    since: Instant,
}

struct Sink {
    writer: Option<WavWriter<BufWriter<File>>>,
    channels: u16,
    sample_rate: u32,
    first_sample: Option<Instant>,
    frames: u64,
    holes: Vec<(u64, u64)>,
    gaps: Gaps,
    late: Vec<Late>,
    last_push: Option<Instant>,
    captured_to: Option<Duration>,
    lost: Option<String>,
    cut_off: bool,
    muted: bool,
    meter: Meter,
    error: Option<String>,
}

#[derive(Debug, Clone, Default)]
pub struct Meter(Arc<AtomicU32>);

impl Meter {
    fn heard(&self, samples: &[i16]) {
        let peak = samples
            .iter()
            .map(|sample| sample.unsigned_abs())
            .max()
            .unwrap_or(0);
        let level = f32::from(peak) / f32::from(i16::MAX);
        self.0.fetch_max(level.to_bits(), Ordering::Relaxed);
    }

    pub fn take(&self) -> f32 {
        f32::from_bits(self.0.swap(0, Ordering::Relaxed)).clamp(0.0, 1.0)
    }
}

type SharedSink = Arc<Mutex<Sink>>;

fn lock(sink: &SharedSink) -> MutexGuard<'_, Sink> {
    sink.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

impl Sink {
    fn create(
        wav: &Path,
        channels: u16,
        sample_rate: u32,
        gaps: Gaps,
    ) -> Result<SharedSink, String> {
        let file = create_private(wav)
            .map_err(|err| format!("could not create {}: {err}", wav.display()))?;
        let writer = WavWriter::new(BufWriter::new(file), channels, sample_rate)
            .map_err(|err| format!("could not write {}: {err}", wav.display()))?;
        Ok(Arc::new(Mutex::new(Self {
            writer: Some(writer),
            channels,
            sample_rate,
            first_sample: None,
            frames: 0,
            holes: Vec::new(),
            gaps,
            late: Vec::new(),
            last_push: None,
            captured_to: None,
            lost: None,
            cut_off: false,
            muted: false,
            meter: Meter::default(),
            error: None,
        })))
    }

    #[cfg_attr(target_os = "windows", allow(dead_code))]
    fn push(&mut self, samples: &[i16], at: Instant) {
        self.push_captured(samples, at, None);
    }

    fn push_captured(&mut self, samples: &[i16], at: Instant, captured: Option<Duration>) {
        if samples.is_empty() || self.cut_off {
            return;
        }
        let skipped = captured
            .zip(self.captured_to)
            .map(|(captured, last)| captured.saturating_sub(last))
            .filter(|skipped| *skipped > LOSS_AFTER);
        let heard = first_sample_at(at, samples.len(), self.channels, self.sample_rate);
        let silence = match self.first_sample {
            None => {
                self.first_sample = Some(heard);
                0
            }
            Some(first) => match self.gaps {
                Gaps::Ignore => 0,
                Gaps::Fill => {
                    self.note_lateness(first, heard);
                    0
                }
                Gaps::FillJumps => skipped.map_or(0, |skipped| {
                    let late = lateness(first, self.frames, self.sample_rate, heard);
                    frames_in(skipped.min(late), self.sample_rate)
                }),
            },
        };
        self.last_push = Some(at);
        self.captured_to = captured
            .map(|captured| captured + span(samples.len(), self.channels, self.sample_rate));
        let channels = u64::from(self.channels.max(1));
        let Some(writer) = self.writer.as_mut() else {
            return;
        };
        let written = if self.muted {
            writer.write_silence(samples.len())
        } else {
            self.meter.heard(samples);
            writer.write(samples)
        };
        match written {
            Ok(()) => {
                if silence > 0 {
                    self.holes.push((self.frames, self.frames + silence));
                }
                self.frames += silence + samples.len() as u64 / channels;
            }
            Err(err) => self.stop_writing(&err, u64::MAX),
        }
    }

    fn note_lateness(&mut self, first: Instant, heard: Instant) {
        let late = lateness(first, self.frames, self.sample_rate, heard);
        let mut noted: Duration = self.late.iter().map(|late| late.by).sum();
        if late > noted + SILENCE_AFTER {
            self.late.push(Late {
                from: self.frames,
                by: late - noted,
                since: heard,
            });
        }
        while noted > late
            && let Some(last) = self.late.last_mut()
        {
            let caught_up = last.by.min(noted - late);
            last.by -= caught_up;
            noted -= caught_up;
            if last.by <= SILENCE_AFTER {
                noted -= last.by;
                self.late.pop();
            }
        }
        let settled = self
            .late
            .iter()
            .take_while(|late| heard.saturating_duration_since(late.since) >= CATCHES_UP_WITHIN);
        self.fill_late(settled.count());
    }

    fn fill_late(&mut self, count: usize) {
        let mut filled = 0;
        for late in self.late.drain(..count) {
            let silence = frames_in(late.by, self.sample_rate);
            let from = late.from + filled;
            self.holes.push((from, from + silence));
            filled += silence;
        }
        for late in &mut self.late {
            late.from += filled;
        }
        self.frames += filled;
    }

    fn stop_writing(&mut self, err: &io::Error, at_most: u64) {
        eprintln!("Grab-it: could not write the sound: {err}");
        self.cut_off = true;
        let frame_bytes = u64::from(self.channels.max(1)) * 2;
        let kept = self
            .writer
            .take()
            .map(|writer| writer.keep_written(frame_bytes, at_most));
        if matches!(kept, Some(Ok(bytes)) if bytes > 0) {
            self.lost.get_or_insert_with(|| {
                match err.kind() {
                    io::ErrorKind::StorageFull | io::ErrorKind::QuotaExceeded => {
                        "the temporary folder is full"
                    }
                    _ => "it could not be written any further",
                }
                .to_owned()
            });
        } else {
            self.error = Some(format!("could not write the sound: {err}"));
        }
    }

    #[cfg_attr(not(target_os = "linux"), allow(dead_code))]
    fn cut_off_after(&mut self, frames: u64, why: &str) {
        if self.cut_off {
            return;
        }
        self.cut_off = true;
        self.lost.get_or_insert_with(|| why.to_owned());
        if frames >= self.frames {
            return;
        }
        let bytes = frames * u64::from(self.channels.max(1)) * 2;
        if let Some(Err(err)) = self.writer.as_mut().map(|writer| writer.truncate(bytes)) {
            self.stop_writing(&err, bytes);
        }
        self.frames = frames;
        if frames == 0 {
            self.first_sample = None;
        }
    }

    fn lost(&self, now: Instant) -> Option<String> {
        if self.lost.is_some() {
            return self.lost.clone();
        }
        let steady = self.gaps != Gaps::Fill;
        self.last_push
            .filter(|last| steady && now.saturating_duration_since(*last) > LOST_AFTER)
            .map(|_| "it stopped sending sound".to_owned())
    }

    fn finish(&mut self) -> Result<Option<Instant>, String> {
        self.fill_late(self.late.len());
        if let Some(Err(err)) = self.writer.as_mut().map(|writer| writer.out.flush()) {
            self.stop_writing(&err, u64::MAX);
        }
        if let Some(Err(err)) = self.writer.take().map(WavWriter::finish) {
            eprintln!("Grab-it: could not note the length of the sound: {err}");
        }
        match self.error.take() {
            Some(err) => Err(err),
            None => Ok(self.first_sample),
        }
    }
}

fn lateness(first: Instant, written: u64, sample_rate: u32, heard: Instant) -> Duration {
    let rate = u64::from(sample_rate.max(1));
    let nanos = u128::from(written) * 1_000_000_000 / u128::from(rate);
    let accounted = first + Duration::from_nanos(u64::try_from(nanos).unwrap_or(u64::MAX));
    heard.saturating_duration_since(accounted)
}

fn frames_in(length: Duration, sample_rate: u32) -> u64 {
    (length.as_secs_f64() * f64::from(sample_rate)).round() as u64
}

fn write_silence<W: Write + Seek>(
    writer: &mut WavWriter<W>,
    frames: u64,
    channels: u16,
) -> io::Result<()> {
    const PIECE: u64 = 4800;
    if frames == 0 {
        return Ok(());
    }
    let channels = u64::from(channels.max(1));
    let zeros = vec![0u8; (PIECE * channels * 2) as usize];
    let mut left = frames;
    while left > 0 {
        let now = left.min(PIECE);
        writer.write_bytes(&zeros[..(now * channels * 2) as usize])?;
        left -= now;
    }
    Ok(())
}

#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
pub fn interleave_planes(planes: &[(&[f32], usize)], channels: usize) -> Vec<i16> {
    let frames = planes
        .iter()
        .map(|(samples, count)| samples.len() / (*count).max(1))
        .min()
        .unwrap_or(0);
    let total: usize = planes.iter().map(|(_, count)| *count).sum();
    if total == 0 || channels == 0 {
        return Vec::new();
    }
    let float = |sample: f32| (sample.clamp(-1.0, 1.0) * f32::from(i16::MAX)) as i16;
    let mut out = Vec::with_capacity(frames * channels);
    for frame in 0..frames {
        for channel in 0..channels {
            let mut wanted = channel.min(total - 1);
            for (samples, count) in planes {
                if wanted < *count {
                    out.push(float(samples[frame * count + wanted]));
                    break;
                }
                wanted -= count;
            }
        }
    }
    out
}

#[cfg_attr(target_os = "linux", allow(dead_code))]
fn surround_to_stereo(samples: &[i16], channels: usize) -> Vec<i16> {
    const CENTRE: usize = 2;
    const SIDES: usize = 4;
    let mix = |frame: &[i16], side: usize| {
        let others: f32 = frame[SIDES + side..]
            .iter()
            .step_by(2)
            .chain([&frame[CENTRE]])
            .map(|sample| f32::from(*sample))
            .sum();
        (f32::from(frame[side]) + others * std::f32::consts::FRAC_1_SQRT_2).round() as i16
    };
    samples
        .chunks_exact(channels)
        .flat_map(|frame| [mix(frame, 0), mix(frame, 1)])
        .collect()
}

pub fn first_sample_at(at: Instant, samples: usize, channels: u16, sample_rate: u32) -> Instant {
    at.checked_sub(span(samples, channels, sample_rate))
        .unwrap_or(at)
}

fn span(samples: usize, channels: u16, sample_rate: u32) -> Duration {
    let frames = samples / usize::from(channels.max(1));
    let nanos = frames as u128 * 1_000_000_000 / u128::from(sample_rate.max(1));
    Duration::from_nanos(u64::try_from(nanos).unwrap_or(u64::MAX))
}

pub fn offset(first_frame: Instant, first_sample: Instant) -> f64 {
    if first_sample >= first_frame {
        (first_sample - first_frame).as_secs_f64()
    } else {
        -(first_frame - first_sample).as_secs_f64()
    }
}

pub fn create_private(path: &Path) -> io::Result<File> {
    if let Err(err) = fs::remove_file(path)
        && err.kind() != io::ErrorKind::NotFound
    {
        return Err(err);
    }
    let mut options = File::options();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    options.open(path)
}

pub fn is_scratch(name: &str) -> bool {
    ["grab-it-microphone-", "grab-it-system-"]
        .iter()
        .any(|start| name.starts_with(start))
        && name.ends_with(".wav")
}

fn scratch_wav(tag: &str) -> PathBuf {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    std::env::temp_dir().join(format!(
        "grab-it-{tag}-{}-{}.wav",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ))
}

pub struct Captured {
    pub wav: PathBuf,
    pub first_sample: Instant,
    channels: u16,
    sample_rate: u32,
    holes: Vec<(u64, u64)>,
    pub lost: Option<String>,
}

impl Captured {
    pub fn copy_of(
        wav: &Path,
        (channels, sample_rate): (u16, u32),
        gaps: &[Gap],
        offset: f64,
        holes: &[(u64, u64)],
        spare: &Path,
    ) -> io::Result<Self> {
        let ranges = gap_frames(gaps, offset, sample_rate);
        let copy = cut_copy(wav, "kept.wav", spare, |copy| {
            cut_wav(wav, copy, channels, sample_rate, &ranges, holes)
        })?;
        Ok(Self {
            wav: copy,
            first_sample: Instant::now(),
            channels,
            sample_rate,
            holes: Vec::new(),
            lost: None,
        })
    }

    pub fn cut(&mut self, gaps: &[Gap], offset: f64, spare: &Path) -> io::Result<()> {
        let ranges = gap_frames(gaps, offset, self.sample_rate);
        if ranges.is_empty() && self.holes.is_empty() {
            return Ok(());
        }
        let cut = cut_copy(&self.wav, "cut.wav", spare, |copy| {
            cut_wav(
                &self.wav,
                copy,
                self.channels,
                self.sample_rate,
                &ranges,
                &self.holes,
            )
        })?;
        let whole = std::mem::replace(&mut self.wav, cut);
        let _ = fs::remove_file(whole);
        Ok(())
    }
}

fn cut_copy(
    wav: &Path,
    extension: &str,
    spare: &Path,
    write: impl Fn(&Path) -> io::Result<()>,
) -> io::Result<PathBuf> {
    let beside = wav.with_extension(extension);
    let elsewhere = spare.join(beside.file_name().unwrap_or_default());
    let attempt = |copy: PathBuf| {
        write(&copy)
            .inspect_err(|_| {
                let _ = fs::remove_file(&copy);
            })
            .map(|()| copy)
    };
    attempt(beside).or_else(|err| {
        eprintln!("Grab-it: cutting the sound in the save folder instead: {err}");
        attempt(elsewhere)
    })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Gap {
    pub start: Duration,
    pub length: Duration,
}

pub fn gap_frames(gaps: &[Gap], offset: f64, sample_rate: u32) -> Vec<(u64, u64)> {
    let frame_at = |seconds: f64| (seconds.max(0.0) * f64::from(sample_rate)).round() as u64;
    let mut ranges: Vec<(u64, u64)> = gaps
        .iter()
        .filter_map(|gap| {
            let start = gap.start.as_secs_f64() - offset;
            let from = frame_at(start);
            let to = frame_at(start + gap.length.as_secs_f64());
            (to > from).then_some((from, to))
        })
        .collect();
    ranges.sort_unstable();
    let mut merged: Vec<(u64, u64)> = Vec::with_capacity(ranges.len());
    for (from, to) in ranges {
        match merged.last_mut() {
            Some(last) if from <= last.1 => last.1 = last.1.max(to),
            _ => merged.push((from, to)),
        }
    }
    merged
}

fn cut_wav(
    from: &Path,
    to: &Path,
    channels: u16,
    sample_rate: u32,
    ranges: &[(u64, u64)],
    holes: &[(u64, u64)],
) -> io::Result<()> {
    let frame_bytes = u64::from(channels.max(1)) * 2;
    let mut input = BufReader::new(File::open(from)?);
    let file_frames = input
        .get_ref()
        .metadata()?
        .len()
        .saturating_sub(u64::from(WAV_HEADER_BYTES))
        / frame_bytes;
    let total = file_frames + holes.iter().map(|(from, to)| to - from).sum::<u64>();
    let mut writer = WavWriter::new(BufWriter::new(create_private(to)?), channels, sample_rate)?;
    let mut buffer = vec![0u8; 64 * 1024];
    for (start, end) in kept_ranges(ranges, total) {
        let mut at = start;
        while at < end {
            let mut before = 0;
            let mut next = None;
            for &(hole_start, hole_end) in holes {
                if hole_end <= at {
                    before += hole_end - hole_start;
                } else {
                    next = Some((hole_start, hole_end));
                    break;
                }
            }
            match next {
                Some((hole_start, hole_end)) if hole_start <= at => {
                    let until = hole_end.min(end);
                    write_silence(&mut writer, until - at, channels)?;
                    at = until;
                }
                next => {
                    let until = next.map_or(end, |(hole_start, _)| hole_start.min(end));
                    input.seek(SeekFrom::Start(
                        u64::from(WAV_HEADER_BYTES) + (at - before) * frame_bytes,
                    ))?;
                    let wanted = (until - at) * frame_bytes;
                    let copied = copy_bytes(&mut input, &mut writer, wanted, &mut buffer)?;
                    if copied < wanted {
                        return finish_cut(writer);
                    }
                    at = until;
                }
            }
        }
    }
    finish_cut(writer)
}

fn kept_ranges(ranges: &[(u64, u64)], total: u64) -> Vec<(u64, u64)> {
    let mut kept = Vec::with_capacity(ranges.len() + 1);
    let mut at = 0u64;
    for &(start, end) in ranges {
        let start = start.min(total);
        if start > at {
            kept.push((at, start));
        }
        at = at.max(end.min(total));
    }
    if total > at {
        kept.push((at, total));
    }
    kept
}

fn copy_bytes<R: Read, W: Write + Seek>(
    input: &mut R,
    writer: &mut WavWriter<W>,
    limit: u64,
    buffer: &mut [u8],
) -> io::Result<u64> {
    let mut copied = 0u64;
    while copied < limit {
        let want = usize::try_from(limit - copied)
            .unwrap_or(usize::MAX)
            .min(buffer.len());
        let read = match input.read(&mut buffer[..want]) {
            Ok(0) => break,
            Ok(read) => read,
            Err(err) if err.kind() == io::ErrorKind::Interrupted => continue,
            Err(err) => return Err(err),
        };
        writer.write_bytes(&buffer[..read])?;
        copied += read as u64;
    }
    Ok(copied)
}

fn finish_cut<W: Write + Seek>(writer: WavWriter<W>) -> io::Result<()> {
    writer.finish()?;
    Ok(())
}

impl Drop for Captured {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.wav);
    }
}

pub struct Sound {
    input: Input,
    wav: PathBuf,
    sink: SharedSink,
    capture: Option<platform::Capture>,
}

impl Sound {
    pub fn start(ffmpeg: &Path, input: Input) -> Result<Self, String> {
        let wav = scratch_wav(input.tag());
        match platform::Capture::start(ffmpeg, &input, &wav) {
            Ok((capture, sink)) => Ok(Self {
                input,
                wav,
                sink,
                capture: Some(capture),
            }),
            Err(err) => {
                let _ = std::fs::remove_file(&wav);
                Err(err)
            }
        }
    }

    pub fn what(&self) -> &'static str {
        self.input.what()
    }

    pub fn input(&self) -> &Input {
        &self.input
    }

    pub fn scratch(&self) -> (PathBuf, u16, u32) {
        let sink = lock(&self.sink);
        (self.wav.clone(), sink.channels, sink.sample_rate)
    }

    pub fn noted(&self, holes: usize) -> (Option<Instant>, Vec<(u64, u64)>) {
        let sink = lock(&self.sink);
        let new = sink.holes.get(holes..).unwrap_or_default().to_vec();
        (sink.first_sample, new)
    }

    pub fn set_muted(&self, muted: bool) {
        lock(&self.sink).muted = muted;
    }

    pub fn meter(&self) -> Meter {
        lock(&self.sink).meter.clone()
    }

    pub fn lost(&self) -> Option<String> {
        lock(&self.sink).lost(Instant::now())
    }

    pub fn stop(mut self) -> Result<Captured, String> {
        #[cfg(target_os = "linux")]
        if let Some(capture) = &self.capture {
            capture.check_microphone();
        }
        let lost = self.lost();
        let said = match self.capture.take() {
            Some(capture) => capture.stop(),
            None => None,
        };
        let (finished, channels, sample_rate, holes, lost) = {
            let mut sink = lock(&self.sink);
            let whole = !sink.cut_off;
            let finished = sink.finish();
            let lost = lost.or_else(|| sink.lost.clone().filter(|_| whole && sink.cut_off));
            let holes = std::mem::take(&mut sink.holes);
            (finished, sink.channels, sink.sample_rate, holes, lost)
        };
        let wav = std::mem::take(&mut self.wav);
        match finished {
            Ok(Some(first_sample)) => Ok(Captured {
                wav,
                first_sample,
                channels,
                sample_rate,
                holes,
                lost,
            }),
            Ok(None) => {
                let _ = std::fs::remove_file(&wav);
                Err(said
                    .or(lost)
                    .unwrap_or_else(|| self.input.silent().to_owned()))
            }
            Err(err) => {
                let _ = std::fs::remove_file(&wav);
                Err(err)
            }
        }
    }
}

impl Drop for Sound {
    fn drop(&mut self) {
        if let Some(capture) = self.capture.take() {
            capture.stop();
        }
        if !self.wav.as_os_str().is_empty() {
            let _ = std::fs::remove_file(&self.wav);
        }
    }
}

pub struct SetupListener {
    slot: Mutex<Slot>,
    stops: AtomicU64,
}

#[derive(Default)]
struct Slot {
    owner: Option<String>,
    listening: Option<Listening>,
}

struct Listening {
    meter: Meter,
    stop: std::sync::mpsc::Sender<()>,
}

impl Drop for Listening {
    fn drop(&mut self) {
        let _ = self.stop.send(());
    }
}

impl SetupListener {
    const fn new() -> Self {
        Self {
            slot: Mutex::new(Slot {
                owner: None,
                listening: None,
            }),
            stops: AtomicU64::new(0),
        }
    }

    fn lock(&self) -> MutexGuard<'_, Slot> {
        self.slot
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    fn claim(&self, owner: String) -> u64 {
        let mut slot = self.lock();
        let since = self.stops.fetch_add(1, Ordering::Relaxed) + 1;
        slot.listening = None;
        slot.owner = Some(owner);
        since
    }

    fn stop(&self) {
        let mut slot = self.lock();
        self.stops.fetch_add(1, Ordering::Relaxed);
        slot.listening = None;
        slot.owner = None;
    }

    fn stop_owned(&self, owner: &str) {
        let mut slot = self.lock();
        if slot.owner.as_deref() == Some(owner) {
            self.stops.fetch_add(1, Ordering::Relaxed);
            slot.listening = None;
            slot.owner = None;
        }
    }

    fn begin(&self, since: u64, listening: Listening) {
        let mut slot = self.lock();
        if self.stops.load(Ordering::Relaxed) == since {
            slot.listening = Some(listening);
        }
    }

    fn level(&self) -> Option<f32> {
        self.lock()
            .listening
            .as_ref()
            .map(|listening| listening.meter.take())
    }
}

static SETUP_LISTENER: SetupListener = SetupListener::new();

#[tauri::command(async)]
#[specta::specta]
pub fn setup_level_start(
    app: AppHandle,
    microphone: Option<String>,
    owner: String,
) -> Result<(), String> {
    let since = SETUP_LISTENER.claim(owner);
    let ffmpeg = crate::ffmpeg::ready(&app)
        .map(|ready| ready.path)
        .unwrap_or_default();
    let (started, meter) = std::sync::mpsc::channel();
    let (stop, stopped) = std::sync::mpsc::channel::<()>();
    std::thread::spawn(
        move || match Sound::start(&ffmpeg, Input::Microphone(microphone)) {
            Ok(sound) => {
                let _ = started.send(Ok(sound.meter()));
                let _ = stopped.recv();
                drop(sound);
            }
            Err(err) => {
                let _ = started.send(Err(err));
            }
        },
    );
    let meter = meter
        .recv()
        .map_err(|_| "the microphone stopped before it started".to_owned())??;
    SETUP_LISTENER.begin(since, Listening { meter, stop });
    Ok(())
}

#[tauri::command]
#[specta::specta]
pub fn setup_level_stop(owner: String) {
    SETUP_LISTENER.stop_owned(&owner);
}

pub fn stop_setup_level() {
    SETUP_LISTENER.stop();
}

#[tauri::command]
#[specta::specta]
pub fn setup_level() -> Option<f32> {
    SETUP_LISTENER.level()
}

pub fn microphones(ffmpeg: Option<&Path>) -> Result<Vec<MicrophoneInfo>, String> {
    platform::microphones(ffmpeg)
}

#[tauri::command(async)]
#[specta::specta]
pub fn recording_microphones(app: AppHandle) -> MicrophoneListing {
    let ffmpeg = crate::ffmpeg::ready(&app).map(|ready| ready.path);
    let listed = microphones(ffmpeg.as_deref());
    if let Err(err) = &listed {
        eprintln!("Grab-it: could not list the microphones: {err}");
    }
    listing(listed, cfg!(target_os = "linux"))
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, specta::Type)]
pub struct MicrophoneListing {
    pub microphones: Vec<MicrophoneInfo>,
    pub note: Option<String>,
}

fn listing(listed: Result<Vec<MicrophoneInfo>, String>, sound_server: bool) -> MicrophoneListing {
    let (microphones, note) = match listed {
        Ok(found) if found.is_empty() => (found, Some("No microphones found.")),
        Ok(found) => (found, None),
        Err(_) if sound_server => (
            Vec::new(),
            Some("No microphones found. Your sound server is not running."),
        ),
        Err(_) => (Vec::new(), Some("Your microphones could not be listed.")),
    };
    MicrophoneListing {
        microphones,
        note: note.map(str::to_owned),
    }
}

#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
const MONITOR_SUFFIX: &str = ".monitor";

#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
fn is_connected(device: Option<&str>, text: &str) -> Option<bool> {
    let listed = parse_pulse_sources(text);
    if listed.is_empty() && !text.contains(MONITOR_SUFFIX) {
        return None;
    }
    Some(match device.filter(|device| !device.is_empty()) {
        Some(device) => listed.iter().any(|microphone| microphone.id == device),
        None => !listed.is_empty(),
    })
}

#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
pub fn pulse_failure(text: &str) -> Option<&str> {
    text.lines()
        .find_map(|line| line.strip_prefix("Cannot list sources:"))
        .map(str::trim)
}

#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
fn without_media_types(name: &str) -> &str {
    name.strip_suffix(']')
        .or_else(|| {
            let (name, types) = name.rsplit_once("] (")?;
            types.ends_with(')').then_some(name)
        })
        .unwrap_or(name)
}

#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
pub fn parse_pulse_sources(text: &str) -> Vec<MicrophoneInfo> {
    text.lines()
        .filter(|line| line.starts_with(['*', ' ']))
        .filter_map(|line| {
            let line = line.trim_end();
            let (is_default, rest) = match line.strip_prefix('*') {
                Some(rest) => (true, rest),
                None => (false, line),
            };
            let rest = rest.trim_start();
            let (id, name) = match rest.split_once(" [") {
                Some((id, name)) => (id.trim(), without_media_types(name).trim()),
                None => (rest.trim(), ""),
            };
            if id.is_empty() || id.ends_with(MONITOR_SUFFIX) {
                return None;
            }
            Some(MicrophoneInfo {
                id: id.to_owned(),
                name: if name.is_empty() { id } else { name }.to_owned(),
                is_default,
            })
        })
        .collect()
}

#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
pub const PULSE_RATE: u32 = 48_000;

#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
pub fn pulse_source(input: &Input) -> (&str, u16) {
    match input {
        Input::Microphone(device) => (
            device
                .as_deref()
                .filter(|device| !device.is_empty())
                .unwrap_or("default"),
            1,
        ),
        Input::System => ("@DEFAULT_MONITOR@", 2),
    }
}

#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
pub fn pulse_capture_args(source: &str, channels: u16) -> Vec<std::ffi::OsString> {
    let rate = PULSE_RATE.to_string();
    let fragment = (PULSE_RATE / 50 * u32::from(channels) * 2).to_string();
    let channels = channels.to_string();
    [
        "-hide_banner",
        "-loglevel",
        "error",
        "-nostdin",
        "-f",
        "pulse",
        "-sample_rate",
        rate.as_str(),
        "-channels",
        channels.as_str(),
        "-fragment_size",
        fragment.as_str(),
        "-i",
        source,
        "-f",
        "s16le",
        "pipe:1",
    ]
    .into_iter()
    .map(std::ffi::OsString::from)
    .collect()
}

#[cfg(target_os = "linux")]
mod platform {
    use std::{
        io::Read,
        path::{Path, PathBuf},
        process::{Child, Stdio},
        sync::{
            Arc,
            atomic::{AtomicU64, Ordering},
            mpsc,
        },
        thread::{self, JoinHandle},
        time::{Duration, Instant},
    };

    use super::{
        Input, MicrophoneInfo, PULSE_RATE, SharedSink, Sink, is_connected, lock,
        parse_pulse_sources, pulse_capture_args, pulse_failure, pulse_source,
    };

    const EXIT_TIMEOUT: Duration = Duration::from_secs(5);
    const LIST_TIMEOUT: Duration = Duration::from_secs(5);
    const CHECK_INTERVAL: Duration = Duration::from_secs(2);

    pub struct Capture {
        child: Child,
        reader: Option<JoinHandle<()>>,
        stderr: Option<JoinHandle<String>>,
        what: &'static str,
        microphone: Option<(Arc<Microphone>, mpsc::Sender<()>)>,
    }

    struct Microphone {
        ffmpeg: PathBuf,
        device: Option<String>,
        sink: SharedSink,
        frames_from_it: AtomicU64,
    }

    impl Microphone {
        fn check(&self) -> bool {
            let frames = {
                let sink = lock(&self.sink);
                if sink.cut_off {
                    return false;
                }
                sink.frames
            };
            match connected(&self.ffmpeg, self.device.as_deref()) {
                Some(true) => {
                    self.frames_from_it.fetch_max(frames, Ordering::Relaxed);
                }
                Some(false) => {
                    let frames = self.frames_from_it.load(Ordering::Relaxed);
                    lock(&self.sink).cut_off_after(frames, "it was disconnected");
                    return false;
                }
                None => {}
            }
            true
        }

        fn keep_checking(self: &Arc<Self>) -> mpsc::Sender<()> {
            let (stop, stopped) = mpsc::channel();
            let microphone = Arc::clone(self);
            thread::spawn(move || {
                while stopped.recv_timeout(CHECK_INTERVAL) == Err(mpsc::RecvTimeoutError::Timeout)
                    && microphone.check()
                {}
            });
            stop
        }
    }

    fn connected(ffmpeg: &Path, device: Option<&str>) -> Option<bool> {
        sources(ffmpeg)
            .ok()
            .and_then(|text| is_connected(device, &text))
    }

    fn sources(ffmpeg: &Path) -> Result<String, String> {
        let mut child = crate::ffmpeg::command(ffmpeg)
            .args(["-hide_banner", "-sources", "pulse"])
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|err| format!("could not start {}: {err}", ffmpeg.display()))?;
        let stdout = child.stdout.take();
        let text = thread::spawn(move || {
            let mut text = Vec::new();
            if let Some(mut stdout) = stdout {
                let _ = stdout.read_to_end(&mut text);
            }
            String::from_utf8_lossy(&text).into_owned()
        });
        crate::ffmpeg::wait_for(&mut child, LIST_TIMEOUT)
            .ok_or("the sound server did not answer")?;
        Ok(text.join().unwrap_or_default())
    }

    impl Capture {
        pub fn start(
            ffmpeg: &Path,
            input: &Input,
            wav: &Path,
        ) -> Result<(Self, SharedSink), String> {
            if let Input::Microphone(device) = input
                && connected(ffmpeg, device.as_deref()) == Some(false)
            {
                return Err(match device {
                    Some(_) => "it is not connected".to_owned(),
                    None => "there is no microphone".to_owned(),
                });
            }
            let (source, channels) = pulse_source(input);
            let sink = Sink::create(wav, channels, PULSE_RATE, input.gaps())?;
            let mut child = crate::ffmpeg::command(ffmpeg)
                .args(pulse_capture_args(source, channels))
                .stdin(Stdio::null())
                .stdout(Stdio::piped())
                .stderr(Stdio::piped())
                .spawn()
                .map_err(|err| format!("could not start {}: {err}", ffmpeg.display()))?;
            let stderr = child.stderr.take().map(|mut stderr| {
                thread::spawn(move || {
                    let mut text = String::new();
                    let _ = stderr.read_to_string(&mut text);
                    text
                })
            });
            let reader = child.stdout.take().map(|mut stdout| {
                let sink = SharedSink::clone(&sink);
                thread::spawn(move || {
                    let mut buffer = vec![0u8; 8 * 1024];
                    let mut carry: Option<u8> = None;
                    loop {
                        let read = match stdout.read(&mut buffer) {
                            Ok(0) | Err(_) => break,
                            Ok(read) => read,
                        };
                        let at = Instant::now();
                        let mut bytes = Vec::with_capacity(read + 1);
                        bytes.extend(carry.take());
                        bytes.extend_from_slice(&buffer[..read]);
                        if !bytes.len().is_multiple_of(2) {
                            carry = bytes.pop();
                        }
                        let samples: Vec<i16> = bytes
                            .as_chunks::<2>()
                            .0
                            .iter()
                            .map(|pair| i16::from_le_bytes(*pair))
                            .collect();
                        lock(&sink).push(&samples, at);
                    }
                    lock(&sink)
                        .lost
                        .get_or_insert_with(|| "it was disconnected".to_owned());
                })
            });
            let microphone = match input {
                Input::Microphone(device) => {
                    let microphone = Arc::new(Microphone {
                        ffmpeg: ffmpeg.to_owned(),
                        device: device.clone(),
                        sink: SharedSink::clone(&sink),
                        frames_from_it: AtomicU64::new(0),
                    });
                    let checking = microphone.keep_checking();
                    Some((microphone, checking))
                }
                Input::System => None,
            };
            Ok((
                Self {
                    child,
                    reader,
                    stderr,
                    what: input.what(),
                    microphone,
                },
                sink,
            ))
        }

        pub fn check_microphone(&self) {
            if let Some((microphone, _)) = &self.microphone {
                microphone.check();
            }
        }

        pub fn stop(mut self) -> Option<String> {
            let exited_early =
                matches!(self.child.try_wait(), Ok(Some(status)) if !status.success());
            let _ = self.child.kill();
            let _ = crate::ffmpeg::wait_for(&mut self.child, EXIT_TIMEOUT);
            if let Some(reader) = self.reader.take() {
                let _ = reader.join();
            }
            let said = self
                .stderr
                .take()
                .and_then(|reader| reader.join().ok())
                .unwrap_or_default();
            let what = self.what;
            exited_early.then(|| {
                crate::ffmpeg::last_line(&said)
                    .map(|line| format!("ffmpeg could not record {what}: {line}"))
                    .unwrap_or_else(|| format!("ffmpeg could not record {what}"))
            })
        }
    }

    pub fn microphones(ffmpeg: Option<&Path>) -> Result<Vec<MicrophoneInfo>, String> {
        let Some(ffmpeg) = ffmpeg else {
            return Ok(Vec::new());
        };
        let text = sources(ffmpeg)?;
        match pulse_failure(&text) {
            Some(err) => Err(err.to_owned()),
            None => Ok(parse_pulse_sources(&text)),
        }
    }
}

#[cfg(any(target_os = "macos", target_os = "windows"))]
mod platform {
    use std::{
        fmt::Write,
        path::Path,
        sync::mpsc,
        thread::{self, JoinHandle},
        time::{Duration, Instant},
    };

    use cpal::{
        Data, ErrorKind, InputCallbackInfo, SampleFormat, SupportedStreamConfig,
        traits::{DeviceTrait, HostTrait, StreamTrait},
    };

    use super::{Input, MicrophoneInfo, START_TIMEOUT, SharedSink, Sink, lock, surround_to_stereo};

    enum Held {
        Cpal(#[allow(dead_code)] cpal::Stream),
        #[cfg(target_os = "macos")]
        Screen(#[allow(dead_code)] super::system_mac::Stream),
    }

    pub struct Capture {
        stop: mpsc::Sender<()>,
        thread: Option<JoinHandle<()>>,
    }

    impl Capture {
        pub fn start(
            _ffmpeg: &Path,
            input: &Input,
            wav: &Path,
        ) -> Result<(Self, SharedSink), String> {
            let (ready_tx, ready_rx) = mpsc::channel::<Result<SharedSink, String>>();
            let (stop_tx, stop_rx) = mpsc::channel::<()>();
            let what = input.what();
            let input = input.clone();
            let wav = wav.to_owned();
            let thread = thread::Builder::new()
                .name(format!("grab-it-{}", input.tag()))
                .spawn(move || match open(&input, &wav) {
                    Ok((stream, sink)) => {
                        let _ = ready_tx.send(Ok(sink));
                        let _ = stop_rx.recv();
                        drop(stream);
                    }
                    Err(err) => {
                        let _ = ready_tx.send(Err(err));
                    }
                })
                .map_err(|err| format!("could not start {what}: {err}"))?;
            let capture = Self {
                stop: stop_tx,
                thread: Some(thread),
            };
            match ready_rx.recv_timeout(START_TIMEOUT) {
                Ok(Ok(sink)) => Ok((capture, sink)),
                Ok(Err(err)) => Err(err),
                Err(_) => Err(format!("{what} did not start")),
            }
        }

        pub fn stop(mut self) -> Option<String> {
            let _ = self.stop.send(());
            if let Some(thread) = self.thread.take() {
                let _ = thread.join();
            }
            None
        }
    }

    fn open(input: &Input, wav: &Path) -> Result<(Held, SharedSink), String> {
        match input {
            Input::Microphone(name) => open_microphone(name.as_deref(), wav)
                .map(|(stream, sink)| (Held::Cpal(stream), sink)),
            #[cfg(target_os = "windows")]
            Input::System => open_loopback(wav).map(|(stream, sink)| (Held::Cpal(stream), sink)),
            #[cfg(target_os = "macos")]
            Input::System => super::system_mac::Stream::start(wav)
                .map(|(stream, sink)| (Held::Screen(stream), sink)),
        }
    }

    #[cfg(target_os = "windows")]
    fn open_loopback(wav: &Path) -> Result<(cpal::Stream, SharedSink), String> {
        let device = cpal::default_host()
            .default_output_device()
            .ok_or("there is no sound output")?;
        let supported = device
            .default_output_config()
            .map_err(|err| format!("could not use the sound output: {err}"))?;
        start_stream(&device, supported, wav, &Input::System)
    }

    pub fn label(device: &impl std::fmt::Display) -> Option<String> {
        let mut label = String::new();
        write!(label, "{device}").ok()?;
        Some(label)
    }

    fn open_microphone(
        name: Option<&str>,
        wav: &Path,
    ) -> Result<(cpal::Stream, SharedSink), String> {
        let host = cpal::default_host();
        let named = name.and_then(|name| {
            let found = host.input_devices().ok().and_then(|mut devices| {
                devices.find(|device| label(device).as_deref() == Some(name))
            });
            if found.is_none() {
                eprintln!("Grab-it: no microphone named {name}; recording the default one");
            }
            found
        });
        let device = named
            .or_else(|| host.default_input_device())
            .ok_or("there is no microphone")?;
        let supported = device
            .default_input_config()
            .map_err(|err| format!("could not use the microphone: {err}"))?;
        start_stream(&device, supported, wav, &Input::Microphone(None))
    }

    fn start_stream(
        device: &cpal::Device,
        supported: SupportedStreamConfig,
        wav: &Path,
        input: &Input,
    ) -> Result<(cpal::Stream, SharedSink), String> {
        let what = input.what();
        let microphone = matches!(input, Input::Microphone(_));
        let format = supported.sample_format();
        if !matches!(
            format,
            SampleFormat::F32
                | SampleFormat::F64
                | SampleFormat::I8
                | SampleFormat::I16
                | SampleFormat::I32
                | SampleFormat::U8
                | SampleFormat::U16
        ) {
            return Err(format!("{what} sends {format} samples"));
        }
        let config = supported.config();
        let channels = usize::from(config.channels.max(1));
        let kept = channels.min(2);
        let sink = Sink::create(wav, kept as u16, config.sample_rate, input.gaps())?;
        let writer = SharedSink::clone(&sink);
        let failing = SharedSink::clone(&sink);
        let stream = device
            .build_input_stream_raw(
                config,
                format,
                move |data: &Data, info: &InputCallbackInfo| {
                    let at = Instant::now();
                    let captured = u64::try_from(info.timestamp().capture.as_nanos())
                        .ok()
                        .map(Duration::from_nanos);
                    let samples = to_i16(data);
                    let samples: Vec<i16> = if kept == channels {
                        samples
                    } else if !microphone && matches!(channels, 6 | 8) {
                        surround_to_stereo(&samples, channels)
                    } else {
                        samples
                            .chunks(channels)
                            .flat_map(|frame| frame.iter().take(kept).copied())
                            .collect()
                    };
                    lock(&writer).push_captured(&samples, at, captured);
                },
                move |err| {
                    eprintln!("Grab-it: {what} failed: {err}");
                    if !goes_on(&err, microphone) {
                        lock(&failing)
                            .lost
                            .get_or_insert_with(|| "it was disconnected".to_owned());
                    }
                },
                None,
            )
            .map_err(|err| format!("could not open {what}: {err}"))?;
        stream
            .play()
            .map_err(|err| format!("could not start {what}: {err}"))?;
        Ok((stream, sink))
    }

    pub fn goes_on(err: &cpal::Error, microphone: bool) -> bool {
        match err.kind() {
            ErrorKind::Xrun | ErrorKind::RealtimeDenied | ErrorKind::DeviceChanged => true,
            ErrorKind::StreamInvalidated => microphone && err.message().is_none(),
            _ => false,
        }
    }

    fn to_i16(data: &Data) -> Vec<i16> {
        let float = |sample: f64| (sample.clamp(-1.0, 1.0) * f64::from(i16::MAX)) as i16;
        match data.sample_format() {
            SampleFormat::F32 => data
                .as_slice::<f32>()
                .map(|s| s.iter().map(|&x| float(f64::from(x))).collect()),
            SampleFormat::F64 => data
                .as_slice::<f64>()
                .map(|s| s.iter().map(|&x| float(x)).collect()),
            SampleFormat::I16 => data.as_slice::<i16>().map(<[i16]>::to_vec),
            SampleFormat::I32 => data
                .as_slice::<i32>()
                .map(|s| s.iter().map(|&x| (x >> 16) as i16).collect()),
            SampleFormat::I8 => data
                .as_slice::<i8>()
                .map(|s| s.iter().map(|&x| i16::from(x) << 8).collect()),
            SampleFormat::U8 => data
                .as_slice::<u8>()
                .map(|s| s.iter().map(|&x| (i16::from(x) - 128) << 8).collect()),
            SampleFormat::U16 => data
                .as_slice::<u16>()
                .map(|s| s.iter().map(|&x| (i32::from(x) - 32768) as i16).collect()),
            _ => None,
        }
        .unwrap_or_default()
    }

    pub fn microphones(_ffmpeg: Option<&Path>) -> Result<Vec<MicrophoneInfo>, String> {
        let host = cpal::default_host();
        let default = host
            .default_input_device()
            .and_then(|device| label(&device));
        let devices = host
            .input_devices()
            .map_err(|err| format!("could not list the microphones: {err}"))?;
        let mut list: Vec<MicrophoneInfo> = Vec::new();
        for device in devices {
            let Some(name) = label(&device) else {
                continue;
            };
            if list.iter().any(|known| known.id == name) {
                continue;
            }
            list.push(MicrophoneInfo {
                is_default: default.as_deref() == Some(name.as_str()),
                id: name.clone(),
                name,
            });
        }
        Ok(list)
    }
}

#[cfg(not(any(target_os = "linux", target_os = "macos", target_os = "windows")))]
mod platform {
    use std::path::Path;

    use super::{Input, MicrophoneInfo, SharedSink};

    pub struct Capture;

    impl Capture {
        pub fn start(
            _ffmpeg: &Path,
            input: &Input,
            _wav: &Path,
        ) -> Result<(Self, SharedSink), String> {
            Err(format!("recording {} is not supported here", input.what()))
        }

        pub fn stop(self) -> Option<String> {
            None
        }
    }

    pub fn microphones(_ffmpeg: Option<&Path>) -> Result<Vec<MicrophoneInfo>, String> {
        Ok(Vec::new())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    #[test]
    fn setup_listener_reads_its_meter_and_stops_its_microphone() {
        let listener = SetupListener::new();
        assert_eq!(listener.level(), None);
        let meter = Meter::default();
        let (stop, stopped) = std::sync::mpsc::channel();
        let since = listener.claim("a".into());
        listener.begin(
            since,
            Listening {
                meter: meter.clone(),
                stop,
            },
        );
        meter.heard(&[0, i16::MAX / 2, -1]);
        let level = listener.level().unwrap();
        assert!((level - 0.5).abs() < 0.01, "{level}");
        assert_eq!(listener.level(), Some(0.0));
        listener.stop();
        assert_eq!(listener.level(), None);
        assert!(stopped.try_recv().is_ok());
    }

    fn listening() -> (Listening, std::sync::mpsc::Receiver<()>) {
        let (stop, stopped) = std::sync::mpsc::channel();
        (
            Listening {
                meter: Meter::default(),
                stop,
            },
            stopped,
        )
    }

    #[test]
    fn a_setup_start_that_lands_after_its_stop_or_a_newer_start_is_dropped() {
        let listener = SetupListener::new();
        let since = listener.claim("a".into());
        listener.stop_owned("a");
        let (late, stopped) = listening();
        listener.begin(since, late);
        assert_eq!(listener.level(), None);
        assert!(stopped.try_recv().is_ok());

        let old = listener.claim("a".into());
        let new = listener.claim("b".into());
        let (current, _current_stopped) = listening();
        listener.begin(new, current);
        let (late, stopped) = listening();
        listener.begin(old, late);
        assert!(stopped.try_recv().is_ok());
        assert_eq!(listener.level(), Some(0.0));
    }

    #[test]
    fn a_page_stops_only_the_microphone_it_started() {
        let listener = SetupListener::new();
        let since = listener.claim("b".into());
        let (current, stopped) = listening();
        listener.begin(since, current);
        listener.stop_owned("a");
        assert_eq!(listener.level(), Some(0.0));
        assert!(stopped.try_recv().is_err());
        listener.stop_owned("b");
        assert_eq!(listener.level(), None);
    }

    #[test]
    fn a_wav_holds_its_samples_and_their_sizes() {
        let mut writer = WavWriter::new(Cursor::new(Vec::new()), 1, 48_000).unwrap();
        writer.write(&[0, 1, -1]).unwrap();
        writer.write(&[i16::MAX]).unwrap();
        let bytes = writer.finish().unwrap().into_inner();
        assert_eq!(bytes.len(), 44 + 8);
        assert_eq!(&bytes[0..4], b"RIFF");
        assert_eq!(u32::from_le_bytes(bytes[4..8].try_into().unwrap()), 36 + 8);
        assert_eq!(&bytes[8..16], b"WAVEfmt ");
        assert_eq!(u16::from_le_bytes([bytes[20], bytes[21]]), 1);
        assert_eq!(u16::from_le_bytes([bytes[22], bytes[23]]), 1);
        assert_eq!(
            u32::from_le_bytes(bytes[24..28].try_into().unwrap()),
            48_000
        );
        assert_eq!(
            u32::from_le_bytes(bytes[28..32].try_into().unwrap()),
            96_000
        );
        assert_eq!(u16::from_le_bytes([bytes[32], bytes[33]]), 2);
        assert_eq!(u16::from_le_bytes([bytes[34], bytes[35]]), 16);
        assert_eq!(&bytes[36..40], b"data");
        assert_eq!(u32::from_le_bytes(bytes[40..44].try_into().unwrap()), 8);
        assert_eq!(&bytes[44..], &[0, 0, 1, 0, 0xff, 0xff, 0xff, 0x7f]);
    }

    #[test]
    fn the_first_sample_was_heard_a_chunk_before_it_arrived() {
        let at = Instant::now() + Duration::from_secs(1);
        assert_eq!(
            first_sample_at(at, 1920, 2, 48_000),
            at - Duration::from_millis(20)
        );
        assert_eq!(first_sample_at(at, 0, 1, 48_000), at);
    }

    #[test]
    fn the_sound_is_shifted_by_the_gap_to_the_first_frame() {
        let frame = Instant::now() + Duration::from_secs(1);
        let later = frame + Duration::from_millis(120);
        let earlier = frame - Duration::from_millis(250);
        assert!((offset(frame, later) - 0.12).abs() < 1e-9);
        assert!((offset(frame, earlier) + 0.25).abs() < 1e-9);
        assert_eq!(offset(frame, frame), 0.0);
    }

    #[test]
    fn a_muted_sink_writes_silence_of_the_same_length_and_meters_nothing() {
        let dir = tempfile::tempdir().unwrap();
        let wav = dir.path().join("muted.wav");
        let sink = Sink::create(&wav, 1, 1000, Gaps::Ignore).unwrap();
        let meter = lock(&sink).meter.clone();
        let at = Instant::now();
        lock(&sink).push(&[i16::MAX / 2; 100], at);
        assert!((meter.take() - 0.5).abs() < 0.01);
        assert_eq!(meter.take(), 0.0);
        lock(&sink).muted = true;
        lock(&sink).push(&[i16::MAX; 100], at + Duration::from_millis(100));
        assert_eq!(meter.take(), 0.0);
        lock(&sink).finish().unwrap();
        let bytes = std::fs::read(&wav).unwrap();
        assert_eq!(bytes.len(), 44 + 400);
        assert!(bytes[44 + 200..].iter().all(|byte| *byte == 0));
        assert!(bytes[44..44 + 200].iter().any(|byte| *byte != 0));
    }

    #[test]
    fn sleep_leaves_a_hole_in_the_microphone_but_a_late_chunk_does_not() {
        let dir = tempfile::tempdir().unwrap();
        let sink = Sink::create(&dir.path().join("mic.wav"), 1, 1000, Gaps::FillJumps).unwrap();
        let started = Instant::now();
        let ms = Duration::from_millis;
        let mut sink = lock(&sink);
        sink.push_captured(&[1; 100], started + ms(100), Some(ms(7000)));
        sink.push_captured(&[1; 100], started + ms(800), Some(ms(7100)));
        assert_eq!(sink.holes, []);
        sink.push_captured(&[1; 100], started + ms(3_600_200), Some(ms(3_607_100)));
        let [(from, to)] = sink.holes[..] else {
            panic!("no hole for the time asleep")
        };
        assert_eq!(from, 200);
        assert!((to - from).abs_diff(3_599_900) < 100, "{}", to - from);
    }

    #[test]
    fn short_losses_of_the_microphone_do_not_add_up() {
        let dir = tempfile::tempdir().unwrap();
        let sink = Sink::create(&dir.path().join("mic.wav"), 1, 1000, Gaps::FillJumps).unwrap();
        let started = Instant::now();
        let ms = Duration::from_millis;
        let mut sink = lock(&sink);
        for second in 0..30 {
            let from = ms(second * 1000);
            sink.push_captured(&[1; 450], started + from + ms(450), Some(from));
            let held_up = started + from + ms(1020);
            sink.push_captured(&[1; 450], held_up, Some(from + ms(450)));
        }
        assert_eq!(sink.holes.len(), 29);
        assert_eq!(sink.frames, 29_900);
    }

    #[test]
    fn a_wrong_capture_time_never_puts_the_microphone_later_than_it_was_heard() {
        let dir = tempfile::tempdir().unwrap();
        let sink = Sink::create(&dir.path().join("mic.wav"), 1, 1000, Gaps::FillJumps).unwrap();
        let started = Instant::now();
        let ms = Duration::from_millis;
        let mut sink = lock(&sink);
        sink.push_captured(&[1; 100], started + ms(100), Some(ms(0)));
        sink.push_captured(&[1; 100], started + ms(210), Some(ms(9_000_000)));
        assert_eq!(sink.frames, 210);
    }

    #[test]
    fn a_microphone_that_stops_sending_is_lost_until_it_sends_again() {
        let dir = tempfile::tempdir().unwrap();
        let start = Instant::now();
        let at = |secs| start + Duration::from_secs(secs);
        let mic = Sink::create(&dir.path().join("mic.wav"), 1, 1000, Gaps::Ignore).unwrap();
        let mut mic = lock(&mic);
        assert_eq!(mic.lost(at(60)), None, "it has not sent anything yet");
        mic.push(&[1; 100], at(60));
        assert_eq!(mic.lost(at(62)), None);
        assert!(mic.lost(at(64)).is_some());
        mic.push(&[1; 100], at(65));
        assert_eq!(mic.lost(at(66)), None);
        mic.lost = Some("it was disconnected".into());
        assert_eq!(mic.lost(at(66)).as_deref(), Some("it was disconnected"));

        let system = Sink::create(&dir.path().join("system.wav"), 1, 1000, Gaps::Fill).unwrap();
        let mut system = lock(&system);
        system.push(&[1; 100], at(1));
        assert_eq!(system.lost(at(600)), None, "nothing is playing");
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn a_capture_that_ends_by_itself_is_lost_and_keeps_what_it_heard() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let ffmpeg = dir.path().join("ffmpeg");
        fs::write(&ffmpeg, "#!/bin/sh\nprintf '%2000s' ''\n").unwrap();
        fs::set_permissions(&ffmpeg, fs::Permissions::from_mode(0o755)).unwrap();
        let sound = Sound::start(&ffmpeg, Input::Microphone(None)).unwrap();
        let deadline = Instant::now() + Duration::from_secs(10);
        while sound.lost().is_none() && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(5));
        }
        let captured = sound.stop().unwrap();
        assert_eq!(captured.lost.as_deref(), Some("it was disconnected"));
        assert_eq!(fs::metadata(&captured.wav).unwrap().len(), 44 + 2000);
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn a_microphone_that_is_unplugged_is_not_replaced_by_the_speakers() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let ffmpeg = dir.path().join("ffmpeg");
        let listed = dir.path().join("listed");
        let heard = dir.path().join("heard");
        fs::write(
            &ffmpeg,
            format!(
                "#!/bin/sh\ncase \"$*\" in *-sources*) exec cat '{}';; esac\nexec tail -s 0.01 -c +1 -f '{}'\n",
                listed.display(),
                heard.display()
            ),
        )
        .unwrap();
        fs::set_permissions(&ffmpeg, fs::Permissions::from_mode(0o755)).unwrap();
        let plugged = "Auto-detected sources for pulse:\n  speakers.monitor [Monitor] (none)\n* usb-mic [USB] (none)\n";
        let unplugged = "Auto-detected sources for pulse:\n* speakers.monitor [Monitor] (none)\n";
        let other = "Auto-detected sources for pulse:\n* built-in [Built-in] (none)\n";
        let say = |samples: &[i16]| {
            let bytes: Vec<u8> = samples.iter().flat_map(|one| one.to_le_bytes()).collect();
            File::options()
                .append(true)
                .open(&heard)
                .unwrap()
                .write_all(&bytes)
                .unwrap();
        };
        let wait_until = |sound: &Sound, frames| {
            let deadline = Instant::now() + Duration::from_secs(10);
            while lock(&sound.sink).frames < frames && Instant::now() < deadline {
                std::thread::sleep(Duration::from_millis(5));
            }
        };
        let named = Some("usb-mic".to_owned());
        for (device, then) in [
            (None, unplugged),
            (named.clone(), unplugged),
            (named, other),
        ] {
            fs::write(&listed, plugged).unwrap();
            fs::write(&heard, "").unwrap();
            let sound = Sound::start(&ffmpeg, Input::Microphone(device.clone())).unwrap();
            say(&[7; 1000]);
            wait_until(&sound, 1000);
            sound.capture.as_ref().unwrap().check_microphone();
            assert_eq!(sound.lost(), None);
            fs::write(&listed, then).unwrap();
            say(&[9; 500]);
            wait_until(&sound, 1500);
            sound.capture.as_ref().unwrap().check_microphone();
            assert_eq!(sound.lost().as_deref(), Some("it was disconnected"));
            say(&[9; 500]);
            let captured = sound.stop().unwrap();
            let bytes = fs::read(&captured.wav).unwrap();
            assert_eq!(bytes.len(), 44 + 2000);
            assert_eq!(bytes[40..44], 2000u32.to_le_bytes());
            assert!(
                bytes[44..]
                    .as_chunks::<2>()
                    .0
                    .iter()
                    .all(|one| *one == [7, 0])
            );

            let refused = Sound::start(&ffmpeg, Input::Microphone(device)).err();
            assert!(refused.is_some());
        }
        fs::write(&listed, other).unwrap();
        let sound = Sound::start(&ffmpeg, Input::Microphone(None)).unwrap();
        sound.capture.as_ref().unwrap().check_microphone();
        assert_eq!(sound.lost(), None, "the default is another microphone now");
    }

    #[test]
    fn the_sink_notes_when_its_first_sample_was_heard() {
        let dir = tempfile::tempdir().unwrap();
        let wav = dir.path().join("mic.wav");
        let sink = Sink::create(&wav, 1, 1000, Gaps::Ignore).unwrap();
        let at = Instant::now() + Duration::from_secs(1);
        lock(&sink).push(&[], at);
        lock(&sink).push(&[1; 100], at);
        lock(&sink).push(&[2; 100], at + Duration::from_millis(100));
        let first = lock(&sink).finish().unwrap();
        assert_eq!(first, Some(at - Duration::from_millis(100)));
        assert_eq!(std::fs::metadata(&wav).unwrap().len(), 44 + 400);
    }

    #[test]
    fn gaps_are_found_in_the_sound_by_its_offset() {
        let ms = Duration::from_millis;
        let gaps = [
            Gap {
                start: ms(2000),
                length: ms(500),
            },
            Gap {
                start: ms(700),
                length: ms(100),
            },
        ];
        assert_eq!(
            gap_frames(&gaps, -0.25, 1000),
            vec![(950, 1050), (2250, 2750)]
        );
        assert_eq!(gap_frames(&gaps, 0.1, 1000), vec![(600, 700), (1900, 2400)]);
        assert_eq!(gap_frames(&[gaps[1]], 1.0, 1000), Vec::<(u64, u64)>::new());
    }

    #[test]
    fn the_sound_the_video_skipped_is_cut_out() {
        let dir = tempfile::tempdir().unwrap();
        let wav = dir.path().join("mic.wav");
        let mut writer =
            WavWriter::new(BufWriter::new(File::create(&wav).unwrap()), 2, 10).unwrap();
        let samples: Vec<i16> = (0..20).flat_map(|n| [n, -n]).collect();
        writer.write(&samples).unwrap();
        writer.finish().unwrap();
        let mut sound = Captured {
            wav: wav.clone(),
            first_sample: Instant::now(),
            channels: 2,
            sample_rate: 10,
            holes: Vec::new(),
            lost: None,
        };
        let gap = Gap {
            start: Duration::from_millis(500),
            length: Duration::from_millis(300),
        };
        sound.cut(&[gap], 0.0, dir.path()).unwrap();

        let bytes = fs::read(&sound.wav).unwrap();
        let kept: Vec<i16> = bytes[44..]
            .as_chunks::<2>()
            .0
            .iter()
            .map(|pair| i16::from_le_bytes(*pair))
            .collect();
        let expected: Vec<i16> = (0..5).chain(8..20).flat_map(|n| [n, -n]).collect();
        assert_eq!(kept, expected);
        assert_eq!(
            u32::from_le_bytes(bytes[40..44].try_into().unwrap()),
            (expected.len() * 2) as u32
        );
        assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 1);
        drop(sound);
        assert!(!wav.exists());
    }

    #[test]
    fn what_was_written_before_the_disk_filled_up_is_kept() {
        let dir = tempfile::tempdir().unwrap();
        let wav = dir.path().join("mic.wav");
        let sink = Sink::create(&wav, 2, 1000, Gaps::Ignore).unwrap();
        let mut sink = lock(&sink);
        let started = Instant::now();
        sink.push(&[7; 9000], started);
        let full = io::Error::from(io::ErrorKind::StorageFull);
        sink.stop_writing(&full, u64::MAX);
        sink.push(&[9; 9000], started);
        assert!(sink.finish().unwrap().is_some());
        assert_eq!(sink.lost.as_deref(), Some("the temporary folder is full"));
        let bytes = fs::read(&wav).unwrap();
        let kept = bytes.len() - 44;
        assert!(kept > 8000 && kept.is_multiple_of(4), "{kept}");
        assert!(bytes[44..].as_chunks::<2>().0.iter().all(|s| *s == [7, 0]));
        assert_eq!(bytes[40..44], (kept as u32).to_le_bytes());

        let empty = Sink::create(&dir.path().join("none.wav"), 2, 1000, Gaps::Ignore).unwrap();
        let mut empty = lock(&empty);
        empty.push(&[7; 10], started);
        empty.stop_writing(&full, u64::MAX);
        assert!(empty.finish().is_err());
    }

    #[test]
    fn sound_is_cut_in_the_save_folder_when_the_temporary_one_cannot_take_a_copy() {
        let (temp, folder) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        let wav = temp.path().join("mic.wav");
        let mut writer =
            WavWriter::new(BufWriter::new(File::create(&wav).unwrap()), 1, 10).unwrap();
        writer.write(&[3; 20]).unwrap();
        writer.finish().unwrap();
        fs::create_dir(temp.path().join("mic.cut.wav")).unwrap();
        let mut sound = Captured {
            wav: wav.clone(),
            first_sample: Instant::now(),
            channels: 1,
            sample_rate: 10,
            holes: Vec::new(),
            lost: None,
        };
        let gap = Gap {
            start: Duration::from_millis(500),
            length: Duration::from_millis(500),
        };
        sound.cut(&[gap], 0.0, folder.path()).unwrap();
        assert!(!wav.exists());
        assert_eq!(fs::metadata(&sound.wav).unwrap().len(), 44 + 30);
        drop(sound);
        assert_eq!(fs::read_dir(folder.path()).unwrap().count(), 0);
    }

    #[test]
    fn touching_and_overlapping_gaps_are_merged() {
        let ms = Duration::from_millis;
        let gap = |start, length| Gap {
            start: ms(start),
            length: ms(length),
        };
        let gaps = [gap(500, 100), gap(100, 100), gap(200, 100), gap(550, 200)];
        assert_eq!(gap_frames(&gaps, 0.0, 1000), vec![(100, 300), (500, 750)]);
    }

    #[test]
    fn several_gaps_are_cut_in_one_pass() {
        let dir = tempfile::tempdir().unwrap();
        let wav = dir.path().join("mic.wav");
        let mut writer =
            WavWriter::new(BufWriter::new(File::create(&wav).unwrap()), 1, 100).unwrap();
        let samples: Vec<i16> = (0..300).collect();
        writer.write(&samples).unwrap();
        writer.finish().unwrap();
        let mut sound = Captured {
            wav: wav.clone(),
            first_sample: Instant::now(),
            channels: 1,
            sample_rate: 100,
            holes: Vec::new(),
            lost: None,
        };
        let ms = Duration::from_millis;
        let gap = |start, length| Gap {
            start: ms(start),
            length: ms(length),
        };
        let gaps = [
            gap(200, 100),
            gap(100, 100),
            gap(0, 50),
            gap(1000, 10),
            gap(2500, 1500),
        ];
        sound.cut(&gaps, 0.0, dir.path()).unwrap();

        let bytes = fs::read(&sound.wav).unwrap();
        let kept: Vec<i16> = bytes[44..]
            .as_chunks::<2>()
            .0
            .iter()
            .map(|pair| i16::from_le_bytes(*pair))
            .collect();
        let expected: Vec<i16> = (5..10).chain(30..100).chain(101..250).collect();
        assert_eq!(kept, expected);
        assert_eq!(
            u32::from_le_bytes(bytes[40..44].try_into().unwrap()),
            (expected.len() * 2) as u32
        );
        assert_eq!(
            u32::from_le_bytes(bytes[4..8].try_into().unwrap()),
            36 + (expected.len() * 2) as u32
        );
    }

    #[test]
    fn pulse_sources_are_listed_without_monitors() {
        let text = "Auto-detected sources for pulse:\n\
                    \x20 alsa_output.pci-0000_00_1f.3.analog-stereo.monitor [Monitor of Built-in Audio Analog Stereo]\n\
                    * alsa_input.pci-0000_00_1f.3.analog-stereo [Built-in Audio Analog Stereo]\n\
                    \x20 alsa_input.usb-Blue_Yeti-00.analog-stereo [Yeti Stereo Microphone]\n\
                    \x20 bare_source\n";
        assert_eq!(
            parse_pulse_sources(text),
            vec![
                MicrophoneInfo {
                    id: "alsa_input.pci-0000_00_1f.3.analog-stereo".into(),
                    name: "Built-in Audio Analog Stereo".into(),
                    is_default: true,
                },
                MicrophoneInfo {
                    id: "alsa_input.usb-Blue_Yeti-00.analog-stereo".into(),
                    name: "Yeti Stereo Microphone".into(),
                    is_default: false,
                },
                MicrophoneInfo {
                    id: "bare_source".into(),
                    name: "bare_source".into(),
                    is_default: false,
                },
            ]
        );
        assert_eq!(parse_pulse_sources(""), Vec::new());
    }

    #[test]
    fn the_media_types_ffmpeg_8_lists_are_not_part_of_a_microphone_s_name() {
        let text = "Auto-detected sources for pulse:\n\
                    \x20 out.monitor [Monitor of Speakers] (none)\n\
                    * testmic [TestMic] (none)\n\
                    \x20 yeti [Yeti [USB] (2)] (audio, video)\n\
                    \x20 older [Yeti (2)]\n\
                    \x20 odd [Yeti [USB] (2)]\n";
        let names: Vec<String> = parse_pulse_sources(text)
            .into_iter()
            .map(|microphone| microphone.name)
            .collect();
        assert_eq!(
            names,
            ["TestMic", "Yeti [USB] (2)", "Yeti (2)", "Yeti [USB] (2)"]
        );
    }

    #[cfg(any(target_os = "macos", target_os = "windows"))]
    #[test]
    fn a_microphone_that_cannot_be_named_is_left_out() {
        struct Gone;
        impl std::fmt::Display for Gone {
            fn fmt(&self, _: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                Err(std::fmt::Error)
            }
        }
        assert_eq!(platform::label(&Gone), None);
        assert_eq!(platform::label(&"Mic"), Some("Mic".into()));
    }

    #[cfg(any(target_os = "macos", target_os = "windows"))]
    #[test]
    fn a_microphone_goes_on_when_another_becomes_the_default() {
        use cpal::{Error, ErrorKind};
        let new_default = Error::new(ErrorKind::StreamInvalidated);
        assert!(platform::goes_on(&new_default, true));
        assert!(!platform::goes_on(&new_default, false));
        let reset = Error::with_message(ErrorKind::StreamInvalidated, "resources invalidated");
        assert!(!platform::goes_on(&reset, true));
        let unplugged = Error::new(ErrorKind::DeviceNotAvailable);
        assert!(!platform::goes_on(&unplugged, true));
        assert!(platform::goes_on(&Error::new(ErrorKind::Xrun), true));
    }

    #[test]
    fn a_failure_to_list_is_never_a_microphone() {
        let text = "Auto-detected sources for pulse:\nCannot list sources: Connection refused\n";
        assert_eq!(parse_pulse_sources(text), Vec::new());
        assert_eq!(pulse_failure(text), Some("Connection refused"));
        assert_eq!(pulse_failure("* mic [Mic]"), None);

        let failed = listing(Err("Connection refused".into()), true);
        assert!(failed.microphones.is_empty());
        assert_eq!(
            failed.note.unwrap(),
            "No microphones found. Your sound server is not running."
        );
        assert!(listing(Err("busy".into()), false).note.is_some());
        assert!(listing(Ok(Vec::new()), true).note.is_some());
        let mic = MicrophoneInfo {
            id: "mic".into(),
            name: "Mic".into(),
            is_default: true,
        };
        assert_eq!(listing(Ok(vec![mic]), true).note, None);
    }

    #[test]
    fn pulse_is_read_as_raw_samples_on_stdout() {
        let args = |input: Input| {
            let (source, channels) = pulse_source(&input);
            pulse_capture_args(source, channels)
                .into_iter()
                .map(|arg| arg.into_string().unwrap())
                .collect::<Vec<_>>()
                .join(" ")
        };
        let microphone = |device: Option<&str>| Input::Microphone(device.map(str::to_owned));
        assert_eq!(
            args(microphone(Some("alsa_input.usb"))),
            "-hide_banner -loglevel error -nostdin -f pulse -sample_rate 48000 -channels 1 \
             -fragment_size 1920 -i alsa_input.usb -f s16le pipe:1"
        );
        assert!(args(microphone(None)).contains("-i default -f s16le"));
        assert!(args(microphone(Some(""))).contains("-i default -f s16le"));
        assert_eq!(
            args(Input::System),
            "-hide_banner -loglevel error -nostdin -f pulse -sample_rate 48000 -channels 2 \
             -fragment_size 3840 -i @DEFAULT_MONITOR@ -f s16le pipe:1"
        );
    }

    #[test]
    fn system_sound_is_offered_on_windows_linux_and_macos_13() {
        let expected = cfg!(any(
            target_os = "linux",
            target_os = "windows",
            target_os = "macos"
        ));
        assert_eq!(system_available(), expected);
        assert_eq!(recording_system_audio(), expected);
    }

    #[test]
    fn each_input_says_what_it_is_and_names_its_wav() {
        let microphone = Input::Microphone(Some("Mic".into()));
        assert_eq!(microphone.what(), "the microphone");
        assert_eq!(Input::System.what(), "the system sound");
        assert_ne!(microphone.gaps(), Gaps::Fill);
        assert_eq!(Input::System.gaps(), Gaps::Fill);
        let wav = scratch_wav(Input::System.tag());
        let name = wav.file_name().unwrap().to_string_lossy().into_owned();
        assert!(name.starts_with("grab-it-system-"), "{name}");
        assert!(name.ends_with(".wav"), "{name}");
    }

    #[test]
    fn a_late_chunk_of_system_sound_is_preceded_by_silence() {
        let first = Instant::now() + Duration::from_secs(1);
        let ms = Duration::from_millis;
        let dir = tempfile::tempdir().unwrap();
        let record = |name: &str, chunks: &[(i16, Duration)], gaps: &[Gap]| {
            let wav = dir.path().join(name);
            let sink = Sink::create(&wav, 2, 1000, Gaps::Fill).unwrap();
            for &(value, at) in chunks {
                lock(&sink).push(&[value; 200], first + at);
            }
            let mut sink = lock(&sink);
            assert_eq!(sink.finish().unwrap(), Some(first));
            assert_eq!(
                fs::metadata(&wav).unwrap().len(),
                44 + 400 * chunks.len() as u64
            );
            let mut sound = Captured {
                wav: wav.clone(),
                first_sample: first,
                channels: 2,
                sample_rate: 1000,
                holes: std::mem::take(&mut sink.holes),
                lost: None,
            };
            sound.cut(gaps, 0.0, dir.path()).unwrap();
            let bytes = fs::read(&sound.wav).unwrap();
            bytes[44..]
                .as_chunks::<2>()
                .0
                .iter()
                .map(|pair| i16::from_le_bytes(*pair))
                .collect::<Vec<i16>>()
        };
        let samples = record("system.wav", &[(1, ms(100)), (2, ms(700))], &[]);
        assert_eq!(samples.len(), (100 + 500 + 100) * 2);
        assert!(samples[..200].iter().all(|&s| s == 1));
        assert!(samples[200..1200].iter().all(|&s| s == 0));
        assert!(samples[1200..].iter().all(|&s| s == 2));

        let hour = Duration::from_secs(3600);
        let slept = Gap {
            start: ms(500),
            length: hour - ms(1000),
        };
        let samples = record("slept.wav", &[(1, ms(100)), (2, hour + ms(100))], &[slept]);
        assert_eq!(samples.len(), (100 + 900 + 100) * 2);
        assert!(samples[..200].iter().all(|&s| s == 1));
        assert!(samples[200..2000].iter().all(|&s| s == 0));
        assert!(samples[2000..].iter().all(|&s| s == 2));

        let wav = dir.path().join("mic.wav");
        let sink = Sink::create(&wav, 2, 1000, Gaps::Ignore).unwrap();
        lock(&sink).push(&[1; 200], first + ms(100));
        lock(&sink).push(&[2; 200], first + ms(700));
        lock(&sink).finish().unwrap();
        assert_eq!(fs::metadata(&wav).unwrap().len(), 44 + 800);
    }

    fn holes_in_system_sound(chunks: impl IntoIterator<Item = u64>) -> Vec<(u64, u64)> {
        let dir = tempfile::tempdir().unwrap();
        let sink = Sink::create(&dir.path().join("system.wav"), 1, 1000, Gaps::Fill).unwrap();
        let mut sink = lock(&sink);
        let started = Instant::now();
        for at in chunks {
            sink.push(&[1; 20], started + Duration::from_millis(at));
        }
        sink.finish().unwrap();
        std::mem::take(&mut sink.holes)
    }

    #[test]
    fn system_sound_that_is_held_up_and_then_catches_up_is_not_moved() {
        let steady = |from: u64, to: u64| (from..=to).step_by(20);
        let held_up = (0..25).map(|_| 1500);
        let all = steady(20, 1000).chain(held_up).chain(steady(1520, 5000));
        assert_eq!(holes_in_system_sound(all), []);

        let slowly = (0..49).map(|n| 1500 + n * 10);
        let all = steady(20, 1000).chain(slowly).chain(steady(2000, 5000));
        assert_eq!(holes_in_system_sound(all), []);

        let held_up_twice = [1400, 1400, 1400, 1700]
            .into_iter()
            .chain((0..31).map(|_| 1710));
        let all = steady(20, 1000)
            .chain(held_up_twice)
            .chain(steady(1720, 5000));
        assert_eq!(holes_in_system_sound(all), []);
    }

    #[test]
    fn stretches_in_which_nothing_played_are_filled_where_they_were() {
        let steady = |from: u64, to: u64| (from..=to).step_by(20);
        let all = steady(20, 1000)
            .chain(steady(1520, 1800))
            .chain(steady(2120, 5000));
        assert_eq!(holes_in_system_sound(all), [(1000, 1500), (1800, 2100)]);

        let to_the_end = steady(20, 1000).chain(steady(1520, 1600));
        assert_eq!(holes_in_system_sound(to_the_end), [(1000, 1500)]);
    }

    #[test]
    fn screen_capture_kit_planes_are_interleaved_as_16_bit_stereo() {
        let left: &[f32] = &[0.0, 0.5, -1.0];
        let right: &[f32] = &[1.0, -0.5, 2.0];
        assert_eq!(
            interleave_planes(&[(left, 1), (right, 1)], 2),
            vec![0, 32767, 16383, -16383, -32767, 32767]
        );
        let both: &[f32] = &[0.0, 1.0, 0.5, -0.5];
        assert_eq!(
            interleave_planes(&[(both, 2)], 2),
            vec![0, 32767, 16383, -16383]
        );
        assert_eq!(
            interleave_planes(&[(&left[..2], 1)], 2),
            vec![0, 0, 16383, 16383]
        );
        assert_eq!(
            interleave_planes(&[(left, 1), (&right[..1], 1)], 2),
            vec![0, 32767]
        );
        assert_eq!(interleave_planes(&[], 2), Vec::<i16>::new());
    }

    #[test]
    fn every_speaker_but_the_subwoofer_is_heard_in_stereo() {
        let only = |channels: usize, speaker: usize| {
            let mut frame = vec![0; channels];
            frame[speaker] = 10_000;
            surround_to_stereo(&frame, channels)
        };
        for channels in [6, 8] {
            assert_eq!(only(channels, 0), [10_000, 0]);
            assert_eq!(only(channels, 1), [0, 10_000]);
            assert_eq!(only(channels, 2), [7071, 7071], "voices");
            assert_eq!(only(channels, 3), [0, 0]);
            for speaker in 4..channels {
                let left = speaker % 2 == 0;
                let heard = if left { [7071, 0] } else { [0, 7071] };
                assert_eq!(only(channels, speaker), heard);
            }
        }
        assert_eq!(
            surround_to_stereo(&[i16::MAX; 12], 6),
            [i16::MAX; 4],
            "too loud is clipped, not wrapped"
        );
    }

    #[test]
    fn microphones_serialize_for_the_frontend() {
        assert_eq!(
            serde_json::to_value(MicrophoneInfo {
                id: "mic".into(),
                name: "Mic".into(),
                is_default: true,
            })
            .unwrap(),
            serde_json::json!({ "id": "mic", "name": "Mic", "isDefault": true })
        );
    }
}
