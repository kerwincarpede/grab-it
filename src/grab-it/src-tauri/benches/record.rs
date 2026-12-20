//! Preparing MP4 recording frames for ffmpeg, before and after frames stayed
//! in the capture's native BGRA and were converted to the encoder's 4:2:0
//! YUV in Rust (#387).
//!
//! - **frame**: the CPU work Grab-it does per frame. Before, BGRA was swapped
//!   to RGBA; after, it is scaled and converted straight to `yuv420p`.
//! - **pipe**: frames written through ffmpeg into an MP4 with the encoder the
//!   app would choose. Before, full-size RGBA went down the pipe and ffmpeg
//!   scaled and converted it; after, video-sized `yuv420p` goes down it and
//!   ffmpeg only encodes. Skipped when no ffmpeg is installed.

use std::{hint::black_box, path::PathBuf};

use criterion::{BatchSize, Criterion, Throughput, criterion_group, criterion_main};
use grab_it_lib::bench::{
    ColorOrder, FrameConverter, NativeFrame, PixelFormat, Video, VideoSpec, choose_encoder,
    executable_name, find_in, system_dirs, video_size,
};
use tempfile::TempDir;

/// The displays recorded: a 1080p screen, and a 4K one scaled down to 1080p.
const SIZES: [(&str, (u32, u32)); 2] = [("1080p", (1920, 1080)), ("4k", (3840, 2160))];

/// Frames written per pipe iteration: half a second at 60 fps.
const PIPE_FRAMES: usize = 30;

/// A screen-like BGRA frame: a gradient behind bands of "text".
fn screen_bgra((width, height): (u32, u32)) -> NativeFrame {
    let mut data = Vec::with_capacity(width as usize * height as usize * 4);
    for y in 0..height {
        for x in 0..width {
            let line = (y / 24) % 3 != 2 && (x / 8 + y / 24) % 11 < 7 && y % 24 < 14;
            let (r, g, b) = if line && (x * 7 + y * 13) % 5 < 3 {
                (30, 30, 40)
            } else {
                (
                    (200 + x * 40 / width) as u8,
                    (210 + y * 30 / height) as u8,
                    235,
                )
            };
            data.extend_from_slice(&[b, g, r, 255]);
        }
    }
    NativeFrame::from_raw(width, height, ColorOrder::Bgra, data).expect("a whole frame")
}

fn frame(c: &mut Criterion) {
    let mut group = c.benchmark_group("mp4 frame");
    for (name, size) in SIZES {
        let source = screen_bgra(size);
        group.throughput(Throughput::Elements(1));
        group.bench_function(format!("{name} rgba swap (before)"), |b| {
            b.iter_batched(
                || source.clone(),
                |frame| black_box(frame.into_rgba()),
                BatchSize::LargeInput,
            );
        });
        let mut converter = FrameConverter::new(size, video_size(size), PixelFormat::Yuv420p);
        let mut out = Vec::new();
        group.bench_function(format!("{name} yuv420p convert (after)"), |b| {
            b.iter(|| {
                converter.convert(black_box(&source), &mut out);
                black_box(&out);
            });
        });
    }
    group.finish();
}

fn ffmpeg() -> Option<PathBuf> {
    let dirs = system_dirs(std::env::consts::OS, std::env::var_os("PATH"), |var| {
        std::env::var_os(var)
    });
    find_in(&dirs, executable_name()).into_iter().next()
}

fn pipe(c: &mut Criterion) {
    let Some(ffmpeg) = ffmpeg() else {
        eprintln!("mp4 pipe: no ffmpeg found, skipped");
        return;
    };
    let Some(encoder) = choose_encoder(&ffmpeg) else {
        eprintln!("mp4 pipe: ffmpeg has no H.264 encoder, skipped");
        return;
    };
    let dir = TempDir::new().expect("make a temporary folder");
    let output = dir.path().join("bench.mp4");
    let mut group = c.benchmark_group("mp4 pipe");
    group.sample_size(10);
    group.throughput(Throughput::Elements(PIPE_FRAMES as u64));
    for (name, size) in SIZES {
        let source = screen_bgra(size);
        let output_size = video_size(size);
        group.bench_function(format!("{name} rgba (before)"), |b| {
            let spec = VideoSpec {
                input: size,
                input_format: PixelFormat::Rgba,
                output: output_size,
                fps: 60,
                bits_per_pixel: 0.1,
            };
            b.iter(|| {
                let mut video = Video::start(&ffmpeg, encoder, &spec, &output).expect("ffmpeg");
                for _ in 0..PIPE_FRAMES {
                    let rgba = source.clone().into_rgba();
                    video.write_raw(rgba.as_raw()).expect("write a frame");
                }
                video.finish().expect("finish the video");
            });
        });
        group.bench_function(format!("{name} yuv420p (after)"), |b| {
            let format = encoder.pixel_format();
            let spec = VideoSpec {
                input: output_size,
                input_format: format,
                output: output_size,
                fps: 60,
                bits_per_pixel: 0.1,
            };
            let mut converter = FrameConverter::new(size, output_size, format);
            let mut out = Vec::new();
            b.iter(|| {
                let mut video = Video::start(&ffmpeg, encoder, &spec, &output).expect("ffmpeg");
                for _ in 0..PIPE_FRAMES {
                    // Each grab is a fresh frame, as in the old path's clone.
                    let frame = source.clone();
                    converter.convert(&frame, &mut out);
                    video.write_raw(&out).expect("write a frame");
                }
                video.finish().expect("finish the video");
            });
        });
    }
    group.finish();
}

criterion_group!(benches, frame, pipe);
criterion_main!(benches);
