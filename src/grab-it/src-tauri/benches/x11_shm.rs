//! X11 MIT-SHM capture benchmarks:
//! - Headless BGRX-to-RGBA ZPixmap decode at 1920×1080 (runs everywhere on Linux).
//! - Live X11 single-monitor freeze and 1080p `FrameSource::grab()` comparing
//!   MIT-SHM against xcap's `xcb_get_image` path when `DISPLAY` is available
//!   (for example under `xvfb-run -a -s "-screen 0 1920x1080x24"`).

use criterion::{Criterion, criterion_group, criterion_main};

#[cfg(target_os = "linux")]
fn x11_shm(c: &mut Criterion) {
    use std::hint::black_box;

    use grab_it_lib::bench::{
        ByteOrder, PixelLayout, Rect, capture_monitors, capture_monitors_xcap, decode_zpixmap,
        monitors, open_frames, open_xcap_only,
    };

    // Synthetic 1920×1080 BGRX buffer: benchmarks the pixel decode path even
    // without an X11 display (e.g. headless CI runners).
    let bgrx = vec![0x7fu8; 1920 * 1080 * 4];
    let layout = PixelLayout {
        bits_per_pixel: 32,
        scanline_pad: 32,
        byte_order: ByteOrder::LsbFirst,
        red_mask: 0x00ff_0000,
        green_mask: 0x0000_ff00,
        blue_mask: 0x0000_00ff,
    };

    let mut decode_group = c.benchmark_group("x11_shm_decode");
    decode_group.bench_function("bgrx32_1080p", |b| {
        b.iter(|| decode_zpixmap(black_box(&bgrx), 1920, 1080, layout).expect("decode BGRX"))
    });
    decode_group.finish();

    // Live X11 comparison when running against an X server (e.g. Xvfb).
    let has_x11 = std::env::var_os("DISPLAY").is_some_and(|v| !v.is_empty())
        && !std::env::var_os("WAYLAND_DISPLAY").is_some_and(|v| !v.is_empty());
    if !has_x11 {
        return;
    }
    let Ok(all_monitors) = monitors() else {
        return;
    };
    let Some(primary) = all_monitors.first() else {
        return;
    };

    let mut freeze_group = c.benchmark_group("x11_monitor_freeze");
    freeze_group.bench_function("mit_shm", |b| {
        b.iter(|| capture_monitors().expect("MIT-SHM monitor capture"))
    });
    freeze_group.bench_function("xcap", |b| {
        b.iter(|| capture_monitors_xcap().expect("xcap monitor capture"))
    });
    freeze_group.finish();

    let region = Rect {
        x: 0,
        y: 0,
        width: primary.width.min(1920),
        height: primary.height.min(1080),
    };
    let mut shm_source = open_frames(primary, region, 60, false).expect("open MIT-SHM source");
    let mut xcap_source = open_xcap_only(primary, region, false).expect("open xcap source");

    let mut grab_group = c.benchmark_group("x11_region_grab_1080p");
    grab_group.bench_function("mit_shm", |b| {
        b.iter(|| shm_source.grab().expect("MIT-SHM region grab"))
    });
    grab_group.bench_function("xcap", |b| {
        b.iter(|| xcap_source.grab().expect("xcap region grab"))
    });
    grab_group.finish();
}

#[cfg(not(target_os = "linux"))]
fn x11_shm(_c: &mut Criterion) {}

criterion_group!(benches, x11_shm);
criterion_main!(benches);
