pub const BLOCK: usize = 32;
const HALF: usize = BLOCK / 2;
const EVERY_OTHER_BYTE: u32 = 0x00ff_00ff;

type Pixels<const N: usize> = [[u8; 4]; N];

#[derive(Clone, Copy)]
pub struct Rows<'a> {
    pub top: [&'a [u8]; 2],
    pub bottom: [&'a [u8]; 2],
}

pub struct Planes<'a> {
    pub top: &'a mut [u8],
    pub bottom: &'a mut [u8],
    pub chroma: [&'a mut [u8]; 2],
}

struct Lanes {
    outer: [u32; BLOCK],
    green: [u32; BLOCK],
}

struct Weights {
    low: i32,
    green: i32,
    high: i32,
}

impl Weights {
    const fn for_order(bgra: bool, red: i32, green: i32, blue: i32) -> Self {
        let (low, high) = if bgra { (blue, red) } else { (red, blue) };
        Self { low, green, high }
    }

    #[inline(always)]
    fn apply(&self, outer: u32, green: u32, offset: i32) -> u8 {
        let low = (outer & 0xffff) as i32;
        let high = (outer >> 16) as i32;
        let sum = self.low * low + self.green * green as i32 + self.high * high;
        (((sum + 128) >> 8) + offset) as u8
    }
}

#[inline(always)]
fn block<const N: usize>(row: &[u8], at: usize, spare: &mut Pixels<N>) -> Pixels<N> {
    let pixels = row.as_chunks::<4>().0;
    if let Some(whole) = pixels.get(at..).and_then(|rest| rest.first_chunk::<N>()) {
        return *whole;
    }
    let rest = pixels.get(at..).unwrap_or_default();
    spare[..rest.len()].copy_from_slice(rest);
    *spare
}

#[inline(always)]
fn load_plain(row: &[u8], at: usize) -> Lanes {
    let pixels = block::<BLOCK>(row, at, &mut [[0; 4]; BLOCK]);
    let mut lanes = Lanes {
        outer: [0; BLOCK],
        green: [0; BLOCK],
    };
    for (x, pixel) in pixels.iter().enumerate() {
        let pixel = u32::from_le_bytes(*pixel);
        lanes.outer[x] = pixel & EVERY_OTHER_BYTE;
        lanes.green[x] = (pixel >> 8) & 0xff;
    }
    lanes
}

#[inline(always)]
fn load_halved(rows: [&[u8]; 2], at: usize) -> Lanes {
    const WIDE: usize = BLOCK * 2;
    let upper = block::<WIDE>(rows[0], at * 2, &mut [[0; 4]; WIDE]);
    let lower = block::<WIDE>(rows[1], at * 2, &mut [[0; 4]; WIDE]);
    let mut outer = [0u32; WIDE];
    let mut green = [0u32; WIDE];
    for x in 0..WIDE {
        let (a, b) = (u32::from_le_bytes(upper[x]), u32::from_le_bytes(lower[x]));
        outer[x] = (a & EVERY_OTHER_BYTE) + (b & EVERY_OTHER_BYTE);
        green[x] = ((a >> 8) & 0xff) + ((b >> 8) & 0xff);
    }
    let mut lanes = Lanes {
        outer: [0; BLOCK],
        green: [0; BLOCK],
    };
    for x in 0..BLOCK {
        lanes.outer[x] = outer[x * 2] + outer[x * 2 + 1];
        lanes.green[x] = green[x * 2] + green[x * 2 + 1];
    }
    lanes
}

#[inline(always)]
fn averaged(lanes: &Lanes) -> Lanes {
    let mut out = Lanes {
        outer: [0; BLOCK],
        green: [0; BLOCK],
    };
    for x in 0..BLOCK {
        out.outer[x] = ((lanes.outer[x] + 0x0002_0002) >> 2) & EVERY_OTHER_BYTE;
        out.green[x] = (lanes.green[x] + 2) >> 2;
    }
    out
}

#[inline(always)]
fn luma<const BGRA: bool>(lanes: &Lanes, out: &mut [u8]) {
    let weights = const { Weights::for_order(BGRA, 47, 157, 16) };
    let mut values = [0u8; BLOCK];
    for (x, value) in values.iter_mut().enumerate() {
        *value = weights.apply(lanes.outer[x], lanes.green[x], 16);
    }
    if let Some(whole) = out.first_chunk_mut::<BLOCK>() {
        *whole = values;
    } else {
        out.copy_from_slice(&values[..out.len()]);
    }
}

#[inline(always)]
fn chroma<const BGRA: bool, const HALVED: bool>(
    top: &Lanes,
    bottom: &Lanes,
) -> ([u8; HALF], [u8; HALF]) {
    let u_weights = const { Weights::for_order(BGRA, -26, -86, 112) };
    let v_weights = const { Weights::for_order(BGRA, 112, -102, -10) };
    let (round, shift) = if HALVED { (8, 4) } else { (2, 2) };
    let mut outer = [0u32; BLOCK];
    let mut green = [0u32; BLOCK];
    for x in 0..BLOCK {
        outer[x] = top.outer[x] + bottom.outer[x];
        green[x] = top.green[x] + bottom.green[x];
    }
    let mut u = [0u8; HALF];
    let mut v = [0u8; HALF];
    for x in 0..HALF {
        let outer = outer[x * 2] + outer[x * 2 + 1] + (round | round << 16);
        let outer = (outer >> shift) & EVERY_OTHER_BYTE;
        let green = (green[x * 2] + green[x * 2 + 1] + round) >> shift;
        u[x] = u_weights.apply(outer, green, 128);
        v[x] = v_weights.apply(outer, green, 128);
    }
    (u, v)
}

#[inline(always)]
fn put_chroma<const NV12: bool>(
    u: &[u8; HALF],
    v: &[u8; HALF],
    planes: &mut [&mut [u8]; 2],
    at: usize,
    count: usize,
) {
    if NV12 {
        let mut pairs = [[0u8; 2]; HALF];
        for x in 0..HALF {
            pairs[x] = [u[x], v[x]];
        }
        planes[0][at * 2..(at + count) * 2].copy_from_slice(pairs[..count].as_flattened());
    } else {
        planes[0][at..at + count].copy_from_slice(&u[..count]);
        planes[1][at..at + count].copy_from_slice(&v[..count]);
    }
}

#[inline(always)]
fn convert_pair<const BGRA: bool, const NV12: bool, const HALVED: bool>(
    rows: Rows<'_>,
    planes: &mut Planes<'_>,
) {
    let width = planes.top.len();
    let mut at = 0;
    while at < width {
        let end = (at + BLOCK).min(width);
        let load = |rows: [&[u8]; 2]| {
            if HALVED {
                load_halved(rows, at)
            } else {
                load_plain(rows[0], at)
            }
        };
        let (top, bottom) = (load(rows.top), load(rows.bottom));
        if HALVED {
            luma::<BGRA>(&averaged(&top), &mut planes.top[at..end]);
            luma::<BGRA>(&averaged(&bottom), &mut planes.bottom[at..end]);
        } else {
            luma::<BGRA>(&top, &mut planes.top[at..end]);
            luma::<BGRA>(&bottom, &mut planes.bottom[at..end]);
        }
        let (u, v) = chroma::<BGRA, HALVED>(&top, &bottom);
        put_chroma::<NV12>(&u, &v, &mut planes.chroma, at / 2, (end - at) / 2);
        at = end;
    }
}

#[inline(always)]
fn blend_pair(rows: [&[u8]; 2], down: u32, across: &[Across], blended: &mut [u16], out: &mut [u8]) {
    let (upper, lower) = (256 - down as u16, down as u16);
    for ((mixed, &a), &b) in blended.iter_mut().zip(rows[0]).zip(rows[1]) {
        *mixed = u16::from(a) * upper + u16::from(b) * lower;
    }
    let blended = blended.as_chunks::<4>().0;
    for (out, step) in out.as_chunks_mut::<4>().0.iter_mut().zip(across) {
        let (left, right) = (blended[step.left], blended[step.right]);
        let mut pixel = [0u8; 4];
        for (channel, value) in pixel.iter_mut().enumerate() {
            let sum = u32::from(left[channel]) * (256 - step.weight)
                + u32::from(right[channel]) * step.weight;
            *value = ((sum + 32_768) >> 16) as u8;
        }
        *out = pixel;
    }
}

#[derive(Debug, Clone, Copy)]
pub struct Across {
    pub left: usize,
    pub right: usize,
    pub weight: u32,
}

macro_rules! with_the_widest_vectors {
    ($(pub fn $name:ident $(<$(const $flag:ident: bool),+>)? ($($arg:ident: $kind:ty),+ $(,)?) = $inner:expr;)+) => {
        $(
            pub fn $name $(<$(const $flag: bool),+>)? ($($arg: $kind),+) {
                #[cfg(target_arch = "x86_64")]
                {
                    #[target_feature(enable = "avx2")]
                    fn wide $(<$(const $flag: bool),+>)? ($($arg: $kind),+) {
                        $inner($($arg),+);
                    }
                    if std::arch::is_x86_feature_detected!("avx2") {
                        unsafe { wide $(::<$($flag),+>)? ($($arg),+) };
                        return;
                    }
                }
                $inner($($arg),+);
            }
        )+
    };
}

with_the_widest_vectors! {
    pub fn convert_rows<const BGRA: bool, const NV12: bool, const HALVED: bool>(
        rows: Rows<'_>,
        planes: &mut Planes<'_>,
    ) = convert_pair::<BGRA, NV12, HALVED>;
    pub fn blend_rows(
        rows: [&[u8]; 2],
        down: u32,
        across: &[Across],
        blended: &mut [u16],
        out: &mut [u8],
    ) = blend_pair;
}
