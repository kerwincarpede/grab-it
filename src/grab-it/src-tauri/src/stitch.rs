use image::{Rgba, RgbaImage, imageops};
use std::{collections::HashMap, sync::Arc};

pub const MAX_LENGTH: u32 = 30_000;
const STRIPS: u32 = 48;
const TEXTURED: usize = 12;

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Axis {
    Vertical,
    Horizontal,
}
fn other(a: Axis) -> Axis {
    if a == Axis::Vertical {
        Axis::Horizontal
    } else {
        Axis::Vertical
    }
}
pub(crate) fn length(i: &RgbaImage, a: Axis) -> u32 {
    if a == Axis::Vertical {
        i.height()
    } else {
        i.width()
    }
}
pub(crate) fn pixel(i: &RgbaImage, a: Axis, along: u32, across: u32) -> &Rgba<u8> {
    if a == Axis::Vertical {
        i.get_pixel(across, along)
    } else {
        i.get_pixel(along, across)
    }
}
fn dims(axis: Axis, across: u32, along: u32) -> (u32, u32) {
    if axis == Axis::Vertical {
        (across, along)
    } else {
        (along, across)
    }
}
fn strip_count(image: &RgbaImage, axis: Axis) -> u32 {
    STRIPS.min(length(image, other(axis))).max(1)
}
fn strip_span(cross: u32, strips: u32, s: u32) -> (u32, u32) {
    (s * cross / strips, (s + 1) * cross / strips)
}

fn signatures(image: &RgbaImage, axis: Axis) -> Vec<Vec<u64>> {
    let n = length(image, axis);
    let cross = length(image, other(axis));
    let strips = strip_count(image, axis);
    let w = image.width() as usize;
    let raw = image.as_raw();
    (0..strips)
        .map(|s| {
            let (c0, c1) = strip_span(cross, strips, s);
            (0..n)
                .map(|p| {
                    let mut hash = 0xcbf2_9ce4_8422_2325u64;
                    for c in c0..c1 {
                        let (x, y) = if axis == Axis::Vertical {
                            (c, p)
                        } else {
                            (p, c)
                        };
                        let i = (y as usize * w + x as usize) * 4;
                        for k in 0..3 {
                            hash = (hash ^ u64::from(raw[i + k])).wrapping_mul(0x100_0000_01b3);
                        }
                    }
                    hash
                })
                .collect()
        })
        .collect()
}

#[derive(Debug, Clone)]
struct Match {
    offset: i64,
    head: u32,
    tail: u32,
    edge: u32,
    fixed: Vec<bool>,
    followed: Vec<bool>,
    held: Vec<Option<bool>>,
    pinned: Vec<Option<Rows>>,
    slid: Vec<i64>,
    support: f64,
}

type Rows = (i64, i64);

fn shared(a: Rows, b: Rows) -> Rows {
    (a.0.max(b.0), a.1.min(b.1))
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Miss {
    Still,
    Lost,
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Strip {
    Fixed,
    Moving,
    Unsure,
}

struct Pair<'a> {
    last: &'a [Vec<u64>],
    next: &'a [Vec<u64>],
    features: &'a [Vec<usize>],
    offset: i64,
}

impl Pair<'_> {
    fn stays(&self, s: usize, y: usize) -> bool {
        self.last[s][y - 1..=y] == self.next[s][y - 1..=y]
    }

    fn moves(&self, s: usize, y: usize) -> Option<bool> {
        let from = usize::try_from(y as i64 + self.offset).ok()?;
        (from >= 1 && from < self.last[s].len())
            .then(|| self.last[s][from - 1..=from] == self.next[s][y - 1..=y])
    }

    fn strip(&self, s: usize, rows: std::ops::Range<usize>) -> Strip {
        let seen = self.features[s].iter().filter(|y| rows.contains(y));
        let (mut count, mut stay, mut overlapping, mut moved) = (0u32, 0u32, 0u32, 0u32);
        for &y in seen {
            count += 1;
            stay += u32::from(self.stays(s, y));
            if let Some(hit) = self.moves(s, y) {
                overlapping += 1;
                moved += u32::from(hit);
            }
        }
        if (count as usize) < TEXTURED {
            return Strip::Unsure;
        }
        let stay_rate = f64::from(stay) / f64::from(count);
        let moved_rate = f64::from(moved) / f64::from(overlapping.max(1));
        if stay >= 6 && stay_rate > 0.5 && stay_rate > moved_rate + 0.2 {
            Strip::Fixed
        } else if moved >= 6 && moved_rate > 0.5 && moved_rate > stay_rate + 0.2 {
            Strip::Moving
        } else {
            Strip::Unsure
        }
    }

    fn held(&self, s: usize, rows: std::ops::Range<usize>) -> Option<bool> {
        let mut seen = self.features[s]
            .iter()
            .filter(|y| rows.contains(y))
            .peekable();
        seen.peek()?;
        let stayed = seen.clone().all(|&y| self.stays(s, y));
        let moved = seen
            .filter_map(|&y| self.moves(s, y))
            .fold(None, |all: Option<bool>, hit| {
                Some(all.unwrap_or(true) && hit)
            })?;
        (stayed != moved).then_some(stayed)
    }

    fn pinned(&self, s: usize, rows: std::ops::Range<usize>) -> Option<Rows> {
        let moved_up = |y: usize| {
            let to = usize::try_from(y as i64 - self.offset).unwrap_or(0);
            (1..self.next[s].len()).contains(&to)
                && self.last[s][y - 1..=y] == self.next[s][to - 1..=to]
        };
        let mut kept = self.features[s]
            .iter()
            .filter(|y| rows.contains(y))
            .filter(|&&y| self.stays(s, y) && self.moves(s, y) != Some(true) && !moved_up(y))
            .map(|&y| y as i64);
        let first = kept.next()?;
        let last = kept.next_back().unwrap_or(first);
        let h = self.next[s].len() as i64;
        let (from, to) = (first - rows.start as i64, rows.end as i64 - last);
        Some((
            if from <= CUT_TEXT { 0 } else { first },
            if to <= CUT_TEXT { h } else { last },
        ))
    }

    fn row_lines_up(&self, y: usize, moving: &[usize]) -> bool {
        let from = (y as i64 + self.offset) as usize;
        let equal = moving
            .iter()
            .filter(|&&s| self.last[s][from] == self.next[s][y])
            .count();
        equal * 20 >= moving.len() * 19
    }

    fn exactness(&self, strips: &[usize]) -> Exactness {
        let mut exactness = Exactness::default();
        for &s in strips {
            for &y in &self.features[s] {
                match self.moves(s, y) {
                    Some(true) => exactness.hits += 1,
                    Some(false) if !self.stays(s, y) => exactness.misses += 1,
                    _ => {}
                }
            }
        }
        exactness
    }

    fn support(&self, moving: &[usize], rows: &[usize]) -> (u64, u64) {
        let (mut hit, mut total) = (0u64, 0u64);
        for &s in moving {
            for &y in &self.features[s] {
                if rows.binary_search(&y).is_ok()
                    && let Some(moved) = self.moves(s, y)
                {
                    total += 1;
                    hit += u64::from(moved);
                }
            }
        }
        (hit, total)
    }
}

#[derive(Debug, Clone, Copy, Default)]
struct Exactness {
    hits: u32,
    misses: u32,
}

impl Exactness {
    fn clearly_beats(self, other: Self) -> bool {
        self.misses * 3 + TEXTURED as u32 <= other.misses && self.hits * 2 >= other.hits
    }

    fn at_least_as_exact(self, other: Self) -> bool {
        self.misses <= other.misses && self.hits * 2 >= other.hits
    }
}

fn longest_run(rows: &[usize], out: impl Fn(usize) -> bool) -> std::ops::Range<usize> {
    let mut longest = 0..0;
    let mut start = 0;
    for at in 0..=rows.len() {
        if at == rows.len() || !out(rows[at]) {
            if at - start > longest.len() {
                longest = start..at;
            }
            start = at + 1;
        }
    }
    longest
}

const CUT_TEXT: i64 = 24;
const REPEATS: usize = 6;
const PLAYING_SUPPORT: f64 = 0.9;
const PLAYING_EVIDENCE: u64 = 48;

fn stays_around_what_plays(last: &[Vec<u64>], next: &[Vec<u64>], features: &[Vec<usize>]) -> bool {
    let pair = Pair {
        last,
        next,
        features,
        offset: 0,
    };
    let all: Vec<usize> = (0..last.len()).collect();
    let rows: Vec<usize> = (1..last[0].len()).collect();
    let playing = longest_run(&rows, |y| !pair.row_lines_up(y, &all));
    if playing.len() * 4 > rows.len() * 3 {
        return false;
    }
    let around = [&rows[..playing.start], &rows[playing.end..]].concat();
    let (hit, total) = pair.support(&all, &around);
    hit >= PLAYING_EVIDENCE && hit as f64 >= total as f64 * PLAYING_SUPPORT
}

fn estimate(last: &[Vec<u64>], next: &[Vec<u64>], hint: Option<i64>) -> Result<Match, Miss> {
    let strips = last.len();
    let h = last.first().map_or(0, Vec::len);
    if strips == 0 || h < 2 || next.len() != strips {
        return Err(Miss::Lost);
    }
    let max = (h * 3 / 4) as i64;
    let key = |sig: &[u64], y: usize| (sig[y - 1], sig[y]);
    let mut votes: HashMap<i64, u32> = HashMap::new();
    let mut per_strip: Vec<HashMap<i64, u32>> = vec![HashMap::new(); strips];
    let mut features: Vec<Vec<usize>> = vec![vec![]; strips];
    for s in 0..strips {
        let mut rows: HashMap<(u64, u64), Vec<u32>> = HashMap::new();
        for y in 1..h {
            if last[s][y] != last[s][y - 1] {
                rows.entry(key(&last[s], y)).or_default().push(y as u32);
            }
        }
        for y in 1..h {
            if next[s][y] == next[s][y - 1] {
                continue;
            }
            features[s].push(y);
            let Some(found) = rows.get(&key(&next[s], y)) else {
                continue;
            };
            if found.len() > 4 {
                continue;
            }
            for &from in found {
                let d = i64::from(from) - y as i64;
                if d.abs() <= max {
                    *per_strip[s].entry(d).or_default() += 1;
                    if d != 0 {
                        *votes.entry(d).or_default() += 1;
                    }
                }
            }
        }
    }
    let best: Vec<Option<(i64, u32)>> = (0..strips)
        .map(|s| {
            per_strip[s]
                .iter()
                .filter(|(d, c)| **d != 0 && **c >= 6)
                .max_by(|a, b| a.1.cmp(b.1).then(b.0.abs().cmp(&a.0.abs())))
                .map(|(d, c)| (*d, *c))
        })
        .collect();
    let stay = |s: usize| *per_strip[s].get(&0).unwrap_or(&0);
    let follows = |s: usize, offset: i64| {
        best[s].is_some_and(|(d, c)| (d - offset).abs() <= 1 && c * 3 > stay(s))
    };
    let textured: Vec<bool> = (0..strips).map(|s| features[s].len() >= TEXTURED).collect();
    let textured_count = textured.iter().filter(|t| **t).count();
    let needed = 2
        .max((textured_count as f64 * 0.08).ceil() as usize)
        .min(strips);
    let mut groups: Vec<(i64, usize, u32)> = vec![];
    for (s, strip_best) in best.iter().enumerate() {
        if let Some((d, _)) = strip_best.filter(|(d, _)| follows(s, *d))
            && !groups.iter().any(|g| g.0 == d)
        {
            let members = (0..strips).filter(|&t| follows(t, d)).count();
            let rows = *votes.get(&d).unwrap_or(&0);
            groups.push((d, members, rows));
        }
    }
    let with_the_wheel = |d: i64| hint.is_none_or(|hint| d.signum() == hint.signum());
    if groups.iter().any(|g| with_the_wheel(g.0)) {
        groups.retain(|g| with_the_wheel(g.0));
    }
    groups.retain(|g| g.1 >= needed && g.2 >= 24);
    groups.sort_by(|a, b| b.1.cmp(&a.1).then(b.0.abs().cmp(&a.0.abs())));
    #[derive(PartialEq)]
    enum Why {
        Vote,
        Hint,
        Pooled,
        HintOnly,
    }
    let mut why = Why::Vote;
    let mut chosen = groups.first().copied();
    let top_members = groups.first().map_or(0, |g| g.1);
    if let Some(hint) = hint
        && let Some(g) = groups
            .iter()
            .find(|g| (g.0 - hint).abs() <= 2 && g.1 * 5 >= top_members * 4)
    {
        if Some(g.0) != chosen.map(|c| c.0) {
            why = Why::Hint;
        }
        chosen = Some(*g);
    }
    let detailed: Vec<usize> = (0..strips).filter(|&s| textured[s]).collect();
    let exactness = |offset: i64| {
        Pair {
            last,
            next,
            features: &features,
            offset,
        }
        .exactness(&detailed)
    };
    if why == Why::Vote
        && let Some(first) = chosen
    {
        let mut repeats: Vec<(i64, u32)> = votes
            .iter()
            .map(|(d, c)| (*d, *c))
            .filter(|(d, c)| *c >= 24 && *c * 2 >= first.2 && with_the_wheel(*d))
            .collect();
        repeats.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.abs().cmp(&b.0.abs())));
        let mut chosen_exactness = exactness(first.0);
        for (d, rows) in repeats.into_iter().take(REPEATS) {
            let other = exactness(d);
            let turns_back = chosen.is_some_and(|c| !with_the_wheel(c.0));
            if other.clearly_beats(chosen_exactness)
                || (turns_back && other.at_least_as_exact(chosen_exactness))
            {
                chosen = Some((d, 0, rows));
                chosen_exactness = other;
            }
        }
    }
    let still: u32 = (0..strips).map(stay).sum();
    if chosen.is_none() {
        let mut ranked: Vec<(i64, u32)> = votes
            .iter()
            .map(|(d, c)| (*d, *c))
            .filter(|(_, c)| *c >= 24)
            .collect();
        ranked.sort_by(|a, b| b.1.cmp(&a.1).then(b.0.abs().cmp(&a.0.abs())));
        let near = hint.and_then(|hint| {
            ranked
                .iter()
                .find(|(d, c)| (d - hint).abs() <= 2 && *c * 10 >= ranked[0].1 * 6)
        });
        if let Some(&(d, c)) = near.or(ranked.first())
            && still <= c * 3
        {
            chosen = Some((d, 0, c));
            why = Why::Pooled;
        }
    }
    let offset = match chosen {
        Some((offset, _, _)) => offset,
        None => {
            let moved: u32 = votes.values().copied().max().unwrap_or(0);
            let changed = (0..strips)
                .filter(|&s| textured[s] && (stay(s) as usize) * 2 < features[s].len())
                .count();
            if still > moved * 3 && still >= 24 && changed < needed {
                return Err(Miss::Still);
            }
            if stays_around_what_plays(last, next, &features) {
                return Err(Miss::Still);
            }
            let Some(hint) = hint.filter(|h| *h != 0) else {
                return Err(Miss::Lost);
            };
            let nearly_all_match = |offset: i64| {
                let (mut hit, mut total) = (0u64, 0u64);
                for (last_strip, next_strip) in last.iter().zip(next) {
                    for (y, row) in next_strip.iter().enumerate() {
                        let from = y as i64 + offset;
                        if from >= 0 && (from as usize) < h {
                            total += 1;
                            hit += u64::from(last_strip[from as usize] == *row);
                        }
                    }
                }
                total > 0 && hit * 100 >= total * 99
            };
            if nearly_all_match(0) {
                return Err(Miss::Still);
            }
            if !nearly_all_match(hint) {
                return Err(Miss::Lost);
            }
            why = Why::HintOnly;
            hint
        }
    };
    let pair = Pair {
        last,
        next,
        features: &features,
        offset,
    };
    let kinds = |rows: std::ops::Range<usize>| -> Vec<Strip> {
        (0..strips)
            .map(|s| match pair.strip(s, rows.clone()) {
                _ if why == Why::HintOnly => Strip::Moving,
                Strip::Unsure if !textured[s] || follows(s, offset) => Strip::Moving,
                kind => kind,
            })
            .collect()
    };
    let moving: Vec<usize> = kinds(0..h)
        .iter()
        .enumerate()
        .filter_map(|(s, kind)| (*kind == Strip::Moving).then_some(s))
        .collect();
    if moving.is_empty()
        || (textured_count > 0 && why != Why::HintOnly && !moving.iter().any(|&s| textured[s]))
    {
        return Err(Miss::Lost);
    }
    if why == Why::Pooled {
        let pooled = exactness(offset);
        if pooled.hits < pooled.misses {
            return Err(Miss::Lost);
        }
    }
    if why == Why::Vote {
        let rows = |d: i64| {
            moving
                .iter()
                .map(|&s| *per_strip[s].get(&d).unwrap_or(&0))
                .sum::<u32>()
        };
        let mine = rows(offset);
        let exact = exactness(offset);
        let rival = groups
            .iter()
            .filter(|g| (g.0 - offset).abs() > 1 && !exact.clearly_beats(exactness(g.0)))
            .map(|g| rows(g.0))
            .max()
            .unwrap_or(0);
        if f64::from(rival) > f64::from(mine) * 0.8 {
            return Err(Miss::Lost);
        }
    }
    let same = |y: usize| {
        let equal = moving.iter().filter(|&&s| last[s][y] == next[s][y]).count();
        equal * 20 >= moving.len() * 19
    };
    let head = (0..h).take_while(|&y| same(y)).count();
    let tail = (0..h - head).take_while(|&y| same(h - 1 - y)).count();
    let overlap: Vec<usize> = (head.max(1)..h - tail)
        .filter(|&y| {
            let from = y as i64 + offset;
            from > head as i64 && from < (h - tail) as i64
        })
        .collect();
    let rate = |(hit, total): (u64, u64)| {
        if total == 0 {
            1.0
        } else {
            hit as f64 / total as f64
        }
    };
    let mut support = rate(pair.support(&moving, &overlap));
    if support < 0.6 {
        let playing = longest_run(&overlap, |y| !pair.row_lines_up(y, &moving));
        let around = [&overlap[..playing.start], &overlap[playing.end..]].concat();
        let evidence = pair.support(&moving, &around);
        support = rate(evidence);
        if support < PLAYING_SUPPORT || evidence.0 < PLAYING_EVIDENCE {
            return Err(Miss::Lost);
        }
    }
    let kinds = kinds(head..h - tail);
    let is = |wanted: Strip| kinds.iter().map(|kind| *kind == wanted).collect();
    let edge = unmatched_rows(last, next, offset, offset > 0, &moving).min(h / 8);
    let inside = if offset > 0 {
        head..h - tail.max(edge)
    } else {
        head.max(edge)..h - tail
    };
    let slid = |s: usize| {
        best[s]
            .filter(|(d, c)| *c > stay(s) && d.signum() == offset.signum())
            .map_or(0, |(d, _)| d)
    };
    Ok(Match {
        offset,
        head: head as u32,
        tail: tail as u32,
        edge: edge as u32,
        fixed: is(Strip::Fixed),
        followed: (0..strips)
            .map(|s| textured[s] && kinds[s] == Strip::Moving)
            .collect(),
        held: (0..strips).map(|s| pair.held(s, head..h - tail)).collect(),
        pinned: (0..strips)
            .map(|s| pair.pinned(s, inside.clone()))
            .collect(),
        slid: (0..strips).map(slid).collect(),
        support,
    })
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Push {
    Grew,
    Placed,
    Still,
    Blank,
    Lost,
    Capped,
}

type Counts = HashMap<[u8; 4], u32>;

fn strip_counts(image: &RgbaImage, axis: Axis, s: u32) -> Counts {
    let n = length(image, axis);
    let (c0, c1) = strip_span(length(image, other(axis)), strip_count(image, axis), s);
    let mut counts = Counts::new();
    for p in (0..n).step_by((n / 256).max(1) as usize) {
        for c in c0..c1 {
            *counts.entry(pixel(image, axis, p, c).0).or_default() += 1;
        }
    }
    counts
}

fn commonest(counts: impl IntoIterator<Item = ([u8; 4], u32)>) -> Option<Rgba<u8>> {
    counts
        .into_iter()
        .max_by(|a, b| a.1.cmp(&b.1).then(b.0.cmp(&a.0)))
        .map(|(colour, _)| Rgba(colour))
}

fn strip_colour(first: &RgbaImage, next: &RgbaImage, axis: Axis, s: u32) -> Rgba<u8> {
    let (before, after) = (strip_counts(first, axis, s), strip_counts(next, axis, s));
    let in_both = before
        .iter()
        .filter_map(|(colour, &count)| Some((*colour, count.min(*after.get(colour)?))));
    commonest(in_both)
        .or_else(|| commonest(before.iter().map(|(colour, &count)| (*colour, count))))
        .unwrap_or(Rgba([0, 0, 0, 255]))
}

fn unmatched_rows(
    reference: &[Vec<u64>],
    next: &[Vec<u64>],
    offset: i64,
    at_end: bool,
    moving: &[usize],
) -> usize {
    let h = reference.first().map_or(0, Vec::len);
    let lines_up = |y: usize| {
        let from = y as i64 - offset;
        (0..h as i64).contains(&from) && {
            let from = from as usize;
            let equal = moving
                .iter()
                .filter(|&&s| reference[s][y] == next[s][from])
                .count();
            equal * 20 >= moving.len() * 19
        }
    };
    if at_end {
        (0..h).rev().take_while(|&y| !lines_up(y)).count()
    } else {
        (0..h).take_while(|&y| !lines_up(y)).count()
    }
}

fn corner_rows(image: &RgbaImage, axis: Axis, at_end: bool) -> u32 {
    let n = length(image, axis);
    let cross = length(image, other(axis));
    if n == 0 || cross < 2 {
        return 0;
    }
    let sides = [0, cross - 1];
    let mut modes = vec![];
    for c in sides {
        let mut counts: HashMap<[u8; 4], u32> = HashMap::new();
        for p in 0..n {
            *counts.entry(pixel(image, axis, p, c).0).or_default() += 1;
        }
        let Some((colour, count)) = counts.into_iter().max_by_key(|(_, count)| *count) else {
            return 0;
        };
        if count * 4 < n * 3 {
            return 0;
        }
        modes.push(colour);
    }
    let off = |p: u32| {
        sides
            .iter()
            .zip(&modes)
            .any(|(&c, mode)| pixel(image, axis, p, c).0 != *mode)
    };
    let rows = if at_end {
        (0..n).rev().take_while(|&p| off(p)).count()
    } else {
        (0..n).take_while(|&p| off(p)).count()
    };
    (rows as u32).min(n / 8)
}

fn place(dst: &mut RgbaImage, src: &RgbaImage, axis: Axis, from: i64, to: i64, at: i64) {
    if to <= from {
        return;
    }
    let cross = length(src, other(axis));
    let (x, y, w, h) = if axis == Axis::Vertical {
        (0, from as u32, cross, (to - from) as u32)
    } else {
        (from as u32, 0, (to - from) as u32, cross)
    };
    let part = imageops::crop_imm(src, x, y, w, h).to_image();
    let (dx, dy) = if axis == Axis::Vertical {
        (0, at)
    } else {
        (at, 0)
    };
    imageops::replace(dst, &part, dx, dy);
}

fn fill(dst: &mut RgbaImage, axis: Axis, along: (i64, i64), across: (u32, u32), colour: Rgba<u8>) {
    let n = i64::from(length(dst, axis));
    for p in along.0.max(0)..along.1.min(n) {
        for c in across.0..across.1 {
            let (x, y) = if axis == Axis::Vertical {
                (c, p as u32)
            } else {
                (p as u32, c)
            };
            dst.put_pixel(x, y, colour);
        }
    }
}

const BAR_WIDEST: u32 = 40;
const BAR_NARROWEST: u32 = 4;
const BAR_ENDS: u32 = 24;

struct Bar {
    width: u32,
    ends: u32,
    track: Vec<Rgba<u8>>,
}

fn thumb_starts_outside(
    last: &RgbaImage,
    next: &RgbaImage,
    x: u32,
    inside: std::ops::Range<u32>,
    (back, front): (u32, u32),
) -> bool {
    let h = next.height();
    let shade = |y: u32| next.get_pixel(x, y).0.cmp(&last.get_pixel(x, y).0);
    if shade(back) != shade(front) {
        return false;
    }
    let other_end =
        |rows: std::ops::Range<u32>| rows.filter(|&y| shade(y) == shade(back).reverse()).count();
    let (above, below) = (other_end(0..inside.start), other_end(inside.end..h));
    let (behind, ahead, left, right) = if back <= front {
        (above, below, back, h - front)
    } else {
        (below, above, h - back, front)
    };
    behind > ahead || (behind == ahead && right > left)
}

fn scrollbar(last: &RgbaImage, next: &RgbaImage, m: &Match) -> Option<Bar> {
    let (w, h) = next.dimensions();
    let (from, to) = (m.head.max(BAR_ENDS), h.saturating_sub(m.tail.max(BAR_ENDS)));
    let differs = |x: u32, offset: i64| {
        (from..to)
            .filter(|&y| {
                let above = i64::from(y) + offset;
                (i64::from(from)..i64::from(to)).contains(&above)
                    && last.get_pixel(x, above as u32) != next.get_pixel(x, y)
            })
            .count()
    };
    let mut width = 0;
    let mut held = 0;
    for x in (w.saturating_sub(BAR_WIDEST.min(w / 4))..w).rev() {
        let (stayed, moved) = (differs(x, 0), differs(x, m.offset));
        if stayed > moved || stayed * 2 > (to - from.min(to)) as usize {
            break;
        }
        if stayed > 0 && moved > stayed {
            held += 1;
            width = w - x;
        }
    }
    if held < BAR_NARROWEST {
        return None;
    }
    let columns = w - width..w;
    let changed =
        |x: u32| (from..to).filter(move |&y| last.get_pixel(x, y) != next.get_pixel(x, y));
    let ends = |x: u32| {
        let (top, bottom) = (changed(x).next()?, changed(x).next_back()?);
        Some(if m.offset > 0 {
            (top, bottom)
        } else {
            (bottom, top)
        })
    };
    let starts_outside = columns
        .clone()
        .filter(|&x| {
            ends(x).is_some_and(|ends| thumb_starts_outside(last, next, x, from..to, ends))
        })
        .count();
    let starts_outside = starts_outside * 2 > width as usize;
    let track = columns
        .map(|x| match ends(x) {
            Some((_, front)) if starts_outside => *last.get_pixel(x, front),
            Some((back, _)) => *next.get_pixel(x, back),
            None => *next.get_pixel(x, h / 2),
        })
        .collect();
    Some(Bar {
        width,
        ends: width.min(h / 4),
        track,
    })
}

const SIDEWAYS_LEAD: f64 = 0.1;
const SIDEWAYS_SUPPORT: f64 = 0.95;
const OUTLINE: usize = 2;

enum Blank {
    Unknown,
    Moved(Match),
}

struct Sides {
    colours: Vec<Rgba<u8>>,
    fixed_seen: Vec<bool>,
    followed: Vec<bool>,
    filled: Vec<bool>,
    held: Vec<bool>,
    spans: Vec<Option<Rows>>,
    page: Rows,
    unsure: Option<(Rows, i64)>,
    start: Vec<Vec<u64>>,
    first: RgbaImage,
}

impl Sides {
    fn choose_colours(&mut self, axis: Axis, next: &RgbaImage, m: &Match) {
        for (s, colour) in self.colours.iter_mut().enumerate() {
            if m.fixed.get(s) == Some(&true) && !self.fixed_seen[s] {
                *colour = strip_colour(&self.first, next, axis, s as u32);
            }
        }
    }

    fn is_fixed(&self, s: usize) -> bool {
        self.fixed_seen[s] && !self.followed[s]
    }

    fn widen(&mut self, s: usize, rows: Rows) {
        let (from, to) = self.spans[s].unwrap_or(rows);
        self.spans[s] = Some((from.min(rows.0), to.max(rows.1)));
    }

    fn new_rows(
        &self,
        last: &[Vec<u64>],
        next: &[Vec<u64>],
        m: &Match,
        rows: Rows,
        strips: usize,
    ) -> Option<Rows> {
        let seen = i64::from(m.head)..last[0].len() as i64 - i64::from(m.tail);
        if seen.is_empty() {
            return None;
        }
        let found: Vec<Option<Rows>> = (0..strips)
            .map(|s| {
                let (top, bottom) = self.spans[s].filter(|_| self.is_fixed(s))?;
                let is_new = |y: &i64| {
                    let from = y + m.slid[s];
                    let was = from.clamp(seen.start, seen.end - 1) as usize;
                    !(top..bottom).contains(&from)
                        && ![last[s][was], self.start[s][was]].contains(&next[s][*y as usize])
                };
                let first = (rows.0..rows.1).find(is_new)?;
                Some((first, (rows.0..rows.1).rfind(is_new)? + 1))
            })
            .collect();
        found
            .windows(2)
            .filter_map(|pair| {
                let (a, b) = pair[0].zip(pair[1])?;
                Some((a.0.min(b.0), a.1.max(b.1)))
            })
            .reduce(|a, b| (a.0.min(b.0), a.1.max(b.1)))
    }
}

pub struct Stitcher {
    pub image: RgbaImage,
    last: RgbaImage,
    last_sigs: [Option<Vec<Vec<u64>>>; 2],
    pub(crate) axis: Option<Axis>,
    pub(crate) reverse: Option<bool>,
    pub capped: bool,
    pub(crate) limit: u32,
    first: Option<RgbaImage>,
    pos: i64,
    lo: i64,
    first_span: (i64, i64),
    header: Option<u32>,
    footer: Option<u32>,
    start_frame: (Arc<RgbaImage>, i64),
    end_frame: (Arc<RgbaImage>, i64),
    sides: Option<Sides>,
    bar: Option<Bar>,
    margins: Option<(u32, u32)>,
    blank_steps: Vec<i64>,
    pub(crate) offset: i64,
}
impl Stitcher {
    pub fn new(first: RgbaImage) -> Self {
        let capped = first.width() >= MAX_LENGTH || first.height() >= MAX_LENGTH;
        let image = imageops::crop_imm(
            &first,
            0,
            0,
            first.width().min(MAX_LENGTH),
            first.height().min(MAX_LENGTH),
        )
        .to_image();
        let shared = Arc::new(first.clone());
        Self {
            image,
            start_frame: (shared.clone(), 0),
            end_frame: (shared, 0),
            last: first.clone(),
            last_sigs: [None, None],
            axis: None,
            reverse: None,
            capped,
            limit: MAX_LENGTH,
            first: Some(first),
            pos: 0,
            lo: 0,
            first_span: (0, 0),
            header: None,
            footer: None,
            sides: None,
            bar: None,
            margins: None,
            blank_steps: vec![],
            offset: 0,
        }
    }
    #[cfg(test)]
    pub fn push(&mut self, next: RgbaImage) -> bool {
        self.push_with_hint(next, None) == Push::Grew
    }
    pub(crate) fn moving_length(&self) -> u32 {
        let (head, tail) = self.margins.unwrap_or_default();
        length(&self.last, self.axis.unwrap_or(Axis::Vertical)).saturating_sub(head + tail)
    }
    pub fn push_with_hint(&mut self, next: RgbaImage, hint: Option<i64>) -> Push {
        if self.capped {
            return Push::Capped;
        }
        if next.dimensions() != self.last.dimensions() {
            return Push::Lost;
        }
        let same = next == self.last;
        let mut hashed = None;
        if let Some(axis) = self.axis {
            let next_sig = signatures(&next, axis);
            match self.across_blank(axis, &next, &next_sig, hint) {
                Some(Blank::Unknown) => {
                    self.blank_steps.extend(hint);
                    return Push::Blank;
                }
                Some(Blank::Moved(m)) => return self.join_blank(axis, next, next_sig, &m),
                None => hashed = Some(next_sig),
            }
        }
        if same {
            return Push::Still;
        }
        let axes = match self.axis {
            Some(axis) => vec![axis],
            None => vec![Axis::Vertical, Axis::Horizontal],
        };
        let hint_axis = self.axis.unwrap_or(Axis::Vertical);
        let mut best: Option<(Axis, Match, Vec<Vec<u64>>)> = None;
        let mut still = false;
        for axis in axes {
            let last = &self.last;
            let last_sig =
                self.last_sigs[axis as usize].get_or_insert_with(|| signatures(last, axis));
            let next_sig = hashed.take().unwrap_or_else(|| signatures(&next, axis));
            let needed = match &best {
                _ if axis == hint_axis => 0.0,
                Some(_) if hint.is_some() => break,
                Some((_, down, _)) => down.support + SIDEWAYS_LEAD,
                None if hint.is_some() => SIDEWAYS_SUPPORT,
                None => 0.0,
            };
            match estimate(last_sig, &next_sig, hint.filter(|_| axis == hint_axis)) {
                Ok(m) if m.offset != 0 => {
                    if m.support >= needed {
                        best = Some((axis, m, next_sig));
                    }
                }
                Ok(_) | Err(Miss::Still) => still = true,
                Err(Miss::Lost) => {}
            }
        }
        let Some((axis, m, next_sig)) = best else {
            return if still { Push::Still } else { Push::Lost };
        };
        if self.axis.is_none() {
            self.axis = Some(axis);
            self.reverse = Some(m.offset < 0);
            self.first_span = (0, i64::from(length(&self.last, axis)));
            let first = self.first.take().unwrap_or_else(|| self.last.clone());
            let n = strip_count(&first, axis) as usize;
            self.sides = Some(Sides {
                colours: vec![Rgba([0, 0, 0, 255]); n],
                fixed_seen: vec![false; n],
                followed: vec![false; n],
                filled: vec![false; n],
                held: vec![false; n],
                spans: vec![None; n],
                page: (i64::MIN, i64::MAX),
                unsure: None,
                start: signatures(&first, axis),
                first,
            });
        }
        self.join(axis, next, next_sig, &m)
    }

    fn join(&mut self, axis: Axis, next: RgbaImage, next_sig: Vec<Vec<u64>>, m: &Match) -> Push {
        if axis == Axis::Vertical && self.bar.is_none() {
            self.bar = scrollbar(&self.last, &next, m);
        }
        self.settle_sides(axis, &next_sig, m);
        if let Some(sides) = &mut self.sides {
            sides.choose_colours(axis, &next, m);
        }
        let grew = self.compose(axis, &next, &next_sig, m);
        self.offset = m.offset;
        let (head, tail) = self.margins.unwrap_or((m.head, m.tail));
        self.margins = Some((head.min(m.head), tail.min(m.tail)));
        self.blank_steps.clear();
        self.last = next;
        self.last_sigs = [None, None];
        self.last_sigs[axis as usize] = Some(next_sig);
        if grew {
            Push::Grew
        } else if self.capped {
            Push::Capped
        } else {
            Push::Placed
        }
    }

    fn join_blank(
        &mut self,
        axis: Axis,
        next: RgbaImage,
        next_sig: Vec<Vec<u64>>,
        m: &Match,
    ) -> Push {
        let last = self.last.clone();
        let last_sig = signatures(&last, axis);
        for offset in std::mem::take(&mut self.blank_steps) {
            self.compose(
                axis,
                &last,
                &last_sig,
                &Match {
                    offset,
                    ..m.clone()
                },
            );
            if self.capped {
                return Push::Capped;
            }
        }
        self.join(axis, next, next_sig, m)
    }

    fn across_blank(
        &mut self,
        axis: Axis,
        view: &RgbaImage,
        next: &[Vec<u64>],
        hint: Option<i64>,
    ) -> Option<Blank> {
        let image = &self.last;
        let corners = [false, true].map(|at_end| {
            corner_rows(image, axis, at_end).min(corner_rows(view, axis, at_end)) as usize
        });
        let last = self.last_sigs[axis as usize].get_or_insert_with(|| signatures(image, axis));
        let sides = self.sides.as_ref()?;
        let strips = last.len();
        let h = last.first().map_or(0, Vec::len);
        if next.len() != strips || sides.fixed_seen.len() != strips {
            return None;
        }
        let fixed: Vec<bool> = (0..strips)
            .map(|s| sides.fixed_seen[s] && !sides.followed[s])
            .collect();
        let held = |s: usize| fixed[s] || sides.held[s];
        let few_changes = |sig: &[u64]| sig.windows(2).filter(|row| row[0] != row[1]).count() <= 4;
        let scrollbar = |s: usize| {
            (s == 0 || s + 2 >= strips) && few_changes(&last[s]) && few_changes(&next[s])
        };
        let page: Vec<usize> = (0..strips).filter(|&s| !held(s) && !scrollbar(s)).collect();
        let [first, end] = corners.map(|corner| corner.max(OUTLINE).min(h / 2));
        let end = h - end;
        let (head, tail) = self.margins?;
        let plain = |from: usize, to: usize| page.iter().all(|&s| last[s][from] == last[s][to]);
        let mut lo = first.max((head as usize).min(h / 2));
        while lo > first && plain(lo - 1, lo) {
            lo -= 1;
        }
        let mut hi = end.min(h - (tail as usize).min(h / 2));
        while hi < end && plain(hi, hi - 1) {
            hi += 1;
        }
        let (head, tail) = (head.min(lo as u32), tail.min((h - hi) as u32));
        if page.is_empty() || hi < lo + h / 2 {
            return None;
        }
        let forward = match hint {
            Some(hint) => hint > 0,
            None => self.reverse == Some(false),
        };
        let empty = if forward { hi - 1 } else { lo };
        let drawn =
            |sig: &[Vec<u64>], y: &usize| page.iter().any(|&s| sig[s][*y] != last[s][empty]);
        let from_start = |sig| {
            (lo..hi)
                .rev()
                .find(|y| drawn(sig, y))
                .map_or(0, |y| y + 1 - lo)
        };
        let from_end = |sig| (lo..hi).find(|y| drawn(sig, y)).map_or(0, |y| hi - y);
        let least = if forward {
            from_start(last).max(from_end(next))
        } else {
            from_end(last).max(from_start(next))
        };
        if least * 2 > hi - lo {
            return None;
        }
        let least = least as i64;
        let offset = match hint {
            Some(_) if least == 0 => return Some(Blank::Unknown),
            Some(hint) => hint.abs().max(least),
            None if least == 0 => return None,
            None => least,
        };
        Some(Blank::Moved(Match {
            offset: if forward { offset } else { -offset },
            head,
            tail,
            edge: 0,
            fixed,
            followed: vec![false; strips],
            held: vec![None; strips],
            pinned: vec![None; strips],
            slid: vec![0; strips],
            support: 1.0,
        }))
    }

    fn compose(&mut self, axis: Axis, next: &RgbaImage, next_sig: &[Vec<u64>], m: &Match) -> bool {
        let n = i64::from(length(next, axis));
        let cross = length(next, other(axis));
        let old_pos = self.pos;
        let new_pos = old_pos + m.offset;
        self.pos = new_pos;
        let lo = self.lo;
        let hi = lo + i64::from(length(&self.image, axis));
        let limit = i64::from(self.limit);
        let moving: Vec<usize> = (0..m.fixed.len()).filter(|&s| !m.fixed[s]).collect();
        let edge = |(frame, pos): &(Arc<RgbaImage>, i64), at_end: bool| {
            let rows = if *pos == old_pos {
                m.edge
            } else {
                let sig = signatures(frame, axis);
                let unmatched = unmatched_rows(&sig, next_sig, new_pos - pos, at_end, &moving);
                (unmatched as u32).min(length(frame, axis) / 8)
            };
            i64::from(rows.max(corner_rows(frame, axis, at_end)))
        };

        let added: (i64, i64) = if new_pos + n > hi {
            let tail = i64::from(m.tail);
            let mut footer = i64::from(self.footer.unwrap_or(m.tail));
            if self.end_frame.1 + n == hi {
                let inside = hi - new_pos - i64::from(m.head);
                footer = footer.max(edge(&self.end_frame, true).min(inside));
            }
            let content_end = hi - footer;
            self.first_span.1 = self.first_span.1.min(content_end);
            let new_len = (new_pos + n - lo).min(limit);
            if new_len <= hi - lo {
                self.capped = true;
                return false;
            }
            let end = lo + new_len;
            self.capped = new_len >= limit;
            let (w, h) = dims(axis, cross, new_len as u32);
            let mut out = RgbaImage::new(w, h);
            imageops::replace(&mut out, &self.image, 0, 0);
            let from = (content_end - new_pos).max(0);
            let to = end - tail - new_pos;
            place(&mut out, next, axis, from, to, new_pos + from - lo);
            if tail > 0 {
                place(&mut out, next, axis, n - tail, n, end - tail - lo);
            }
            self.footer = Some(m.tail);
            self.end_frame = (Arc::new(next.clone()), new_pos);
            self.image = out;
            (content_end, end)
        } else if new_pos < lo {
            let head = i64::from(m.head);
            let mut header = i64::from(self.header.unwrap_or(m.head));
            if self.start_frame.1 == lo {
                let inside = new_pos + n - i64::from(m.tail) - lo;
                header = header.max(edge(&self.start_frame, false).min(inside));
            }
            let content_start = lo + header;
            self.first_span.0 = self.first_span.0.max(content_start);
            let new_len = (hi - new_pos).min(limit);
            if new_len <= hi - lo {
                self.capped = true;
                return false;
            }
            let start = hi - new_len;
            self.capped = new_len >= limit;
            let (w, h) = dims(axis, cross, new_len as u32);
            let mut out = RgbaImage::new(w, h);
            let shift = lo - start;
            let (dx, dy) = if axis == Axis::Vertical {
                (0, shift)
            } else {
                (shift, 0)
            };
            imageops::replace(&mut out, &self.image, dx, dy);
            let from = start + head - new_pos;
            let to = (content_start - new_pos).min(n);
            place(&mut out, next, axis, from, to, head);
            if head > 0 {
                place(&mut out, next, axis, 0, head, 0);
            }
            self.header = Some(m.head);
            self.start_frame = (Arc::new(next.clone()), new_pos);
            self.lo = start;
            self.image = out;
            (start, content_start)
        } else {
            self.record_sides(m, None, next_sig);
            return false;
        };
        self.record_sides(m, Some(added), next_sig);
        self.clear_bar();
        true
    }

    fn clear_bar(&mut self) {
        let Some(bar) = &self.bar else { return };
        let (w, h) = self.image.dimensions();
        let ends = i64::from(bar.ends);
        let (first_top, first_end) = (self.first_span.0 - self.lo, self.first_span.1 - self.lo);
        let first_end = first_end.min(i64::from(h));
        let left = w.saturating_sub(bar.width);
        let kept = |row: i64| {
            let middle = bar.width / 2;
            let plain = u32::try_from(row).is_ok_and(|row| {
                row < h && *self.image.get_pixel(left + middle, row) == bar.track[middle as usize]
            });
            if plain { ends } else { 0 }
        };
        let (top, bottom) = (kept(ends), kept(i64::from(h) - ends - 1));
        let h = i64::from(h);
        let above = (first_top > 0).then_some((top, first_top + ends));
        let below = (first_end < h).then_some((first_end - ends, h - bottom));
        for (x, colour) in (left..w).zip(&bar.track) {
            for (from, to) in above.into_iter().chain(below) {
                for y in from.max(0)..to {
                    self.image.put_pixel(x, y as u32, *colour);
                }
            }
        }
    }

    fn settle_sides(&mut self, axis: Axis, next: &[Vec<u64>], m: &Match) {
        let Some(last) = &self.last_sigs[axis as usize] else {
            return;
        };
        let Some(sides) = self.sides.as_mut() else {
            return;
        };
        let Some((rows, pos)) = sides.unsure.take() else {
            return;
        };
        let seen = i64::from(m.head).max(1)..last[0].len() as i64 - i64::from(m.tail);
        let (mut stayed, mut moved, mut hidden) = (0u32, 0u32, 0u32);
        let mut marks: Vec<Option<Rows>> = vec![None; last.len()];
        for s in (0..last.len()).filter(|&s| sides.is_fixed(s)) {
            let row = |sig: &[Vec<u64>], y: i64| (sig[s][y as usize - 1], sig[s][y as usize]);
            for y in rows.0.max(1)..rows.1 {
                let mark = row(last, y);
                let to = y - m.offset;
                if mark.0 == mark.1 {
                    continue;
                }
                if !seen.contains(&to) {
                    hidden += 1;
                    continue;
                }
                stayed += u32::from(row(next, y) == mark);
                moved += u32::from(
                    (to - 1..=to + 1).any(|to| seen.contains(&to) && row(next, to) == mark),
                );
                marks[s] = Some((marks[s].map_or(y, |(first, _)| first), y));
            }
        }
        if moved > stayed || (hidden > 0 && marks.iter().all(Option::is_none)) {
            return;
        }
        for (s, mark) in marks.iter().enumerate() {
            if let Some(mark) = mark
                && (stayed > 0 || mark.1 - mark.0 > OUTLINE as i64)
            {
                sides.widen(s, *mark);
            }
        }
        if sides.page.1 == pos + rows.0 {
            sides.page.1 = i64::MAX;
        } else {
            sides.page.0 = i64::MIN;
        }
        let cross = length(&self.image, other(axis));
        let at = pos - self.lo;
        for s in (0..last.len()).filter(|&s| sides.is_fixed(s)) {
            let span = strip_span(cross, last.len() as u32, s as u32);
            let along = (rows.0 + at, rows.1 + at);
            fill(&mut self.image, axis, along, span, sides.colours[s]);
        }
    }

    fn record_sides(&mut self, m: &Match, added: Option<Rows>, next: &[Vec<u64>]) {
        let Some(axis) = self.axis else { return };
        let Some(last) = &self.last_sigs[axis as usize] else {
            return;
        };
        let Some(sides) = self.sides.as_mut() else {
            return;
        };
        if sides.colours.len() != m.fixed.len() {
            return;
        }
        let all_sides = sides.page == (i64::MIN, i64::MAX);
        for s in 0..m.fixed.len() {
            if m.fixed[s] {
                sides.fixed_seen[s] = true;
                if let Some(rows) = m.pinned[s].filter(|_| all_sides) {
                    sides.widen(s, rows);
                }
            } else if m.followed[s] {
                sides.followed[s] = true;
            }
            if let Some(held) = m.held[s] {
                sides.held[s] = held;
            }
        }
        let cross = length(&self.image, other(axis));
        let strips = sides.colours.len() as u32;
        let lo = self.lo;
        let pos = self.pos;
        let (f0, f1) = self.first_span;
        let len = i64::from(length(&self.image, axis));
        let forward = m.offset > 0;
        let page = sides.page;
        let begun = if forward {
            page.1 < i64::MAX
        } else {
            page.0 > i64::MIN
        };
        if let Some((a, b)) = added.filter(|_| !begun) {
            let n = next[0].len() as i64;
            let inside = if forward {
                (0, n - i64::from(m.tail.max(m.edge)))
            } else {
                (i64::from(m.head.max(m.edge)), n)
            };
            let rows = shared((a - pos, b - pos), inside);
            let beside_bar = if axis == Axis::Vertical {
                (cross - BAR_WIDEST.min(cross / 4)) * strips / cross
            } else {
                strips
            };
            if let Some(new) = sides.new_rows(last, next, m, rows, beside_bar as usize) {
                if forward {
                    sides.page.1 = pos + new.0;
                    sides.unsure = Some(((new.0, rows.1), pos));
                } else {
                    sides.page.0 = pos + new.1;
                    sides.unsure = Some(((rows.0, new.1), pos));
                }
            }
        }
        for s in 0..sides.colours.len() {
            if !sides.is_fixed(s) {
                continue;
            }
            let span = strip_span(cross, strips, s as u32);
            let colour = sides.colours[s];
            let mut ranges: Vec<Rows> = if sides.filled[s] {
                match added {
                    Some((a, b)) => vec![(a.max(f1), b), (a, b.min(f0))],
                    None => vec![],
                }
            } else {
                vec![(lo, f0), (f1, lo + len)]
            };
            for range in &mut ranges {
                *range = shared(*range, sides.page);
            }
            let covered = if begun {
                let kept = if m.fixed[s] {
                    sides.spans[s]
                } else {
                    m.pinned[s]
                };
                sides.spans[s].zip(kept).map(|(all, now)| shared(all, now))
            } else {
                sides.spans[s].map(|(top, bottom)| (top - m.slid[s], bottom - m.slid[s]))
            };
            if let Some(((top, bottom), added)) = covered.zip(added) {
                ranges.push(shared((pos + top, pos + bottom), added));
            }
            for (a, b) in ranges {
                if b > a {
                    fill(&mut self.image, axis, (a - lo, b - lo), span, colour);
                }
            }
            sides.filled[s] = true;
        }
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    pub(crate) fn frame(axis: Axis, offset: u32, sticky: bool) -> RgbaImage {
        let (w, h) = if axis == Axis::Vertical {
            (24, 80)
        } else {
            (80, 24)
        };
        RgbaImage::from_fn(w, h, |x, y| {
            let p = if axis == Axis::Vertical { y } else { x };
            let c = if axis == Axis::Vertical { x } else { y };
            let v = if sticky && !(5..75).contains(&p) {
                p
            } else {
                p + offset
            };
            image::Rgba([
                ((v * 37 + c * 13) % 251) as u8,
                ((v * 71 + c * 7) % 253) as u8,
                ((v * 19 + c * 41) % 255) as u8,
                255,
            ])
        })
    }
    fn page(v: u32, c: u32) -> Rgba<u8> {
        Rgba([
            ((v * 37 + c * 13) % 251) as u8,
            ((v * 71 + c * 7) % 253) as u8,
            ((v * 19 + c * 41) % 255) as u8,
            255,
        ])
    }
    fn sidebar(x: u32, y: u32) -> Rgba<u8> {
        if y % 6 < 2 && !x.is_multiple_of(3) {
            Rgba([((y * 11 + x * 5) % 200) as u8, 40, 90, 255])
        } else {
            Rgba([240, 240, 245, 255])
        }
    }
    fn docs(offset: u32) -> RgbaImage {
        RgbaImage::from_fn(96, 120, |x, y| {
            if x < 24 {
                sidebar(x, y)
            } else {
                page(y + offset, x)
            }
        })
    }

    #[test]
    fn offsets_axes_and_sticky_edges() {
        for axis in [Axis::Vertical, Axis::Horizontal] {
            for sticky in [false, true] {
                let mut s = Stitcher::new(frame(axis, 0, sticky));
                assert!(!s.push(frame(axis, 0, sticky)));
                assert!(s.push(frame(axis, 13, sticky)));
                assert_eq!(length(&s.image, axis), 93);
                assert!(s.push(frame(axis, 32, sticky)));
                assert_eq!(length(&s.image, axis), 112);
                let expected = frame(axis, 32, sticky);
                assert_eq!(
                    pixel(&s.image, axis, 111, 10),
                    pixel(&expected, axis, 79, 10)
                );
                assert!(!s.push(RgbaImage::new(2, 2)));
            }
        }
    }
    #[test]
    fn reverse_motion_prepends_in_reading_order() {
        for axis in [Axis::Vertical, Axis::Horizontal] {
            let mut s = Stitcher::new(frame(axis, 32, false));
            assert!(s.push(frame(axis, 13, false)));
            assert!(s.push(frame(axis, 0, false)));
            assert_eq!(length(&s.image, axis), 112);
            assert_eq!(
                pixel(&s.image, axis, 0, 10),
                pixel(&frame(axis, 0, false), axis, 0, 10)
            );
        }
    }
    #[test]
    fn cap_waits_without_growing() {
        let mut s = Stitcher::new(frame(Axis::Vertical, 0, false));
        s.limit = 90;
        assert!(s.push(frame(Axis::Vertical, 20, false)));
        assert_eq!(s.image.height(), 90);
        assert!(s.capped);
        assert!(!s.push(frame(Axis::Vertical, 30, false)));
    }
    #[test]
    fn partial_cap_retains_one_footer() {
        let mut s = Stitcher::new(frame(Axis::Vertical, 0, true));
        s.limit = 90;
        assert!(s.push(frame(Axis::Vertical, 20, true)));
        assert_eq!(s.image.height(), 90);
        for p in 0..5 {
            assert_eq!(
                s.image.get_pixel(10, 85 + p),
                frame(Axis::Vertical, 20, true).get_pixel(10, 75 + p)
            );
        }
    }
    #[test]
    fn ambiguous_repeating_rows_are_not_guessed() {
        let pattern = |offset| {
            RgbaImage::from_fn(24, 80, |_, y| {
                let v = (((y + offset) % 8) * 30) as u8;
                image::Rgba([v, v, v, 255])
            })
        };
        let mut s = Stitcher::new(pattern(0));
        assert!(!s.push(pattern(3)));
        assert_eq!(s.image.height(), 80);
    }
    #[test]
    fn unrelated_frames_do_not_poison_reference() {
        let mut s = Stitcher::new(frame(Axis::Vertical, 0, false));
        assert!(!s.push(RgbaImage::from_pixel(
            24,
            80,
            image::Rgba([255, 255, 255, 255])
        )));
        assert!(s.push(frame(Axis::Vertical, 10, false)));
    }
    fn panes(left: u32, a: u32, b: u32) -> RgbaImage {
        RgbaImage::from_fn(96, 120, |x, y| {
            if x < left {
                page(y + a, x)
            } else {
                page(y + b + 1000, x)
            }
        })
    }
    #[test]
    fn the_step_asked_for_breaks_a_tie_between_two_panes() {
        for hint in [20, 40] {
            let mut s = Stitcher::new(panes(48, 0, 0));
            assert_eq!(s.push_with_hint(panes(48, 20, 40), Some(hint)), Push::Grew);
            assert_eq!(s.image.height(), 120 + hint as u32, "hint {hint}");
        }
    }
    #[test]
    fn the_step_asked_for_does_not_outvote_a_larger_pane() {
        let mut s = Stitcher::new(panes(12, 0, 0));
        assert_eq!(s.push_with_hint(panes(12, 20, 40), Some(20)), Push::Grew);
        assert_eq!(s.image.height(), 160);
    }

    #[test]
    fn a_fixed_sidebar_does_not_block_the_page() {
        let mut s = Stitcher::new(docs(0));
        for step in 1..=4 {
            assert_eq!(s.push_with_hint(docs(step * 40), Some(40)), Push::Grew);
        }
        assert_eq!(s.image.height(), 120 + 160);
        for y in 0..s.image.height() {
            assert_eq!(*s.image.get_pixel(60, y), page(y, 60), "row {y}");
        }
    }
    #[test]
    fn a_fixed_sidebar_shows_once_at_the_top() {
        let mut s = Stitcher::new(docs(0));
        for step in 1..=3 {
            assert!(s.push(docs(step * 40)));
        }
        for y in 0..120 {
            assert_eq!(*s.image.get_pixel(4, y), sidebar(4, y));
        }
        for y in 120..s.image.height() {
            assert_eq!(
                *s.image.get_pixel(4, y),
                Rgba([240, 240, 245, 255]),
                "row {y}"
            );
        }
    }
    const SIDE: Rgba<u8> = Rgba([240, 240, 245, 255]);
    fn with_footer(offset: u32, side: std::ops::Range<u32>) -> RgbaImage {
        let pushed = (side.end + offset).saturating_sub(500);
        RgbaImage::from_fn(240, 200, |x, y| {
            if x >= 80 || y + offset >= 500 {
                page(y + offset, x)
            } else if side.contains(&(y + pushed)) {
                sidebar(x, y + pushed)
            } else {
                SIDE
            }
        })
    }
    fn assert_footer(image: &RgbaImage, step: u32) {
        assert_eq!(image.height(), 700);
        for y in 200..700 {
            for x in 0..240 {
                let wanted = if x >= 80 || y >= 500 {
                    page(y, x)
                } else {
                    SIDE
                };
                assert_eq!(
                    *image.get_pixel(x, y),
                    wanted,
                    "step {step}, row {y}, x {x}"
                );
            }
        }
    }
    #[test]
    fn a_footer_below_a_fixed_sidebar_is_kept() {
        for side in [10..80, 10..150, 0..200] {
            for step in [20, 50, 100] {
                let mut s = Stitcher::new(with_footer(0, side.clone()));
                for at in 1..=500 / step {
                    let view = with_footer(at * step, side.clone());
                    assert_eq!(s.push_with_hint(view, Some(i64::from(step))), Push::Grew);
                }
                assert_footer(&s.image, step);
            }
        }
    }
    const BANNER: Rgba<u8> = Rgba([20, 60, 120, 255]);
    fn under_header(offset: u32, side: u32) -> RgbaImage {
        RgbaImage::from_fn(240, 200, |x, y| {
            let v = y + offset;
            if v < 130 && (x < 80 || v % 9 > 3) {
                BANNER
            } else if x >= 80 {
                page(v, x)
            } else {
                let at = y - 130u32.saturating_sub(offset);
                if at < side { sidebar(x, at) } else { SIDE }
            }
        })
    }
    #[test]
    fn a_sidebars_column_is_not_filled_with_the_colour_of_a_header_scrolled_away() {
        for side in [80, 200] {
            for step in [60, 100, 130, 140] {
                let mut s = Stitcher::new(under_header(0, side));
                for at in 1..=5 {
                    assert!(s.push(under_header(at * step, side)), "{side} {step} {at}");
                }
                for y in 130..s.image.height() {
                    for x in 0..80 {
                        assert_ne!(
                            *s.image.get_pixel(x, y),
                            BANNER,
                            "{side} {step}, row {y}, x {x}"
                        );
                    }
                }
            }
        }
    }
    #[test]
    fn a_header_above_a_fixed_sidebar_is_kept_when_scrolling_up() {
        for step in [20, 50, 100] {
            let view = |at: u32| imageops::flip_vertical(&with_footer(at * step, 10..80));
            let mut s = Stitcher::new(view(0));
            for at in 1..=500 / step {
                assert_eq!(
                    s.push_with_hint(view(at), Some(-i64::from(step))),
                    Push::Grew
                );
            }
            assert_footer(&imageops::flip_vertical(&s.image), step);
        }
    }
    #[test]
    fn a_fixed_sidebar_that_changes_at_its_end_shows_once() {
        let view = |offset: u32| {
            let mut view = with_footer(offset, 10..80);
            for y in 160..185 {
                for x in 4..70 {
                    view.put_pixel(x, y, page(y + offset * 7, x));
                }
            }
            view
        };
        let mut s = Stitcher::new(view(0));
        for at in 1..=6 {
            assert_eq!(s.push_with_hint(view(at * 50), Some(50)), Push::Grew);
        }
        for y in 200..500 {
            for x in 0..80 {
                assert_eq!(*s.image.get_pixel(x, y), SIDE, "row {y}, x {x}");
            }
        }
    }
    #[test]
    fn a_fixed_sidebar_on_the_right_is_not_taken_for_a_scrollbar() {
        let mirrored = |offset: u32| imageops::flip_horizontal(&docs(offset));
        let mut s = Stitcher::new(mirrored(0));
        for step in 1..=3 {
            assert!(s.push(mirrored(step * 40)));
        }
        let w = s.image.width();
        for y in 120..s.image.height() {
            for x in 0..20 {
                assert_eq!(
                    *s.image.get_pixel(w - 1 - x, y),
                    Rgba([240, 240, 245, 255]),
                    "row {y}, {x} from the right"
                );
            }
        }
    }
    #[test]
    fn a_fixed_sidebar_beside_a_scrollbar_is_not_painted_over() {
        let mark = Rgba([20, 30, 60, 255]);
        let plain = Rgba([240, 240, 245, 255]);
        let side = |y: u32| {
            if (55..65).contains(&y) { mark } else { plain }
        };
        let view = |offset: u32| {
            RgbaImage::from_fn(160, 120, |x, y| match x {
                0..120 => page(y + offset, x),
                120..152 => side(y),
                _ if (10 + offset / 8..30 + offset / 8).contains(&y) => Rgba([193, 193, 193, 255]),
                _ => Rgba([241, 241, 241, 255]),
            })
        };
        let mut s = Stitcher::new(view(0));
        for step in 1..=4 {
            assert_eq!(s.push_with_hint(view(step * 40), Some(40)), Push::Grew);
        }
        assert_eq!(s.image.height(), 280);
        for y in 120..280 {
            for x in 120..152 {
                assert_eq!(*s.image.get_pixel(x, y), plain, "row {y}, x {x}");
            }
        }
    }
    fn margin(v: u32, x: u32) -> Rgba<u8> {
        if v < 80 {
            Rgba([20, 30, 60, 255])
        } else if (165..185).contains(&v) {
            page(v, x)
        } else {
            Rgba([255, 255, 255, 255])
        }
    }
    #[test]
    fn text_reaching_a_plain_margin_is_not_painted_over() {
        let framed = |offset: u32| {
            RgbaImage::from_fn(96, 120, |x, y| {
                if x < 72 {
                    page(y + offset, x)
                } else {
                    margin(y + offset, x)
                }
            })
        };
        let mut s = Stitcher::new(framed(0));
        for step in 1..=4 {
            assert_eq!(s.push_with_hint(framed(step * 40), Some(40)), Push::Grew);
        }
        assert_eq!(s.image.height(), 280);
        for y in 0..280 {
            for x in 72..96 {
                assert_eq!(*s.image.get_pixel(x, y), margin(y, x), "row {y}, x {x}");
            }
        }
    }
    fn scrollbar(offset: u32) -> RgbaImage {
        RgbaImage::from_fn(96, 120, |x, y| {
            if x < 90 {
                page(y + offset, x)
            } else if (92..94).contains(&x) && ((2..8).contains(&y) || (112..118).contains(&y)) {
                Rgba([(y % 6 * 10) as u8, 80, 80, 255])
            } else if (10 + offset / 8..30 + offset / 8).contains(&y) {
                Rgba([193, 193, 193, 255])
            } else {
                Rgba([241, 241, 241, 255])
            }
        })
    }
    #[test]
    fn a_scrollbars_arrows_are_not_repeated_down_the_image() {
        let mut s = Stitcher::new(scrollbar(0));
        for step in 1..=4 {
            assert_eq!(s.push_with_hint(scrollbar(step * 40), Some(40)), Push::Grew);
        }
        assert_eq!(s.image.height(), 280);
        for y in 120..280 {
            assert_ne!(s.image.get_pixel(92, y).0[1..3], [80, 80], "row {y}");
        }
        for y in 0..280 {
            assert_eq!(*s.image.get_pixel(40, y), page(y, 40), "row {y}");
        }
    }
    fn scatter(row: u32, line: u32, x: u32) -> u32 {
        let mixed = row.wrapping_mul(73_856_093)
            ^ line.wrapping_mul(19_349_663)
            ^ x.wrapping_mul(83_492_791);
        (mixed ^ (mixed >> 13)).wrapping_mul(0x9e37_79b1) >> 24 & 3
    }
    fn rows(v: u32, x: u32) -> Rgba<u8> {
        let (row, line) = (v / 33, v % 33);
        if line == 0 {
            Rgba([225, 225, 228, 255])
        } else if (11..22).contains(&line) && (20..180).contains(&x) {
            let shade = (scatter(row, line, x) * 50) as u8;
            Rgba([shade, shade, shade, 255])
        } else {
            Rgba([255, 255, 255, 255])
        }
    }
    fn windowed(offset: u32) -> RgbaImage {
        RgbaImage::from_fn(240, 400, |x, y| {
            let arrow = (3..11).contains(&(y % 385)) && (228..236).contains(&x);
            if x < 225 {
                rows(y + offset, x)
            } else if arrow {
                Rgba([80, 80, 80, 255])
            } else if (16 + offset / 9..60 + offset / 9).contains(&y) && (227..238).contains(&x) {
                Rgba([193, 193, 193, 255])
            } else {
                Rgba([241, 241, 241, 255])
            }
        })
    }
    #[test]
    fn a_plain_scrollbar_shows_once() {
        for up in [false, true] {
            let at = |step: u32| windowed(if up { 480 - step * 120 } else { step * 120 });
            let hint = if up { -120 } else { 120 };
            let mut s = Stitcher::new(at(0));
            for step in 1..=4 {
                assert_eq!(s.push_with_hint(at(step), Some(hint)), Push::Grew);
            }
            assert_eq!(s.image.height(), 880);
            let dark: Vec<u32> = (0..880)
                .filter(|&y| s.image.get_pixel(230, y).0[0] == 80)
                .collect();
            let wanted: Vec<u32> = (3..11).chain(868..876).collect();
            assert_eq!(dark, wanted, "up {up}");
            let thumb = (0..880)
                .filter(|&y| s.image.get_pixel(230, y).0[0] == 193)
                .count();
            assert_eq!(thumb, 44, "up {up}");
            for y in 0..880 {
                assert_eq!(*s.image.get_pixel(100, y), rows(y, 100), "row {y}");
            }
        }
    }
    #[test]
    fn a_scrollbars_thumb_at_the_end_of_its_track_shows_once() {
        let (thumb, track) = (Rgba([193, 193, 193, 255]), Rgba([241, 241, 241, 255]));
        let (h, step) = (400, 120);
        let mut wrong = vec![];
        for up in [false, true] {
            for (length, moved) in [(44, 2), (44, 13), (250, 13)] {
                for header in [0, 60] {
                    for gap in [0, 16] {
                        let view = |at: u32| {
                            let offset = if up { (4 - at) * step } else { at * step };
                            let top = if up {
                                h - gap - length - at * moved
                            } else {
                                gap + at * moved
                            };
                            RgbaImage::from_fn(120, h, |x, y| match x {
                                0..108 if y < header => page(y, x),
                                0..108 => page(y + offset + 500, x),
                                _ if (top..top + length).contains(&y) => thumb,
                                _ => track,
                            })
                        };
                        let hint = i64::from(step) * if up { -1 } else { 1 };
                        let mut s = Stitcher::new(view(0));
                        for at in 1..=4 {
                            assert_eq!(s.push_with_hint(view(at), Some(hint)), Push::Grew);
                        }
                        let (_, tall) = s.image.dimensions();
                        assert_eq!(tall, h + 4 * step);
                        let drawn = (0..tall)
                            .filter(|&y| *s.image.get_pixel(114, y) == thumb)
                            .count();
                        if drawn > length as usize {
                            wrong.push((up, length, moved, header, gap, drawn));
                        }
                    }
                }
            }
        }
        assert!(wrong.is_empty(), "{wrong:?}");
    }
    #[test]
    fn a_page_without_a_scrollbar_keeps_its_right_edge() {
        let shot = |offset| RgbaImage::from_fn(200, 160, |x, y| page(y + offset, x));
        let mut s = Stitcher::new(shot(0));
        assert_eq!(s.push_with_hint(shot(40), Some(40)), Push::Grew);
        assert!(s.bar.is_none());
        assert_page(&s, 200, page);
    }
    fn table(v: u32, x: u32) -> Rgba<u8> {
        let (row, line) = (v / 30, v % 30);
        let cell = x / 30;
        if line == 0 {
            Rgba([225, 225, 228, 255])
        } else if (10..20).contains(&line) && x % 30 < 20 && x > 6 {
            let same = cell % 4 != 1;
            let ink = scatter(if same { 0 } else { row }, line, x);
            let shade = (ink * 50) as u8;
            Rgba([shade, shade, shade, 255])
        } else {
            Rgba([255, 255, 255, 255])
        }
    }
    #[test]
    fn a_fixed_header_over_similar_rows_is_joined() {
        let shot = |offset: u32| {
            RgbaImage::from_fn(360, 480, |x, y| {
                if y < 97 {
                    page(y, x)
                } else {
                    table(y - 97 + offset, x)
                }
            })
        };
        let mut s = Stitcher::new(shot(0));
        for step in 1..=5 {
            assert_eq!(s.push_with_hint(shot(step * 120), Some(120)), Push::Grew);
        }
        assert!((350..=383).contains(&s.moving_length()));
        assert_page(&s, 480 + 600, |y, x| {
            if y < 97 { page(y, x) } else { table(y - 97, x) }
        });
    }
    #[test]
    fn a_changing_title_bar_does_not_block_the_page() {
        let titled = |offset: u32, title: u32| {
            RgbaImage::from_fn(64, 120, |x, y| {
                if y < 10 {
                    Rgba([
                        ((x * 7 + title * 53) % 256) as u8,
                        (title * 31 % 256) as u8,
                        0,
                        255,
                    ])
                } else {
                    page(y + offset, x)
                }
            })
        };
        let mut s = Stitcher::new(titled(0, 0));
        assert!(s.push(titled(30, 1)));
        assert!(s.push(titled(60, 2)));
        assert_eq!(s.image.height(), 180);
        assert_eq!(*s.image.get_pixel(30, 179), page(179, 30));
    }
    #[test]
    fn plain_bands_follow_the_step_asked_for() {
        let band = |v: u32| if (v / 50).is_multiple_of(2) { 255 } else { 30 };
        let banded = |offset: u32| {
            RgbaImage::from_fn(64, 120, |_, y| {
                let c = band(y + offset) as u8;
                Rgba([c, c, c, 255])
            })
        };
        let mut s = Stitcher::new(banded(0));
        assert_eq!(s.push_with_hint(banded(40), Some(40)), Push::Grew);
        assert_eq!(s.image.height(), 160);
    }
    const PLAIN: Rgba<u8> = Rgba([255, 255, 255, 255]);
    fn assert_page(s: &Stitcher, height: u32, wanted: impl Fn(u32, u32) -> Rgba<u8>) {
        assert_eq!(s.image.height(), height);
        for y in 0..height {
            for x in 0..s.image.width() {
                assert_eq!(*s.image.get_pixel(x, y), wanted(y, x), "row {y}, x {x}");
            }
        }
    }
    fn view(offset: u32, of: impl Fn(u32, u32) -> Rgba<u8>) -> RgbaImage {
        RgbaImage::from_fn(96, 120, |x, y| of(y + offset, x))
    }
    #[test]
    fn a_column_that_repeats_the_same_text_is_kept() {
        let list = |v: u32, x: u32| {
            if x < 60 {
                page(v, x)
            } else if v % 16 < 6 {
                page(v % 16, x)
            } else {
                PLAIN
            }
        };
        for step in [20, 40] {
            let mut s = Stitcher::new(view(0, list));
            for at in 1..=5 {
                let pushed = s.push_with_hint(view(at * step, list), Some(i64::from(step)));
                assert_eq!(pushed, Push::Grew);
            }
            assert_page(&s, 120 + 5 * step, list);
        }
    }
    fn cards(v: u32, x: u32) -> Rgba<u8> {
        let (row, y, column, x) = (v / 56, v % 56, x / 24, x % 24);
        let number = row * 4 + column;
        if y < 4 || x < 2 {
            PLAIN
        } else if y < 30 {
            Rgba([(y * 5) as u8, (x * 9) as u8, 200, 255])
        } else if (34..40).contains(&y) {
            page(number * 97 + y, x)
        } else {
            Rgba([(y * 4) as u8, (x * 7) as u8, 90, 255])
        }
    }
    #[test]
    fn a_grid_of_similar_cards_is_joined_downwards() {
        for hint in [Some(40), None] {
            let mut s = Stitcher::new(view(0, cards));
            for at in 1..=6 {
                assert_eq!(
                    s.push_with_hint(view(at * 40, cards), hint),
                    Push::Grew,
                    "{hint:?}, step {at}"
                );
            }
            assert_eq!(s.axis, Some(Axis::Vertical));
            assert_page(&s, 120 + 240, cards);
        }
    }
    fn film(offset: u32, time: u32, from: u32, to: u32) -> RgbaImage {
        view(offset, |v, x| {
            if (from..to).contains(&v) {
                page(v * 3 + time * 977, x * 5 + time * 31)
            } else {
                page(v, x)
            }
        })
    }
    #[test]
    fn a_large_playing_video_does_not_stop_the_page_from_joining() {
        let mut s = Stitcher::new(film(0, 0, 90, 160));
        for at in 1..=5 {
            assert_eq!(
                s.push_with_hint(film(at * 30, at, 90, 160), Some(30)),
                Push::Grew,
                "step {at}"
            );
        }
        assert_eq!(s.image.height(), 270);
        for y in (0..90).chain(160..270) {
            assert_eq!(*s.image.get_pixel(50, y), page(y, 50), "row {y}");
        }
    }
    #[test]
    fn a_page_that_stopped_under_a_playing_video_counts_as_still() {
        let mut s = Stitcher::new(film(0, 0, 60, 120));
        assert_eq!(s.push_with_hint(film(0, 1, 60, 120), Some(30)), Push::Still);
        assert_eq!(s.push_with_hint(film(0, 2, 0, 120), Some(30)), Push::Lost);
    }
    fn gap(v: u32, x: u32) -> Rgba<u8> {
        if (110..400).contains(&v) {
            PLAIN
        } else {
            page(v, x)
        }
    }
    #[test]
    fn a_blank_stretch_keeps_its_length_when_the_step_is_known() {
        let mut s = Stitcher::new(view(0, gap));
        let mut blank = 0;
        for at in 1..=12 {
            match s.push_with_hint(view(at * 40, gap), Some(40)) {
                Push::Grew => {}
                Push::Blank => blank += 1,
                other => panic!("step {at}: {other:?}"),
            }
        }
        assert!(blank >= 3);
        assert_page(&s, 120 + 480, gap);
    }
    #[test]
    fn a_blank_stretch_beside_a_fixed_sidebar_keeps_its_length() {
        let framed = |offset: u32| {
            RgbaImage::from_fn(96, 120, |x, y| {
                if x < 24 {
                    sidebar(x, y)
                } else if y < 10 {
                    page(y, x + 300)
                } else {
                    gap(y + offset, x)
                }
            })
        };
        let mut s = Stitcher::new(framed(0));
        for at in 1..=12 {
            let pushed = s.push_with_hint(framed(at * 40), Some(40));
            assert!(
                matches!(pushed, Push::Grew | Push::Blank),
                "step {at}: {pushed:?}"
            );
        }
        assert_eq!(s.image.height(), 120 + 480);
        for y in 10..600 {
            assert_eq!(*s.image.get_pixel(60, y), gap(y, 60), "row {y}");
        }
    }
    #[test]
    fn a_page_that_changes_only_in_a_narrow_column_is_joined() {
        let numbers = |v: u32, x: u32| {
            if (10..30).contains(&x) && v % 20 < 11 {
                page(v, x)
            } else {
                PLAIN
            }
        };
        let shot = |offset: u32| RgbaImage::from_fn(1200, 200, |x, y| numbers(y + offset, x));
        for up in [false, true] {
            for hinted in [false, true] {
                let at = |step: u32| shot(if up { 300 - step * 60 } else { step * 60 });
                let hint = hinted.then_some(if up { -60 } else { 60 });
                let mut s = Stitcher::new(at(0));
                for step in 1..=5 {
                    assert_eq!(s.push_with_hint(at(step), hint), Push::Grew);
                }
                assert_page(&s, 500, numbers);
            }
        }
    }
    #[test]
    fn a_page_that_narrows_to_a_column_beside_a_fixed_sidebar_is_joined() {
        let view = |offset: u32| {
            RgbaImage::from_fn(1200, 200, |x, y| {
                if x < 50 {
                    sidebar(x, y)
                } else if y + offset < 190 || (300..350).contains(&x) {
                    page(y + offset, x)
                } else {
                    PLAIN
                }
            })
        };
        let mut s = Stitcher::new(view(0));
        for step in 1..=8 {
            assert_eq!(s.push_with_hint(view(step * 60), Some(60)), Push::Grew);
        }
        assert_eq!(s.image.height(), 680);
        for y in 0..680 {
            assert_eq!(*s.image.get_pixel(325, y), page(y, 325), "row {y}");
        }
        for y in 200..680 {
            assert_eq!(*s.image.get_pixel(31, y), SIDE, "row {y}");
        }
    }
    #[test]
    fn a_blank_end_adds_nothing_that_was_not_seen() {
        let ending = |v: u32, x: u32| if v < 100 { page(v, x) } else { PLAIN };
        let mut s = Stitcher::new(view(0, ending));
        for at in 1..=3 {
            assert_eq!(
                s.push_with_hint(view(at * 40, ending), Some(40)),
                Push::Grew
            );
        }
        for _ in 0..10 {
            assert_eq!(s.push_with_hint(view(120, ending), Some(40)), Push::Blank);
        }
        assert_page(&s, 240, ending);
    }
    #[test]
    fn scrolling_slowly_by_hand_crosses_a_blank_stretch() {
        let mut s = Stitcher::new(view(0, gap));
        for at in 1..=60 {
            let pushed = s.push_with_hint(view(at * 8, gap), None);
            assert!(
                matches!(pushed, Push::Grew | Push::Still),
                "step {at}: {pushed:?}"
            );
        }
        let height = s.image.height();
        assert!((110 + 120..600).contains(&height), "{height}");
        for back in 1..=200 {
            assert_eq!(
                *s.image.get_pixel(50, height - back),
                page(600 - back, 50),
                "{back} rows from the end"
            );
        }
    }
    #[test]
    fn views_that_share_only_plain_margins_are_not_joined() {
        let other = |start: u32| {
            RgbaImage::from_fn(96, 120, |x, y| {
                if (2..90).contains(&x) {
                    page(y + start, x)
                } else {
                    PLAIN
                }
            })
        };
        let mut s = Stitcher::new(other(0));
        assert_eq!(s.push_with_hint(other(40), Some(40)), Push::Grew);
        assert_eq!(s.push_with_hint(other(5000), Some(40)), Push::Lost);
        assert_eq!(s.push_with_hint(other(80), Some(40)), Push::Grew);
    }
    #[test]
    fn a_frame_too_far_away_is_lost_and_the_reference_moves_on_only_when_placed() {
        let mut s = Stitcher::new(docs(0));
        assert_eq!(s.push_with_hint(docs(110), None), Push::Lost);
        assert_eq!(s.push_with_hint(docs(50), None), Push::Grew);
        assert_eq!(s.image.height(), 170);
    }
    #[test]
    fn scrolling_back_within_the_image_places_without_growing() {
        let mut s = Stitcher::new(docs(0));
        assert!(s.push(docs(60)));
        assert_eq!(s.push_with_hint(docs(30), None), Push::Placed);
        assert!(s.push(docs(90)));
        assert_eq!(s.image.height(), 210);
        for y in 0..210 {
            assert_eq!(*s.image.get_pixel(50, y), page(y, 50), "row {y}");
        }
    }
    #[test]
    fn an_animation_in_a_stopped_page_counts_as_still() {
        let blinking = |on: bool| {
            let mut i = docs(0);
            for y in 40..52 {
                i.put_pixel(
                    70,
                    y,
                    if on {
                        Rgba([0, 0, 0, 255])
                    } else {
                        *i.get_pixel(71, y)
                    },
                );
            }
            i
        };
        let mut s = Stitcher::new(blinking(false));
        assert_eq!(s.push_with_hint(blinking(true), Some(40)), Push::Still);
    }

    const WALLPAPER: Rgba<u8> = Rgba([92, 37, 69, 255]);
    const BACKGROUND: Rgba<u8> = Rgba([12, 13, 15, 255]);
    const RADIUS: u32 = 8;
    const HEADER: u32 = 12;
    fn column(v: u32, x: u32) -> Rgba<u8> {
        if (24..456).contains(&x) {
            page(v, x)
        } else {
            BACKGROUND
        }
    }
    fn outlined(under: Rgba<u8>) -> Rgba<u8> {
        let mix = |c: u8| ((u16::from(c) + 60) / 2) as u8;
        Rgba([mix(under[0]), mix(under[1]), mix(under[2]), 255])
    }
    fn held(offset: u32) -> RgbaImage {
        held_with(offset, false)
    }
    fn held_with(offset: u32, side: bool) -> RgbaImage {
        let (w, h) = (480, 160);
        RgbaImage::from_fn(w, h, |x, y| {
            let (cx, cy) = (x.min(w - 1 - x), h - 1 - y);
            if cx < RADIUS && cy < RADIUS {
                let (dx, dy) = (RADIUS - cx, RADIUS - cy);
                if dx * dx + dy * dy > RADIUS * RADIUS {
                    return WALLPAPER;
                }
            }
            let under = if y + 1 == HEADER {
                Rgba([31, 31, 34, 255])
            } else if y < HEADER {
                Rgba([43, 43, 43, 255])
            } else if side && (24..104).contains(&x) {
                sidebar(x, y)
            } else {
                column(y + offset, x)
            };
            if x == 0 || x == w - 1 || y == h - 1 {
                outlined(under)
            } else {
                under
            }
        })
    }

    #[test]
    fn a_held_windows_outline_does_not_show_at_the_seams() {
        let mut s = Stitcher::new(held(0));
        for step in 1..=4 {
            assert_eq!(s.push_with_hint(held(step * 40), Some(40)), Push::Grew);
        }
        let height = s.image.height();
        assert_eq!(height, 160 + 160);
        for y in HEADER..height - 1 {
            for x in RADIUS..480 - RADIUS {
                assert_eq!(*s.image.get_pixel(x, y), column(y, x), "row {y}, x {x}");
            }
        }
    }
    #[test]
    fn a_held_windows_rounded_corners_show_only_at_the_end() {
        let mut s = Stitcher::new(held(0));
        for step in 1..=4 {
            assert_eq!(s.push_with_hint(held(step * 40), Some(40)), Push::Grew);
        }
        let height = s.image.height();
        for y in 0..height - RADIUS {
            for x in 0..480 {
                assert_ne!(*s.image.get_pixel(x, y), WALLPAPER, "row {y}, x {x}");
            }
        }
    }
    #[test]
    fn a_held_windows_edge_is_rewritten_after_scrolling_back_a_little() {
        let mut s = Stitcher::new(held(0));
        assert_eq!(s.push_with_hint(held(40), None), Push::Grew);
        assert_eq!(s.push_with_hint(held(20), None), Push::Placed);
        assert_eq!(s.push_with_hint(held(60), None), Push::Grew);
        let height = s.image.height();
        assert_eq!(height, 220);
        for y in HEADER..height - 1 {
            for x in RADIUS..480 - RADIUS {
                assert_eq!(*s.image.get_pixel(x, y), column(y, x), "row {y}, x {x}");
            }
        }
        for y in 0..height - RADIUS {
            for x in 0..480 {
                assert_ne!(*s.image.get_pixel(x, y), WALLPAPER, "row {y}, x {x}");
            }
        }
    }
    #[test]
    fn a_held_windows_start_is_rewritten_after_scrolling_on_a_little() {
        let mut s = Stitcher::new(held(120));
        assert_eq!(s.push_with_hint(held(80), None), Push::Grew);
        assert_eq!(s.push_with_hint(held(100), None), Push::Placed);
        assert_eq!(s.push_with_hint(held(60), None), Push::Grew);
        assert_eq!(s.image.height(), 220);
        for y in HEADER..s.image.height() - RADIUS {
            for x in RADIUS..480 - RADIUS {
                assert_eq!(
                    *s.image.get_pixel(x, y),
                    column(y + 60, x),
                    "row {y}, x {x}"
                );
            }
        }
    }
    fn framed(offset: u32) -> RgbaImage {
        let (w, h) = (480, 160);
        RgbaImage::from_fn(w, h, |x, y| {
            let (cx, cy) = (x.min(w - 1 - x), y.min(h - 1 - y));
            if cx < RADIUS && cy < RADIUS {
                let (dx, dy) = (RADIUS - cx, RADIUS - cy);
                if dx * dx + dy * dy > RADIUS * RADIUS {
                    return WALLPAPER;
                }
            }
            let under = column(y + offset, x);
            if x == 0 || x == w - 1 || y == 0 || y == h - 1 {
                outlined(under)
            } else {
                under
            }
        })
    }
    #[test]
    fn a_framed_windows_start_is_rewritten_after_scrolling_on_a_little() {
        let mut s = Stitcher::new(framed(120));
        assert_eq!(s.push_with_hint(framed(80), None), Push::Grew);
        assert_eq!(s.push_with_hint(framed(100), None), Push::Placed);
        assert_eq!(s.push_with_hint(framed(60), None), Push::Grew);
        let height = s.image.height();
        assert_eq!(height, 220);
        for y in 1..height - 1 {
            for x in RADIUS..480 - RADIUS {
                assert_eq!(
                    *s.image.get_pixel(x, y),
                    column(y + 60, x),
                    "row {y}, x {x}"
                );
            }
        }
        for y in RADIUS..height - RADIUS {
            for x in 0..480 {
                assert_ne!(*s.image.get_pixel(x, y), WALLPAPER, "row {y}, x {x}");
            }
        }
    }
    #[test]
    fn a_fixed_sidebar_in_a_held_window_ends_above_its_corners() {
        let mut s = Stitcher::new(held_with(0, true));
        for step in 1..=4 {
            assert_eq!(
                s.push_with_hint(held_with(step * 40, true), Some(40)),
                Push::Grew
            );
        }
        for y in HEADER..160 - RADIUS {
            assert_eq!(*s.image.get_pixel(31, y), sidebar(31, y), "row {y}");
        }
        for y in 160 - RADIUS..s.image.height() - 1 {
            assert_eq!(
                *s.image.get_pixel(31, y),
                Rgba([240, 240, 245, 255]),
                "row {y}"
            );
        }
    }
}
