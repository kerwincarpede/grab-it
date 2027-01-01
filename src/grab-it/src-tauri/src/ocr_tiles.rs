use std::collections::HashMap;

use image::RgbImage;

use crate::{
    capture::Rect,
    ocr::{OcrLine, OcrWord, union_rect},
    unspaced::runs_on,
};

const WORD_OVERLAP: u32 = 512;
const LINE_OVERLAP: u32 = 128;
const SEAM_SLACK: u32 = LINE_OVERLAP / 4;
const MIN_SHARED_TEXT: usize = 3;
const BAND: i32 = 64;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Tile {
    pub rect: Rect,
    core: (u32, u32, u32, u32),
}

impl Tile {
    pub fn crop(&self, image: &RgbImage) -> RgbImage {
        let Rect {
            x,
            y,
            width,
            height,
        } = self.rect;
        image::imageops::crop_imm(image, x.unsigned_abs(), y.unsigned_abs(), width, height)
            .to_image()
    }
}

fn spans(length: u32, max: u32, overlap: u32) -> Vec<(u32, u32, u32, u32)> {
    if max == 0 || length <= max {
        return vec![(0, length, 0, length)];
    }
    let overlap = overlap.min(max / 2);
    let count = 1 + (length - max).div_ceil(max - overlap);
    let max = max.min((length + (count - 1) * overlap).div_ceil(count));
    let extra = length - max;
    let step = extra.div_ceil(count - 1);
    let starts: Vec<u32> = (0..count)
        .map(|i| i.saturating_mul(step).min(extra))
        .collect();
    let boundary = |i: usize| -> u32 {
        if i == 0 {
            0
        } else if i == starts.len() {
            length
        } else {
            ((u64::from(starts[i]) + u64::from(starts[i - 1]) + u64::from(max)) / 2) as u32
        }
    };
    starts
        .iter()
        .enumerate()
        .map(|(i, &start)| (start, max, boundary(i), boundary(i + 1)))
        .collect()
}

pub fn tiles((width, height): (u32, u32), (max_width, max_height): (u32, u32)) -> Vec<Tile> {
    let columns = spans(width, max_width, WORD_OVERLAP);
    spans(height, max_height, LINE_OVERLAP)
        .into_iter()
        .flat_map(|(y, h, top, bottom)| {
            columns.iter().map(move |&(x, w, left, right)| Tile {
                rect: Rect {
                    x: x as i32,
                    y: y as i32,
                    width: w,
                    height: h,
                },
                core: (left, right, top, bottom),
            })
        })
        .collect()
}

#[derive(Debug)]
pub struct TileLine {
    line: OcrLine,
    tile: Tile,
    in_core: bool,
}

fn centred(rect: &Rect, (left, right, top, bottom): (u32, u32, u32, u32)) -> (bool, bool) {
    let cx = 2 * i64::from(rect.x) + i64::from(rect.width);
    let cy = 2 * i64::from(rect.y) + i64::from(rect.height);
    (
        (2 * i64::from(left)..2 * i64::from(right)).contains(&cx),
        (2 * i64::from(top)..2 * i64::from(bottom)).contains(&cy),
    )
}

pub fn tile_lines(lines: Vec<OcrLine>, tile: &Tile) -> Vec<TileLine> {
    let shift = |rect: &mut Rect| {
        rect.x += tile.rect.x;
        rect.y += tile.rect.y;
    };
    let (left, right, top, bottom) = tile.core;
    let slack = (
        left,
        right,
        top.saturating_sub(SEAM_SLACK),
        bottom + SEAM_SLACK,
    );
    lines
        .into_iter()
        .filter_map(|mut line| {
            shift(&mut line.rect);
            for word in &mut line.words {
                shift(&mut word.rect);
            }
            centred(&line.rect, slack).1.then(|| TileLine {
                in_core: centred(&line.rect, tile.core) == (true, true),
                line,
                tile: *tile,
            })
        })
        .collect()
}

fn shared(a0: i32, a1: u32, b0: i32, b1: u32) -> i64 {
    let start = i64::from(a0.max(b0));
    let end = (i64::from(a0) + i64::from(a1)).min(i64::from(b0) + i64::from(b1));
    (end - start).max(0)
}

fn area(rect: &Rect) -> i64 {
    i64::from(rect.width) * i64::from(rect.height)
}

fn repeats(a: &Rect, b: &Rect) -> bool {
    2 * shared(a.x, a.width, b.x, b.width) * shared(a.y, a.height, b.y, b.height)
        >= area(a).min(area(b))
}

fn same_row(a: &Rect, b: &Rect) -> bool {
    2 * shared(a.y, a.height, b.y, b.height) >= i64::from(a.height.max(b.height))
}

fn same_text(a: &Rect, b: &Rect) -> bool {
    let width = shared(a.x, a.width, b.x, b.width);
    width > 0
        && (width >= i64::from(a.height.min(b.height))
            || 2 * width >= i64::from(a.width.min(b.width)))
}

struct Reading {
    word: OcrWord,
    tile: Tile,
    cut: bool,
}

fn is_cut(rect: &Rect, tile: &Tile) -> bool {
    let near = rect.height as i32 / 3;
    let (left, right) = (tile.rect.x, tile.rect.x + tile.rect.width as i32);
    let (core_left, core_right, ..) = tile.core;
    (core_left as i32 > left && rect.x - left <= near)
        || ((core_right as i32) < right && right - (rect.x + rect.width as i32) <= near)
}

fn splice(a: &OcrWord, b: &OcrWord) -> Option<OcrWord> {
    let (left, right) = if a.rect.x <= b.rect.x { (a, b) } else { (b, a) };
    let head: Vec<char> = left.text.chars().collect();
    let tail: Vec<char> = right.text.chars().collect();
    let run = |i: usize, j: usize| {
        head[i..]
            .iter()
            .zip(&tail[j..])
            .take_while(|(a, b)| a == b)
            .count()
    };
    let (length, i, j) = (0..head.len())
        .flat_map(|i| (0..tail.len()).map(move |j| (i, j)))
        .map(|(i, j)| (run(i, j), i, j))
        .max_by_key(|&(length, i, _)| (length, i))?;
    (length >= MIN_SHARED_TEXT).then(|| OcrWord {
        text: head[..i + length]
            .iter()
            .chain(&tail[j + length..])
            .collect(),
        rect: union_rect(left.rect, right.rect),
    })
}

fn joined(group: Vec<TileLine>) -> OcrLine {
    let mut readings: Vec<(bool, Reading)> = group
        .into_iter()
        .flat_map(|TileLine { line, tile, .. }| {
            line.words.into_iter().map(move |word| {
                (
                    centred(&word.rect, tile.core) != (true, true),
                    Reading {
                        cut: is_cut(&word.rect, &tile),
                        word,
                        tile,
                    },
                )
            })
        })
        .collect();
    readings.sort_by_key(|(outside, r)| (r.cut, *outside, std::cmp::Reverse(r.word.rect.width)));
    let mut kept: Vec<Reading> = Vec::with_capacity(readings.len());
    for (_, reading) in readings {
        let seen = kept.iter_mut().find(|other| {
            other.tile != reading.tile && same_text(&other.word.rect, &reading.word.rect)
        });
        match seen {
            None => kept.push(reading),
            Some(other) if other.cut && reading.cut => match splice(&other.word, &reading.word) {
                Some(word) => other.word = word,
                None => kept.push(reading),
            },
            Some(_) => {}
        }
    }
    kept.sort_by_key(|reading| reading.word.rect.x);
    let words: Vec<OcrWord> = kept.into_iter().map(|reading| reading.word).collect();
    OcrLine {
        text: line_text(&words),
        rect: words
            .iter()
            .map(|word| word.rect)
            .reduce(union_rect)
            .unwrap_or(Rect {
                x: 0,
                y: 0,
                width: 0,
                height: 0,
            }),
        words,
    }
}

#[derive(Default)]
struct Groups {
    found: Vec<Vec<TileLine>>,
    by_height: HashMap<i32, Vec<usize>>,
}

impl Groups {
    fn bands(rect: &Rect) -> std::ops::RangeInclusive<i32> {
        let bottom = rect.y.saturating_add_unsigned(rect.height);
        rect.y.div_euclid(BAND)..=bottom.div_euclid(BAND)
    }

    fn beside(&self, rect: &Rect) -> Vec<usize> {
        let mut near: Vec<usize> = Self::bands(rect)
            .filter_map(|band| self.by_height.get(&band))
            .flatten()
            .copied()
            .collect();
        near.sort_unstable();
        near.dedup();
        near
    }

    fn push(&mut self, group: Vec<TileLine>) {
        for band in group.iter().flat_map(|line| Self::bands(&line.line.rect)) {
            let groups = self.by_height.entry(band).or_default();
            if groups.last() != Some(&self.found.len()) {
                groups.push(self.found.len());
            }
        }
        self.found.push(group);
    }
}

pub fn merge_tiles(mut lines: Vec<TileLine>) -> Vec<OcrLine> {
    lines.sort_by_key(|l| (!l.in_core, std::cmp::Reverse(area(&l.line.rect))));
    let mut groups = Groups::default();
    for line in lines {
        let continues = |other: &TileLine| {
            other.tile != line.tile
                && same_row(&other.line.rect, &line.line.rect)
                && other
                    .line
                    .words
                    .iter()
                    .any(|a| line.line.words.iter().any(|b| same_text(&a.rect, &b.rect)))
        };
        let near = groups.beside(&line.line.rect);
        let mut group: Vec<TileLine> = Vec::new();
        for &i in &near {
            if groups.found[i].iter().any(continues) {
                group.append(&mut groups.found[i]);
            }
        }
        let repeated = group.is_empty()
            && near
                .iter()
                .flat_map(|&i| &groups.found[i])
                .any(|other| other.tile != line.tile && repeats(&other.line.rect, &line.line.rect));
        if !repeated {
            group.push(line);
            groups.push(group);
        }
    }
    groups
        .found
        .into_iter()
        .filter(|group| !group.is_empty())
        .map(|mut group| {
            if group.len() == 1 {
                group.remove(0).line
            } else {
                joined(group)
            }
        })
        .collect()
}

pub fn line_text(words: &[OcrWord]) -> String {
    let height = words.iter().map(|word| word.rect.height).max().unwrap_or(0);
    let mut line = String::new();
    let mut right = 0;
    for word in words {
        let text = word.text.trim();
        if text.is_empty() {
            continue;
        }
        let gap = i64::from(word.rect.x) - right;
        if !line.is_empty() && (gap >= i64::from(height) || !runs_on(&line, text)) {
            line.push(' ');
        }
        line.push_str(text);
        right = i64::from(word.rect.x) + i64::from(word.rect.width);
    }
    line
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    const MAX: u32 = 2600;

    pub fn boxed(text: &str, x: i32, y: i32, width: u32, height: u32) -> OcrLine {
        let rect = Rect {
            x,
            y,
            width,
            height,
        };
        OcrLine {
            text: text.to_owned(),
            rect,
            words: vec![OcrWord {
                text: text.to_owned(),
                rect,
            }],
        }
    }

    fn line(y: i32, words: &[(&str, i32, u32)]) -> OcrLine {
        let words: Vec<OcrWord> = words
            .iter()
            .flat_map(|&(text, x, width)| boxed(text, x, y, width, 20).words)
            .collect();
        OcrLine {
            text: line_text(&words),
            rect: words
                .iter()
                .map(|word| word.rect)
                .reduce(union_rect)
                .unwrap(),
            words,
        }
    }

    fn seen(tile: &Tile, mut lines: Vec<OcrLine>) -> Vec<TileLine> {
        for line in &mut lines {
            line.rect.x -= tile.rect.x;
            line.rect.y -= tile.rect.y;
            for word in &mut line.words {
                word.rect.x -= tile.rect.x;
                word.rect.y -= tile.rect.y;
            }
        }
        tile_lines(lines, tile)
    }

    fn side_by_side() -> (Tile, Tile) {
        let tiles = tiles((4000, 400), (MAX, MAX));
        assert_eq!(tiles.len(), 2);
        assert_eq!((tiles[0].core.1, tiles[1].rect.x), (2000, 1744));
        (tiles[0], tiles[1])
    }

    fn merged(tiles: (Tile, Tile), first: Vec<OcrLine>, second: Vec<OcrLine>) -> Vec<String> {
        let mut lines = seen(&tiles.0, first);
        lines.extend(seen(&tiles.1, second));
        merge_tiles(lines)
            .into_iter()
            .map(|line| line.text)
            .collect()
    }

    #[test]
    fn a_small_image_or_no_limit_is_one_tile() {
        for (size, max) in [((2600, 1600), (MAX, MAX)), ((6400, 3600), (0, 0))] {
            assert_eq!(
                tiles(size, max),
                vec![Tile {
                    rect: Rect {
                        x: 0,
                        y: 0,
                        width: size.0,
                        height: size.1,
                    },
                    core: (0, size.0, 0, size.1),
                }]
            );
        }
    }

    #[test]
    fn a_long_side_is_read_in_overlapping_tiles() {
        for length in [2601, 2728, 5072, 5073, 6400, 10832, 40000] {
            for (max, overlap) in [
                (MAX, LINE_OVERLAP),
                (MAX, WORD_OVERLAP),
                (1200, 128),
                (100, 128),
            ] {
                let spans = spans(length, max, overlap);
                let last = spans[spans.len() - 1];
                assert_eq!((spans[0].0, spans[0].2), (0, 0), "{spans:?}");
                assert_eq!((last.0 + last.1, last.3), (length, length), "{spans:?}");
                for &(start, len, core_start, core_end) in &spans {
                    assert!(len <= max, "{spans:?}");
                    assert!(start <= core_start && core_end <= start + len, "{spans:?}");
                    assert!(core_start < core_end, "{spans:?}");
                }
                for pair in spans.windows(2) {
                    let (a, b) = (pair[0], pair[1]);
                    assert!(a.0 + a.1 >= b.0 + overlap.min(max / 2), "{spans:?}");
                    assert_eq!(a.3, b.2, "{spans:?}");
                }
            }
        }
    }

    #[test]
    fn tiles_are_no_larger_than_the_image_needs() {
        let tiles = tiles((3024, 1964), (1792, 1792));
        let sizes: Vec<_> = tiles
            .iter()
            .map(|tile| (tile.rect.width, tile.rect.height))
            .collect();
        assert_eq!(sizes, [(1768, 1046); 4]);
    }

    #[test]
    fn tile_lines_move_into_image_pixels() {
        let tile = Tile {
            rect: Rect {
                x: 1000,
                y: 500,
                width: 2600,
                height: 2600,
            },
            core: (1064, 3500, 500, 3100),
        };
        let kept = merge_tiles(tile_lines(vec![boxed("Newest", 100, 20, 60, 10)], &tile));
        assert_eq!(kept, vec![boxed("Newest", 1100, 520, 60, 10)]);
    }

    #[test]
    fn a_line_in_the_overlap_is_kept_once_however_each_tile_measures_it() {
        for (first, second) in [(1776, 1774), (1900, 1900), (2001, 1997)] {
            assert_eq!(
                merged(
                    side_by_side(),
                    vec![boxed("pineapple", first, 58, 200, 49)],
                    vec![boxed("pineapple", second, 59, 201, 48)],
                ),
                ["pineapple"]
            );
        }
    }

    #[test]
    fn a_line_across_a_seam_is_joined_without_losing_or_repeating_words() {
        let first = line(
            40,
            &[
                ("Write", 1500, 100),
                ("from", 1700, 90),
                ("jane@example.com", 1850, 250),
                ("about", 2120, 90),
                ("th", 2230, 24),
            ],
        );
        let second = line(
            41,
            &[
                ("om", 1745, 45),
                ("jane@example.com", 1851, 250),
                ("about", 2121, 90),
                ("the", 2230, 50),
                ("invoice", 2300, 120),
            ],
        );
        let (left, right) = side_by_side();
        let mut lines = seen(&left, vec![first]);
        lines.extend(seen(&right, vec![second]));
        let kept = merge_tiles(lines);
        assert_eq!(kept.len(), 1, "{kept:?}");
        assert_eq!(
            kept[0].text,
            "Write from jane@example.com about the invoice"
        );
        assert_eq!((kept[0].rect.x, kept[0].rect.width), (1500, 920));
    }

    #[test]
    fn a_word_cut_by_both_tiles_is_put_together() {
        let word = "thandi.nkosi.and.a.very.long.name@mail.example.org";
        let first = boxed(&word[..38], 1400, 40, 855, 30);
        let second = boxed(&word[14..], 1745, 40, 900, 30);
        assert_eq!(merged(side_by_side(), vec![first], vec![second]), [word]);
    }

    #[test]
    fn a_line_only_one_tile_read_is_kept() {
        let (left, right) = (
            vec![boxed("Labels", 2100, 40, 80, 20)],
            vec![boxed("Newest", 1800, 200, 80, 20)],
        );
        let mut texts = merged(side_by_side(), left, right);
        texts.sort();
        assert_eq!(texts, ["Labels", "Newest"]);
    }

    #[test]
    fn neighbouring_rows_and_columns_stay_apart() {
        let rows = || {
            vec![
                boxed("one", 1900, 40, 60, 20),
                boxed("two", 1900, 62, 60, 20),
                boxed("three", 2040, 40, 90, 20),
            ]
        };
        let mut texts = merged(side_by_side(), rows(), rows());
        texts.sort();
        assert_eq!(texts, ["one", "three", "two"]);
    }

    #[test]
    fn a_line_between_two_rows_of_tiles_keeps_the_words_either_read() {
        let tiles = tiles((1000, 4000), (MAX, MAX));
        assert_eq!((tiles.len(), tiles[0].core.3), (2, 2000));
        let first = line(1980, &[("Card", 10, 60), ("4111", 80, 60)]);
        let second = line(1981, &[("4111", 80, 60), ("1111", 150, 60)]);
        assert_eq!(
            merged((tiles[0], tiles[1]), vec![first], vec![second]),
            ["Card 4111 1111"]
        );
        let cut = boxed("garbage", 10, 2050, 60, 14);
        assert!(seen(&tiles[0], vec![cut]).is_empty());
    }

    #[test]
    fn a_line_has_spaces_only_where_its_script_or_a_gap_does() {
        let words = |found: &[(&str, i32)]| -> Vec<OcrWord> {
            found
                .iter()
                .map(|&(text, x)| boxed(text, x, 0, 20 * text.chars().count() as u32, 22).words)
                .flat_map(|words| words.into_iter())
                .collect()
        };
        let text = |found: &[(&str, i32)]| line_text(&words(found));
        assert_eq!(text(&[("日", 0), ("本", 21), ("語", 42)]), "日本語");
        assert_eq!(
            text(&[("設", 0), ("定", 21), ("、", 42), ("OK", 75), ("。", 116)]),
            "設定、OK。"
        );
        assert_eq!(text(&[("Save", 0), ("file", 86)]), "Save file");
        assert_eq!(text(&[("Rust", 0), ("入", 86), ("門", 107)]), "Rust 入門");
        assert_eq!(
            text(&[("名", 0), ("前", 21), ("住", 90), ("所", 111)]),
            "名前 住所"
        );
    }
}
