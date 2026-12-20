//! Benchmarks for screen capture, capture region overlay preparation,
//! and video/GIF recording hot paths.

use std::{
    env,
    hint::black_box,
    path::PathBuf,
    time::{Duration, Instant},
};

use chrono::{Local, TimeZone};
use criterion::{BatchSize, Criterion, criterion_group, criterion_main};
use grab_it_lib::bench::{
    CaptureMode, CursorImage, Foreground, FrameSource, Grabbed, InputEvent, InputKind, Overlays,
    PixelFormat, RecordControls, Rect, Tile, Video, VideoSpec, X264, bgra_to_rgba, crop,
    draw_cursor, encode_for_page, record_gif_paced, save_and_prepare_capture, stitch, video_size,
};
use image::{Rgba, RgbaImage};
use tempfile::TempDir;

fn find_ffmpeg() -> Option<PathBuf> {
    if let Some(path) = env::var_os("GRAB_IT_BENCH_FFMPEG").map(PathBuf::from)
        && path.is_file()
    {
        return Some(path);
    }
    let name = if cfg!(windows) {
        "ffmpeg.exe"
    } else {
        "ffmpeg"
    };
    if let Some(paths) = env::var_os("PATH") {
        for dir in env::split_paths(&paths) {
            let candidate = dir.join(name);
            if candidate.is_file() {
                return Some(candidate);
            }
        }
    }
    let fallback = PathBuf::from("/usr/bin/ffmpeg");
    fallback.is_file().then_some(fallback)
}

/// A realistic desktop-like image with a subtle gradient and bands of UI text.
fn desktop_image(width: u32, height: u32) -> RgbaImage {
    RgbaImage::from_fn(width, height, |x, y| {
        let line = (y / 24) % 3 != 2 && (x / 8 + y / 24) % 11 < 7 && y % 24 < 14;
        if line && (x * 7 + y * 13) % 5 < 3 {
            Rgba([30, 30, 40, 255])
        } else {
            Rgba([
                (200 + x * 40 / width.max(1)) as u8,
                (210 + y * 30 / height.max(1)) as u8,
                235,
                255,
            ])
        }
    })
}

fn bench_screen_capture(c: &mut Criterion) {
    let hd = desktop_image(1920, 1080);
    let uhd = desktop_image(3840, 2160);
    let uhd_bgra = uhd.as_raw().clone();
    let foreground = Foreground {
        app: Some("firefox".into()),
        window_title: Some("Benchmarks".into()),
    };
    let time = Local
        .with_ymd_and_hms(2026, 3, 7, 9, 5, 0)
        .single()
        .expect("a valid local time");

    let mut group = c.benchmark_group("screen_capture");
    group.sample_size(10);

    group.bench_function("save_and_prepare_1080p", |b| {
        b.iter_batched(
            || TempDir::new().expect("temp dir"),
            |dir| {
                let prepared = save_and_prepare_capture(
                    dir.path(),
                    black_box(&hd),
                    CaptureMode::Region,
                    &foreground,
                    Some(1.0),
                    time,
                )
                .expect("save and prepare capture");
                black_box(prepared);
            },
            BatchSize::PerIteration,
        )
    });

    let crop_rect = Rect {
        x: 400,
        y: 300,
        width: 1920,
        height: 1080,
    };
    group.bench_function("crop_1080p_from_4k", |b| {
        b.iter(|| black_box(crop(black_box(&uhd), crop_rect).expect("crop")))
    });

    group.bench_function("stitch_single_4k", |b| {
        let tiles = [Tile {
            x: 0,
            y: 0,
            width: 3840,
            height: 2160,
            image: &uhd,
        }];
        b.iter(|| black_box(stitch(black_box(&tiles)).expect("stitch")))
    });

    group.bench_function("stitch_dual_1080p", |b| {
        let tiles = [
            Tile {
                x: 0,
                y: 0,
                width: 1920,
                height: 1080,
                image: &hd,
            },
            Tile {
                x: 1920,
                y: 0,
                width: 1920,
                height: 1080,
                image: &hd,
            },
        ];
        b.iter(|| black_box(stitch(black_box(&tiles)).expect("stitch")))
    });

    group.bench_function("bgra_to_rgba_4k", |b| {
        b.iter(|| black_box(bgra_to_rgba(black_box(&uhd_bgra))))
    });

    group.finish();
}

fn bench_capture_region(c: &mut Criterion) {
    let hd = desktop_image(1920, 1080);
    let uhd = desktop_image(3840, 2160);

    let mut group = c.benchmark_group("capture_region");
    group.sample_size(10);

    group.bench_function("encode_for_page_1080p", |b| {
        b.iter(|| black_box(encode_for_page(black_box(&hd)).expect("encode")))
    });
    group.bench_function("encode_for_page_4k", |b| {
        b.iter(|| black_box(encode_for_page(black_box(&uhd)).expect("encode")))
    });

    group.finish();
}

struct SequenceSource {
    frames: Vec<RgbaImage>,
    index: usize,
}

impl FrameSource for SequenceSource {
    fn grab(&mut self) -> Result<Grabbed, String> {
        if self.index >= self.frames.len() {
            return Err("end of bench sequence".into());
        }
        let image = self.frames[self.index].clone();
        self.index += 1;
        Ok(Grabbed {
            image,
            pointer: Some((500, 400)),
        })
    }
}

fn bench_record_video(c: &mut Criterion) {
    let hd = desktop_image(1920, 1080);
    let mut hd_alt = hd.clone();
    for y in 100..220 {
        for x in 100..400 {
            hd_alt.put_pixel(x, y, Rgba([60, 120, 240, 255]));
        }
    }

    let mut group = c.benchmark_group("record_video");
    group.sample_size(10);

    // 1. Frame overlays (click ring + keystroke label) across 30 frames at 2x HiDPI.
    group.bench_function("frame_overlays_30frames_1080p", |b| {
        b.iter_batched(
            || {
                let start = Instant::now();
                let mut overlays = Overlays::start(false, false, 2.0);
                overlays.add(
                    vec![
                        InputEvent {
                            at: start,
                            kind: InputKind::Click,
                            position: None,
                        },
                        InputEvent {
                            at: start,
                            kind: InputKind::Keys("Ctrl Shift 4".into()),
                            position: None,
                        },
                    ],
                    Some((960, 540)),
                );
                (hd.clone(), overlays, start)
            },
            |(mut frame, mut overlays, start)| {
                for i in 0..30u64 {
                    overlays.draw(&mut frame, start + Duration::from_millis(i * 16));
                }
                black_box(frame);
            },
            BatchSize::PerIteration,
        )
    });

    // 2. Cursor drawing across 60 frames at 1080p.
    let cursor = CursorImage {
        width: 32,
        height: 32,
        hot: (4, 4),
        argb: vec![0xddff8800; 32 * 32],
    };
    group.bench_function("draw_cursor_60frames_1080p", |b| {
        b.iter_batched(
            || hd.clone(),
            |mut frame| {
                for i in 0..60i32 {
                    draw_cursor(&mut frame, &cursor, (200 + i * 5, 200 + i * 3));
                }
                black_box(frame);
            },
            BatchSize::PerIteration,
        )
    });

    // 3. Real MP4 encoding with ffmpeg libx264 (30 frames @ 1080p).
    let ffmpeg_path = find_ffmpeg();
    if let Some(ffmpeg_path) = ffmpeg_path.as_deref() {
        let spec = VideoSpec {
            input: (1920, 1080),
            input_format: PixelFormat::Rgba,
            output: video_size((1920, 1080)),
            fps: 60,
            bits_per_pixel: 0.2,
        };
        group.bench_function("mp4_encode_30frames_1080p", |b| {
            b.iter_batched(
                || TempDir::new().expect("temp dir"),
                |dir| {
                    let out = dir.path().join("bench.mp4");
                    let mut video = Video::start(ffmpeg_path, X264, &spec, &out).expect("start");
                    for i in 0..30 {
                        let frame = if i % 4 == 0 { &hd_alt } else { &hd };
                        video.write(frame).expect("write");
                    }
                    video.finish().expect("finish");
                },
                BatchSize::PerIteration,
            )
        });
    } else {
        eprintln!(
            "Skipping record_video/mp4_encode_30frames_1080p: ffmpeg not found (set GRAB_IT_BENCH_FFMPEG or install on PATH)"
        );
    }

    // 4. GIF recording (6 frames: 2 distinct + 4 static repeats, scaled from 1920x1080 to 1280x720).
    let gif_frames = vec![
        hd.clone(),
        hd.clone(),
        hd.clone(),
        hd_alt.clone(),
        hd_alt.clone(),
        hd_alt.clone(),
    ];
    group.bench_function("gif_record_6frames_1080p", |b| {
        b.iter_batched(
            || TempDir::new().expect("temp dir"),
            |dir| {
                let out = dir.path().join("bench.gif");
                let mut source = SequenceSource {
                    frames: gif_frames.clone(),
                    index: 0,
                };
                let controls = RecordControls::default();
                let mut overlays = Overlays::none();
                let duration =
                    record_gif_paced(&mut source, &out, &controls, &mut overlays, Duration::ZERO)
                        .expect("record gif");
                black_box(duration);
            },
            BatchSize::PerIteration,
        )
    });

    group.finish();
}

criterion_group!(
    benches,
    bench_screen_capture,
    bench_capture_region,
    bench_record_video
);
criterion_main!(benches);
