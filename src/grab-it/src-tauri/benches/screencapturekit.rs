//! Decoding IOSurface-backed BGRA frames from ScreenCaptureKit into packed
//! RGBA images, at 1080p recording size and 5K Retina screen-freeze size.

use std::hint::black_box;

use criterion::{Criterion, criterion_group, criterion_main};
use grab_it_lib::bench::bgra_rows_to_rgba;

/// Builds a BGRA buffer with rows padded to a 64-byte IOSurface alignment.
fn padded_bgra(width: u32, height: u32) -> (Vec<u8>, usize) {
    let row_bytes = width as usize * 4;
    let pitch = row_bytes.next_multiple_of(64);
    let mut raw = vec![0u8; pitch * height as usize];
    for y in 0..height as usize {
        let row = &mut raw[y * pitch..y * pitch + row_bytes];
        for (x, pixel) in row.as_chunks_mut::<4>().0.iter_mut().enumerate() {
            pixel[0] = (x & 0xff) as u8;
            pixel[1] = (y & 0xff) as u8;
            pixel[2] = ((x + y) & 0xff) as u8;
            pixel[3] = 255;
        }
    }
    (raw, pitch)
}

fn screencapturekit(c: &mut Criterion) {
    let (hd_raw, hd_pitch) = padded_bgra(1920, 1080);
    let (retina_raw, retina_pitch) = padded_bgra(4112, 2658);

    let mut group = c.benchmark_group("screencapturekit");
    group.bench_function("bgra_to_rgba_1080p", |b| {
        b.iter(|| {
            bgra_rows_to_rgba(black_box(&hd_raw), 1920, 1080, hd_pitch).expect("decode 1080p BGRA")
        })
    });
    group.bench_function("bgra_to_rgba_5k_retina", |b| {
        b.iter(|| {
            bgra_rows_to_rgba(black_box(&retina_raw), 4112, 2658, retina_pitch)
                .expect("decode 5K Retina BGRA")
        })
    });
    group.finish();
}

criterion_group!(benches, screencapturekit);
criterion_main!(benches);
