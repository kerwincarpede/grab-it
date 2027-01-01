use std::{
    fs::File,
    io::{self, BufWriter, Read},
    path::Path,
    process::ChildStdout,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc::{Receiver, RecvTimeoutError, SyncSender, TrySendError, channel, sync_channel},
    },
    thread,
    time::{Duration, Instant},
};

use image::RgbaImage;
use rayon::{ThreadPool, ThreadPoolBuilder};

use crate::{
    ffmpeg::Video,
    gif_writer::GifWriter,
    pixel_format::{ColorOrder, FrameConverter, PixelFormat},
};

const FRAMES_AHEAD: usize = 2;
const MAX_CREW: usize = 6;
const DECODE_STALL_TIMEOUT: Duration = Duration::from_secs(300);
const CANCEL_POLL: Duration = Duration::from_millis(50);
const QUEUE_POLL: Duration = Duration::from_millis(1);
const CANCELLED: &str = "Export cancelled";

pub fn crew_size(cores: usize) -> usize {
    (cores / 2).clamp(1, MAX_CREW)
}

pub fn crew() -> Result<ThreadPool, String> {
    let cores = thread::available_parallelism().map_or(1, usize::from);
    ThreadPoolBuilder::new()
        .num_threads(crew_size(cores))
        .thread_name(|index| format!("export-{index}"))
        .build()
        .map_err(|err| format!("could not start the export's threads: {err}"))
}

pub fn read_frames(
    mut stdout: ChildStdout,
    frame_bytes: usize,
    cancelled: &AtomicBool,
    mut frame: impl FnMut(&[u8], u64) -> Result<(), String>,
) -> Result<u64, String> {
    let (filled, frames) = sync_channel::<io::Result<Vec<u8>>>(FRAMES_AHEAD);
    let (spent, spare) = channel::<Vec<u8>>();
    thread::spawn(move || {
        loop {
            let mut buffer = spare.try_recv().unwrap_or_else(|_| vec![0; frame_bytes]);
            let read = match stdout.read_exact(&mut buffer) {
                Ok(()) => Ok(buffer),
                Err(err) if err.kind() == io::ErrorKind::UnexpectedEof => return,
                Err(err) => Err(err),
            };
            let failed = read.is_err();
            if filled.send(read).is_err() || failed {
                return;
            }
        }
    });
    let mut done = 0;
    while let Some(read) = next_frame(&frames, cancelled)? {
        let buffer = read.map_err(|err| format!("could not read the frames: {err}"))?;
        frame(&buffer, done)?;
        let _ = spent.send(buffer);
        done += 1;
    }
    Ok(done)
}

fn next_frame<T>(frames: &Receiver<T>, cancelled: &AtomicBool) -> Result<Option<T>, String> {
    let deadline = Instant::now() + DECODE_STALL_TIMEOUT;
    loop {
        match frames.recv_timeout(CANCEL_POLL) {
            Ok(frame) => return Ok(Some(frame)),
            Err(RecvTimeoutError::Disconnected) => return Ok(None),
            Err(RecvTimeoutError::Timeout) if cancelled.load(Ordering::Relaxed) => {
                return Err(CANCELLED.to_owned());
            }
            Err(RecvTimeoutError::Timeout) if Instant::now() >= deadline => {
                return Err("ffmpeg stopped sending frames".to_owned());
            }
            Err(RecvTimeoutError::Timeout) => {}
        }
    }
}

pub enum Output {
    Video {
        video: Video,
        converter: Box<FrameConverter>,
        converted: Vec<u8>,
    },
    Gif {
        writer: Box<GifWriter<BufWriter<File>>>,
        shown: Duration,
    },
}

impl Output {
    pub fn video(video: Video, size: (u32, u32), format: PixelFormat) -> Self {
        Self::Video {
            video,
            converter: Box::new(FrameConverter::new(size, size, format)),
            converted: Vec::new(),
        }
    }

    pub fn gif(path: &Path, fps: u32) -> Result<Self, String> {
        let file = File::create(path).map_err(|err| format!("could not create the file: {err}"))?;
        Ok(Self::Gif {
            writer: Box::new(GifWriter::for_video(BufWriter::new(file))),
            shown: Duration::from_secs(1) / fps.max(1),
        })
    }

    fn write(&mut self, frame: RgbaImage) -> Result<Option<RgbaImage>, String> {
        match self {
            Self::Video {
                video,
                converter,
                converted,
            } => {
                converter.convert_pixels(&frame, ColorOrder::Rgba, converted);
                video.write_raw(converted).map_err(|err| err.to_string())?;
                Ok(Some(frame))
            }
            Self::Gif { writer, shown } => {
                writer.write(frame, *shown)?;
                Ok(None)
            }
        }
    }

    fn finish(self, cancelled: impl Fn() -> bool) -> Result<(), String> {
        match self {
            Self::Video { video, .. } => video
                .finish_cancellable(cancelled)
                .map_err(|err| err.to_string()),
            Self::Gif { writer, .. } => writer.finish(),
        }
    }
}

pub struct FrameWriter<'a> {
    size: (u32, u32),
    cancelled: &'a AtomicBool,
    aborter: Option<Arc<AtomicBool>>,
    frames: Option<SyncSender<RgbaImage>>,
    spare: Receiver<RgbaImage>,
    writing: Option<thread::JoinHandle<(Output, Result<(), String>)>>,
}

impl<'a> FrameWriter<'a> {
    pub fn new(mut output: Output, size: (u32, u32), cancelled: &'a AtomicBool) -> Self {
        let aborter = match &output {
            Output::Video { video, .. } => Some(video.aborter()),
            Output::Gif { .. } => None,
        };
        let (frames, queued) = sync_channel::<RgbaImage>(FRAMES_AHEAD);
        let (spent, spare) = channel();
        let writing = thread::spawn(move || {
            for frame in queued {
                match output.write(frame) {
                    Ok(Some(frame)) => {
                        let _ = spent.send(frame);
                    }
                    Ok(None) => {}
                    Err(err) => return (output, Err(err)),
                }
            }
            (output, Ok(()))
        });
        Self {
            size,
            cancelled,
            aborter,
            frames: Some(frames),
            spare,
            writing: Some(writing),
        }
    }

    pub fn canvas(&self) -> RgbaImage {
        let (width, height) = self.size;
        self.spare
            .try_recv()
            .unwrap_or_else(|_| RgbaImage::new(width, height))
    }

    pub fn write(&mut self, frame: RgbaImage) -> Result<(), String> {
        let mut waiting = frame;
        while let Some(frames) = &self.frames {
            match frames.try_send(waiting) {
                Ok(()) => return Ok(()),
                Err(TrySendError::Disconnected(_)) => break,
                Err(TrySendError::Full(_)) if self.cancelled.load(Ordering::Relaxed) => {
                    return Err(CANCELLED.to_owned());
                }
                Err(TrySendError::Full(frame)) => {
                    waiting = frame;
                    thread::sleep(QUEUE_POLL);
                }
            }
        }
        match self.stop() {
            Some((_, Err(err))) => Err(err),
            _ => Err("the video stopped".to_owned()),
        }
    }

    pub fn finish(mut self, cancelled: impl Fn() -> bool) -> Result<(), String> {
        let (output, written) = self.stop().ok_or("the video stopped")?;
        written?;
        output.finish(cancelled)
    }

    fn stop(&mut self) -> Option<(Output, Result<(), String>)> {
        drop(self.frames.take());
        let writing = self.writing.take()?;
        while !writing.is_finished() {
            if self.cancelled.load(Ordering::Relaxed)
                && let Some(aborter) = &self.aborter
            {
                aborter.store(true, Ordering::SeqCst);
            }
            thread::sleep(QUEUE_POLL);
        }
        writing.join().ok()
    }
}

impl Drop for FrameWriter<'_> {
    fn drop(&mut self) {
        self.stop();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_export_leaves_at_least_half_the_cores_free() {
        assert_eq!([1, 2, 3, 8, 64].map(crew_size), [1, 1, 1, 4, 6]);
    }

    #[cfg(unix)]
    fn printing(script: &str) -> std::process::Child {
        std::process::Command::new("sh")
            .args(["-c", script])
            .stdout(std::process::Stdio::piped())
            .spawn()
            .unwrap()
    }

    #[cfg(unix)]
    #[test]
    fn frames_are_read_whole_and_in_order() {
        let mut child = printing("printf aabbccddeef");
        let mut seen = Vec::new();
        let going = AtomicBool::new(false);
        let done = read_frames(child.stdout.take().unwrap(), 2, &going, |frame, index| {
            seen.push((index, String::from_utf8(frame.to_vec()).unwrap()));
            Ok(())
        });
        child.wait().unwrap();
        assert_eq!(done, Ok(5));
        let expected = ["aa", "bb", "cc", "dd", "ee"];
        assert!(
            seen.iter()
                .enumerate()
                .all(|(at, (index, text))| *index == at as u64 && text == expected[at])
        );
        assert_eq!(seen.len(), 5);
    }

    #[cfg(unix)]
    #[test]
    fn a_refused_frame_stops_the_reading() {
        let mut child = printing("yes");
        let mut seen = 0;
        let going = AtomicBool::new(false);
        let done = read_frames(child.stdout.take().unwrap(), 4096, &going, |_, index| {
            seen += 1;
            if index == 3 {
                Err("enough".to_owned())
            } else {
                Ok(())
            }
        });
        child.wait().unwrap();
        assert_eq!(done, Err("enough".to_owned()));
        assert_eq!(seen, 4);
    }
}
