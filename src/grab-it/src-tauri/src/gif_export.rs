use std::{
    cell::RefCell,
    ffi::OsString,
    io::{BufRead, BufReader},
    path::{Path, PathBuf},
    process::Stdio,
    sync::atomic::{AtomicU64, Ordering},
    thread,
};

use crate::{
    ffmpeg::{self, Limit, VideoSpec},
    pixel_format::PixelFormat,
};

pub const GIF_FPS: u32 = 10;
pub const MAX_GIF_MS: u64 = 60_000;

pub fn palette_path() -> PathBuf {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    std::env::temp_dir().join(format!(
        "grab-it-palette-{}-{}.png",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ))
}

fn args_of(args: &[&str]) -> Vec<OsString> {
    args.iter().map(OsString::from).collect()
}

pub fn frames_args(spec: &VideoSpec, frames: &Path, palette: &Path) -> Vec<OsString> {
    let size = format!("{}x{}", spec.input.0, spec.input.1);
    let fps = spec.fps.to_string();
    let mut args = args_of(&[
        "-hide_banner",
        "-loglevel",
        "error",
        "-y",
        "-f",
        "rawvideo",
        "-pix_fmt",
        PixelFormat::Rgba.ffmpeg_name(),
        "-s",
        &size,
        "-framerate",
        &fps,
        "-i",
        "pipe:0",
        "-filter_complex",
        "[0:v]format=rgb24,split[shown][counted];[counted]palettegen[palette]",
        "-map",
        "[shown]",
        "-c:v",
        "ffv1",
        "-pix_fmt",
        "bgr0",
        "-f",
        "matroska",
    ]);
    args.push(frames.as_os_str().to_owned());
    args.extend(args_of(&[
        "-map",
        "[palette]",
        "-frames:v",
        "1",
        "-update",
        "1",
    ]));
    args.push(palette.as_os_str().to_owned());
    args
}

pub fn gif_args(frames: &Path, palette: &Path, output: &Path) -> Vec<OsString> {
    let mut args = args_of(&["-hide_banner", "-loglevel", "error", "-y", "-i"]);
    args.push(frames.as_os_str().to_owned());
    args.push("-i".into());
    args.push(palette.as_os_str().to_owned());
    args.extend(args_of(&[
        "-lavfi",
        "[0:v][1:v]paletteuse=dither=bayer:bayer_scale=4:diff_mode=rectangle",
        "-loop",
        "0",
        "-progress",
        "pipe:1",
        "-nostats",
    ]));
    args.push(output.as_os_str().to_owned());
    args
}

fn frame_of(line: &str) -> Option<u64> {
    line.trim().strip_prefix("frame=")?.trim().parse().ok()
}

pub fn write_gif(
    ffmpeg_path: &Path,
    frames: &Path,
    palette: &Path,
    output: &Path,
    cancelled: impl Fn() -> bool,
    progress: impl FnMut(u64),
) -> Result<(), String> {
    let mut child = ffmpeg::command(ffmpeg_path)
        .args(gif_args(frames, palette, output))
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|err| format!("could not start ffmpeg: {err}"))?;
    let stdout = child.stdout.take();
    let said = ffmpeg::text_of(child.stderr.take());
    let written = AtomicU64::new(0);
    let progress = RefCell::new(progress);
    let limit = Limit::Stalled;
    let status = thread::scope(|scope| {
        scope.spawn(|| {
            let lines = stdout.map(|stdout| BufReader::new(stdout).lines());
            for line in lines.into_iter().flatten().map_while(Result::ok) {
                if let Some(frame) = frame_of(&line) {
                    written.store(frame, Ordering::Relaxed);
                }
            }
        });
        limit.wait(&mut child, output, || {
            progress.borrow_mut()(written.load(Ordering::Relaxed));
            cancelled()
        })
    });
    let said = said.join().unwrap_or_default();
    match status {
        Some(status) if status.success() => Ok(()),
        Some(_) => Err(ffmpeg::last_line(&said).unwrap_or("it stopped").to_owned()),
        None => Err(limit.exceeded()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn text(args: Vec<OsString>) -> String {
        args.iter()
            .map(|arg| arg.to_string_lossy())
            .collect::<Vec<_>>()
            .join(" ")
    }

    #[test]
    fn frames_are_kept_whole_beside_one_palette_for_them_all() {
        let spec = VideoSpec {
            input: (640, 360),
            input_format: PixelFormat::Rgba,
            output: (640, 360),
            fps: GIF_FPS,
            bits_per_pixel: 0.1,
        };
        let args = text(frames_args(&spec, Path::new("a.mkv"), Path::new("a.png")));
        assert!(args.contains("-pix_fmt rgba -s 640x360 -framerate 10 -i pipe:0"));
        assert!(args.contains("-map [shown] -c:v ffv1 -pix_fmt bgr0 -f matroska a.mkv"));
        assert!(args.ends_with("-map [palette] -frames:v 1 -update 1 a.png"));
        let args = text(gif_args(
            Path::new("a.mkv"),
            Path::new("a.png"),
            Path::new("a.gif"),
        ));
        assert!(args.contains("-i a.mkv -i a.png -lavfi [0:v][1:v]paletteuse"));
        assert!(args.ends_with("-loop 0 -progress pipe:1 -nostats a.gif"));
    }

    #[test]
    fn progress_is_read_from_the_frame_lines() {
        assert_eq!(frame_of("frame=42"), Some(42));
        assert_eq!(frame_of("frame=  7\r"), Some(7));
        assert_eq!(frame_of("fps=12.5"), None);
        assert_eq!(frame_of("progress=end"), None);
    }
}
