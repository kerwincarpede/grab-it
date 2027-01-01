#![allow(clippy::disallowed_macros)]

use std::{
    ffi::OsStr,
    hint::black_box,
    path::{Path, PathBuf},
    process::Command,
};

use criterion::{Criterion, criterion_group, criterion_main};
use grab_it_lib::bench::{
    Composer, ExportPlan, View, choose_encoder, draw_view, executable_name, export_silent_clip,
    find_in, system_dirs,
};
use image::{Rgba, RgbaImage};
use serde_json::{Value, json};
use tempfile::TempDir;

const SOURCE: (u32, u32) = (1920, 1080);
const FRAMED: (u32, u32) = (1800, 1012);
const GIF: (u32, u32) = (1280, 720);
const FPS: u32 = 30;
const GIF_FPS: u32 = 10;
const CLIP_MS: u64 = 2000;

fn screen((width, height): (u32, u32)) -> RgbaImage {
    RgbaImage::from_fn(width, height, |x, y| {
        let line = (y / 24) % 3 != 2 && (x / 8 + y / 24) % 11 < 7 && y % 24 < 14;
        if line && (x * 7 + y * 13) % 5 < 3 {
            Rgba([30, 30, 40, 255])
        } else {
            Rgba([(200 + x * 40 / width) as u8, 210, 235, 255])
        }
    })
}

fn plan(framed: bool, zoomed: bool) -> ExportPlan {
    let (width, height) = if framed { FRAMED } else { SOURCE };
    let zooms: Vec<Value> = zoomed
        .then(|| json!({ "startMs": 500, "endMs": 1500, "scale": 2, "focus": { "kind": "area", "x": 0.4, "y": 0.6 } }))
        .into_iter()
        .collect();
    serde_json::from_value(json!({
        "clips": [{
            "source": "clip.mp4", "startMs": 0, "endMs": CLIP_MS,
            "sourceWidth": SOURCE.0, "sourceHeight": SOURCE.1,
            "x": 0, "y": 0, "width": width, "height": height, "zooms": zooms,
        }],
        "width": SOURCE.0, "height": SOURCE.1,
        "x": (SOURCE.0 - width) / 2, "y": (SOURCE.1 - height) / 2,
        "videoWidth": width, "videoHeight": height, "backdropBytes": 0,
    }))
    .expect("a plan")
}

fn layers() -> (RgbaImage, RgbaImage) {
    let (left, top) = ((SOURCE.0 - FRAMED.0) / 2, (SOURCE.1 - FRAMED.1) / 2);
    let radius = 32i64;
    let mask = RgbaImage::from_fn(SOURCE.0, SOURCE.1, |x, y| {
        let inset = |at: u32, start: u32, length: u32| {
            let from = i64::from(at) - i64::from(start);
            (radius - from).max(radius - (i64::from(length) - 1 - from))
        };
        let (dx, dy) = (inset(x, left, FRAMED.0), inset(y, top, FRAMED.1));
        let past = if dx > 0 && dy > 0 {
            ((dx * dx + dy * dy) as f64).sqrt()
        } else {
            dx.max(dy) as f64
        };
        let cover = (radius as f64 + 0.5 - past).clamp(0.0, 1.0);
        Rgba([255, 255, 255, (cover * 255.0) as u8])
    });
    let backdrop = RgbaImage::from_fn(SOURCE.0, SOURCE.1, |x, y| {
        Rgba([(x / 8) as u8, (y / 5) as u8, 160, 255])
    });
    (backdrop, mask)
}

fn frame(c: &mut Criterion) {
    let source = screen(SOURCE);
    let mut group = c.benchmark_group("export frame");
    let close = View {
        scale: 1.7,
        x: 0.4,
        y: 0.6,
    };
    for (name, view, size) in [
        ("whole view", View::FULL, SOURCE),
        ("zoomed view", close, SOURCE),
        ("whole view in a backdrop", View::FULL, FRAMED),
        ("zoomed view in a backdrop", close, FRAMED),
    ] {
        let mut out = vec![0; size.0 as usize * size.1 as usize * 4];
        group.bench_function(name, |b| {
            b.iter(|| {
                draw_view(black_box(&source), SOURCE, view, &mut out, size);
                black_box(&out);
            });
        });
    }
    let (backdrop, mask) = layers();
    let composer = Composer::new(backdrop, &mask, &plan(true, false)).expect("a composer");
    let shown = screen(FRAMED);
    group.bench_function("compose", |b| {
        let mut out = RgbaImage::new(SOURCE.0, SOURCE.1);
        b.iter(|| {
            composer.compose_into(black_box(&shown), &mut out);
            black_box(&out);
        });
    });
    group.finish();
}

fn ffmpeg() -> Option<PathBuf> {
    let dirs = system_dirs(std::env::consts::OS, std::env::var_os("PATH"), |var| {
        std::env::var_os(var)
    });
    find_in(&dirs, executable_name()).into_iter().next()
}

fn make_clip(ffmpeg: &Path, clip: &Path) {
    let source = format!(
        "testsrc2=size={}x{}:rate={FPS}:duration={}",
        SOURCE.0,
        SOURCE.1,
        CLIP_MS as f64 / 1000.0
    );
    let made = Command::new(ffmpeg)
        .args(["-v", "error", "-y", "-f", "lavfi", "-i", &source])
        .args(["-c:v", "mpeg4", "-q:v", "3", "-pix_fmt", "yuv420p"])
        .arg::<&OsStr>(clip.as_ref())
        .status()
        .expect("run ffmpeg");
    assert!(made.success());
}

fn whole(c: &mut Criterion) {
    let Some(ffmpeg) = ffmpeg() else {
        eprintln!("export: no ffmpeg found, skipped");
        return;
    };
    let Some(encoder) = choose_encoder(&ffmpeg) else {
        eprintln!("export: ffmpeg has no H.264 encoder, skipped");
        return;
    };
    let dir = TempDir::new().expect("make a temporary folder");
    let clip = dir.path().join("clip.mp4");
    make_clip(&ffmpeg, &clip);
    let output = dir.path().join("edited.mp4");
    let mut group = c.benchmark_group("export two seconds");
    group.sample_size(10);
    for (name, framed, zoomed) in [
        ("trimmed", false, false),
        ("zoomed", false, true),
        ("zoomed in a backdrop", true, true),
    ] {
        let backdrop = framed.then(layers);
        group.bench_function(name, |b| {
            b.iter(|| {
                export_silent_clip(
                    &ffmpeg,
                    encoder,
                    &clip,
                    plan(framed, zoomed),
                    backdrop.clone(),
                    FPS,
                    &output,
                )
                .expect("export the clip");
            });
        });
    }
    let gif = serde_json::from_value::<ExportPlan>(json!({
        "clips": [{
            "source": "clip.mp4", "startMs": 0, "endMs": CLIP_MS,
            "sourceWidth": SOURCE.0, "sourceHeight": SOURCE.1,
            "x": 0, "y": 0, "width": GIF.0, "height": GIF.1, "zooms": [],
        }],
        "width": GIF.0, "height": GIF.1, "x": 0, "y": 0,
        "videoWidth": GIF.0, "videoHeight": GIF.1, "backdropBytes": 0, "format": "gif",
    }))
    .expect("a plan");
    let output = dir.path().join("edited.gif");
    group.bench_function("as a GIF", |b| {
        b.iter(|| {
            export_silent_clip(&ffmpeg, encoder, &clip, gif.clone(), None, GIF_FPS, &output)
                .expect("export the GIF");
        });
    });
    group.finish();
}

criterion_group!(benches, frame, whole);
criterion_main!(benches);
