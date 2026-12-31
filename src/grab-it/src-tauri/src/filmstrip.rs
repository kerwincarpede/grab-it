use std::ffi::OsString;
use std::io::{Cursor, Read};
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::{Mutex, PoisonError};
use std::time::Duration;

use image::codecs::jpeg::JpegEncoder;
use image::{GenericImage, RgbImage};
use tauri::{Manager, State};

use crate::ffmpeg;
use crate::recording_editor::RecordingEditorState;
use crate::rt::{AppHandle, WebviewWindow};
use crate::waveform::MediaCache;

const TILE_HEIGHT: u32 = 96;
const TILE_WIDTHS: std::ops::RangeInclusive<u32> = 32..=288;
const MS_PER_TILE: u64 = 3_000;
const MAX_TILES: u64 = 24;
const JPEG_QUALITY: u8 = 72;
const FRAME_TIMEOUT: Duration = Duration::from_secs(10);
const FILMSTRIPS_DIR: &str = "filmstrips";
const CACHE_MAGIC: &[u8; 8] = b"GIFILM01";

fn tile_count(duration_ms: u64) -> u64 {
    duration_ms.div_ceil(MS_PER_TILE).clamp(1, MAX_TILES)
}

fn tile_width((width, height): (u32, u32)) -> u32 {
    let wide = u64::from(width) * u64::from(TILE_HEIGHT) / u64::from(height.max(1));
    u32::try_from(wide)
        .unwrap_or(u32::MAX)
        .clamp(*TILE_WIDTHS.start(), *TILE_WIDTHS.end())
}

fn frame_args(video: &Path, at_ms: u64, width: u32) -> Vec<OsString> {
    let mut args: Vec<OsString> = [
        "-hide_banner",
        "-nostats",
        "-loglevel",
        "error",
        "-threads",
        "1",
        "-skip_frame",
        "nokey",
        "-noaccurate_seek",
        "-ss",
        &format!("{:.3}", at_ms as f64 / 1000.0),
        "-i",
    ]
    .into_iter()
    .map(OsString::from)
    .collect();
    args.push(video.as_os_str().to_owned());
    for arg in [
        "-map",
        "0:v:0",
        "-an",
        "-frames:v",
        "1",
        "-vf",
        &format!("setpts=PTS-STARTPTS,scale={width}:{TILE_HEIGHT}"),
        "-f",
        "rawvideo",
        "-pix_fmt",
        "rgb24",
        "pipe:1",
    ] {
        args.push(arg.into());
    }
    args
}

fn frame_at(ffmpeg_path: &Path, video: &Path, at_ms: u64, width: u32) -> Option<RgbImage> {
    let mut child = ffmpeg::command(ffmpeg_path)
        .args(frame_args(video, at_ms, width))
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .ok()?;
    let mut stdout = child.stdout.take()?;
    let reader = std::thread::spawn(move || {
        let mut bytes = Vec::new();
        stdout.read_to_end(&mut bytes).map(|_| bytes)
    });
    ffmpeg::wait_for(&mut child, FRAME_TIMEOUT);
    let bytes = reader.join().ok()?.ok()?;
    RgbImage::from_raw(width, TILE_HEIGHT, bytes)
}

fn strip_of(
    count: u64,
    width: u32,
    duration_ms: u64,
    mut frame: impl FnMut(u64) -> Option<RgbImage>,
) -> Result<Vec<u8>, String> {
    let mut strip = RgbImage::new(width * count as u32, TILE_HEIGHT);
    let mut last: Option<RgbImage> = None;
    for index in 0..count {
        let at_ms = duration_ms * (index * 2 + 1) / (count * 2);
        if let Some(found) = frame(at_ms) {
            last = Some(found);
        }
        let Some(tile) = &last else {
            return Err("could not read the recording's pictures".to_owned());
        };
        strip
            .copy_from(tile, width * index as u32, 0)
            .map_err(|err| err.to_string())?;
    }
    let mut bytes = Cursor::new((count as u32).to_le_bytes().to_vec());
    bytes.set_position(4);
    JpegEncoder::new_with_quality(&mut bytes, JPEG_QUALITY)
        .encode_image(&strip)
        .map_err(|err| err.to_string())?;
    Ok(bytes.into_inner())
}

fn make_filmstrip(ffmpeg_path: &Path, video: &Path) -> Result<Vec<u8>, String> {
    let probe = ffmpeg::probe_file(ffmpeg_path, video);
    let (Some(duration_ms), Some(size)) = (probe.duration_ms, probe.size) else {
        return Err("could not read the recording's pictures".to_owned());
    };
    let width = tile_width(size);
    strip_of(tile_count(duration_ms), width, duration_ms, |at_ms| {
        frame_at(ffmpeg_path, video, at_ms, width)
    })
}

fn filmstrip(
    cache: Option<PathBuf>,
    video: &Path,
    make: impl FnOnce() -> Result<Vec<u8>, String>,
) -> Result<Vec<u8>, String> {
    static ONE_AT_A_TIME: Mutex<()> = Mutex::new(());
    let _turn = ONE_AT_A_TIME.lock().unwrap_or_else(PoisonError::into_inner);
    let entry = cache.and_then(|dir| {
        let cache = MediaCache::new(dir, CACHE_MAGIC, "film");
        let entry = cache.entry(video, 0)?;
        Some((cache, entry))
    });
    if let Some(strip) = entry.as_ref().and_then(|(cache, entry)| cache.load(entry)) {
        return Ok(strip);
    }
    let strip = make()?;
    if let Some((cache, entry)) = &entry {
        cache.store(entry, &strip);
    }
    Ok(strip)
}

#[tauri::command]
pub async fn recording_filmstrip(
    file_name: String,
    window: WebviewWindow,
    app: AppHandle,
    state: State<'_, RecordingEditorState>,
) -> Result<tauri::ipc::Response, String> {
    let video = state.source_for(window.label(), &file_name)?;
    let Some(ready) = ffmpeg::ready(&app) else {
        ffmpeg::prepare_in_background(&app);
        return Err("ffmpeg is not ready yet; see Settings → Recording, then try again".to_owned());
    };
    let cache = app
        .path()
        .app_cache_dir()
        .ok()
        .map(|dir| dir.join(FILMSTRIPS_DIR));
    tauri::async_runtime::spawn_blocking(move || {
        filmstrip(cache, &video, || make_filmstrip(&ready.path, &video))
            .map(tauri::ipc::Response::new)
    })
    .await
    .map_err(|err| format!("could not read the recording's pictures: {err}"))?
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn longer_recordings_get_more_tiles_up_to_a_limit() {
        for (duration_ms, count) in [
            (0, 1),
            (900, 1),
            (3_001, 2),
            (32_000, 11),
            (72_000, 24),
            (3_600_000, 24),
        ] {
            assert_eq!(tile_count(duration_ms), count, "{duration_ms}");
        }
    }

    #[test]
    fn tiles_keep_the_recordings_shape_within_reason() {
        assert_eq!(tile_width((1920, 1080)), 170);
        assert_eq!(tile_width((800, 1000)), 76);
        assert_eq!(tile_width((7680, 1080)), 288);
        assert_eq!(tile_width((10, 4000)), 32);
        assert_eq!(tile_width((10, 0)), 288);
    }

    #[test]
    fn only_a_keyframe_near_the_moment_is_decoded() {
        let args: Vec<String> = frame_args(Path::new("/r/a.mp4"), 1500, 170)
            .iter()
            .map(|arg| arg.to_string_lossy().into_owned())
            .collect();
        let line = args.join(" ");
        assert!(line.contains("-skip_frame nokey -noaccurate_seek -ss 1.500 -i /r/a.mp4"));
        assert!(line.contains("-frames:v 1 -vf setpts=PTS-STARTPTS,scale=170:96"));
    }

    #[test]
    fn a_strip_holds_its_count_and_repeats_a_missing_frame() {
        let mut asked = Vec::new();
        let strip = strip_of(3, 40, 3_000, |at_ms| {
            asked.push(at_ms);
            (at_ms != 1_500).then(|| {
                let shade = if at_ms < 1_500 { 20 } else { 230 };
                RgbImage::from_pixel(40, TILE_HEIGHT, image::Rgb([shade; 3]))
            })
        })
        .unwrap();
        assert_eq!(asked, [500, 1_500, 2_500]);
        assert_eq!(strip[..4], 3u32.to_le_bytes());
        let picture = image::load_from_memory(&strip[4..]).unwrap().to_rgb8();
        assert_eq!(picture.dimensions(), (120, TILE_HEIGHT));
        let shade = |x| picture.get_pixel(x, 40)[0];
        assert!(shade(20) < 40 && shade(60) < 40 && shade(100) > 210);
        assert!(strip_of(2, 40, 3_000, |_| None).is_err());
    }

    #[test]
    fn a_strip_is_made_once_for_each_version_of_a_recording() {
        let dir = tempfile::tempdir().unwrap();
        let video = dir.path().join("clip.mp4");
        std::fs::write(&video, b"video").unwrap();
        let cache = || Some(dir.path().join(FILMSTRIPS_DIR));
        assert_eq!(filmstrip(cache(), &video, || Ok(vec![1])), Ok(vec![1]));
        assert_eq!(filmstrip(cache(), &video, || Ok(vec![2])), Ok(vec![1]));
        std::fs::write(&video, b"longer video").unwrap();
        assert_eq!(filmstrip(cache(), &video, || Ok(vec![3])), Ok(vec![3]));
        let failed = || Err("no".to_owned());
        assert_eq!(filmstrip(None, &video, failed), failed());
    }

    #[test]
    #[ignore = "needs ffmpeg with libx264 installed"]
    fn ffmpeg_boundary_shows_each_part_of_the_recording_in_its_tile() {
        let ffmpeg_path =
            std::env::var_os(ffmpeg::FFMPEG_ENV).map_or_else(|| "ffmpeg".into(), PathBuf::from);
        let dir = tempfile::tempdir().unwrap();
        let video = dir.path().join("clip.mp4");
        let args = [
            "-f",
            "lavfi",
            "-i",
            "color=red:s=320x180:r=10:d=6[a];color=blue:s=320x180:r=10:d=6[b];[a][b]concat",
            "-c:v",
            "libx264",
            "-g",
            "20",
        ]
        .iter()
        .map(OsString::from)
        .chain([video.as_os_str().to_owned()])
        .collect();
        ffmpeg::run(&ffmpeg_path, args, Duration::from_secs(60)).unwrap();
        let strip = make_filmstrip(&ffmpeg_path, &video).unwrap();
        assert_eq!(strip[..4], 4u32.to_le_bytes());
        let picture = image::load_from_memory(&strip[4..]).unwrap().to_rgb8();
        assert_eq!(picture.dimensions(), (170 * 4, TILE_HEIGHT));
        for tile in 0..4 {
            let [red, _, blue] = picture.get_pixel(170 * tile + 85, 48).0;
            assert_eq!(red > blue, tile < 2, "tile {tile}: {red}, {blue}");
        }
    }
}
