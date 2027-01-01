use image::RgbImage;

use crate::capture::Rect;
use crate::ocr::OcrLine;
#[cfg(any(target_os = "macos", test))]
use crate::ocr_tiles::{Tile, tiles};

#[cfg(any(target_os = "macos", test))]
const SHORT_LINE_CHARS: usize = 2;
#[cfg(any(target_os = "macos", test))]
const MIN_SHORT_CONFIDENCE: f32 = 0.5;
#[cfg(any(target_os = "macos", test))]
const MIN_STRUCTURAL_CONFIDENCE: f32 = 0.3;

#[cfg(any(target_os = "macos", test))]
const INK_CONTRAST: f32 = 0.3;
#[cfg(any(target_os = "macos", test))]
const SMALL_LETTER: f32 = 0.73;
#[cfg(any(target_os = "macos", test))]
const TAIL: f32 = 0.29;

#[cfg(any(target_os = "macos", test))]
const UPSCALE_MAX_EDGE: u32 = 2048;

#[cfg(any(target_os = "macos", test))]
const MAX_TILE: u32 = 1792;
#[cfg(any(target_os = "macos", test))]
const UPSCALED_TILE_HEIGHT: u32 = 712;

#[cfg(any(target_os = "macos", test))]
fn vision_tiles((width, height): (u32, u32), upscale: bool) -> Vec<Tile> {
    let max_height = if upscale {
        UPSCALED_TILE_HEIGHT
    } else {
        width.clamp(UPSCALED_TILE_HEIGHT, MAX_TILE)
    };
    let max_width = if upscale { width } else { MAX_TILE };
    tiles((width, height), (max_width, max_height))
}

pub fn reading_order(lines: Vec<OcrLine>) -> Vec<OcrLine> {
    if lines.len() <= 1 {
        return lines;
    }
    let ref_h = median_height(&lines).unwrap_or(20);
    let mut ordered = Vec::with_capacity(lines.len());
    order_block(lines.iter().collect(), ref_h, &mut ordered);
    ordered.into_iter().cloned().collect()
}

fn median_height(lines: &[OcrLine]) -> Option<u32> {
    let mut heights: Vec<u32> = lines
        .iter()
        .map(|l| l.rect.height)
        .filter(|&h| h > 0)
        .collect();
    if heights.is_empty() {
        return None;
    }
    heights.sort_unstable();
    Some(heights[heights.len() / 2])
}

type Block<'a> = Vec<&'a OcrLine>;

fn order_block<'a>(mut lines: Block<'a>, ref_h: u32, ordered: &mut Block<'a>) {
    while lines.len() > 1 {
        if let Some(bands) = split_section_bands(&lines, ref_h)
            && bands.iter().any(|band| has_multiline_columns(band, ref_h))
        {
            for band in bands {
                order_block(band, ref_h, ordered);
            }
            return;
        }
        if let Some(columns) = split_multiline_columns(&lines, ref_h) {
            for column in columns {
                order_block(column, ref_h, ordered);
            }
            return;
        }
        let Some((before, middle, after)) = split_around_multiline_columns(&lines, ref_h) else {
            break;
        };
        order_block(before, ref_h, ordered);
        order_block(middle, ref_h, ordered);
        lines = after;
    }
    ordered.extend(into_rows(lines).into_iter().flat_map(|mut row| {
        row.sort_by_key(|line| line.rect.x);
        row
    }));
}

fn gutter(ref_h: u32) -> i64 {
    i64::from((ref_h * 2).max(24))
}

struct Column {
    left: i64,
    right: i64,
    top: i64,
    bottom: i64,
    first_middle: i64,
    last_middle: i64,
}

impl Column {
    fn of(line: &OcrLine) -> Self {
        let Rect {
            x,
            y,
            width,
            height,
        } = line.rect;
        let (left, top) = (i64::from(x), i64::from(y));
        let middle = 2 * top + i64::from(height);
        Self {
            left,
            right: left + i64::from(width),
            top,
            bottom: top + i64::from(height),
            first_middle: middle,
            last_middle: middle,
        }
    }

    fn is_apart(&self, other: &Self, gutter: i64) -> bool {
        self.left - other.right >= gutter || other.left - self.right >= gutter
    }

    fn join(&mut self, other: &Self) {
        self.left = self.left.min(other.left);
        self.right = self.right.max(other.right);
        self.top = self.top.min(other.top);
        self.bottom = self.bottom.max(other.bottom);
        self.first_middle = self.first_middle.min(other.first_middle);
        self.last_middle = self.last_middle.max(other.last_middle);
    }
}

#[derive(Default)]
struct Columns {
    found: Vec<Column>,
    lines: usize,
}

impl Columns {
    fn add(&mut self, line: &OcrLine, gutter: i64) {
        let mut column = Column::of(line);
        self.found.retain(|other| {
            let apart = other.is_apart(&column, gutter);
            if !apart {
                column.join(other);
            }
            apart
        });
        self.found.push(column);
        self.lines += 1;
    }

    fn are_side_by_side(&self, ref_h: u32) -> bool {
        if self.lines < 4 || self.found.len() < 2 {
            return false;
        }
        let multiline: Vec<&Column> = self
            .found
            .iter()
            .filter(|column| {
                column.last_middle - column.first_middle >= 2 * i64::from(ref_h.max(1))
            })
            .collect();
        multiline.iter().enumerate().any(|(i, a)| {
            multiline[i + 1..]
                .iter()
                .any(|b| a.top.max(b.top) < a.bottom.min(b.bottom))
        })
    }
}

fn has_multiline_columns(lines: &[&OcrLine], ref_h: u32) -> bool {
    let mut columns = Columns::default();
    for line in lines {
        columns.add(line, gutter(ref_h));
    }
    columns.are_side_by_side(ref_h)
}

fn split_multiline_columns<'a>(lines: &[&'a OcrLine], ref_h: u32) -> Option<Vec<Block<'a>>> {
    if !has_multiline_columns(lines, ref_h) {
        return None;
    }
    let mut sorted = lines.to_vec();
    sorted.sort_by_key(|line| (line.rect.x, line.rect.y));
    let mut columns: Vec<Block> = Vec::new();
    let mut max_right = i64::MIN;
    for line in sorted {
        let left = i64::from(line.rect.x);
        match columns.last_mut() {
            Some(column) if left - max_right < gutter(ref_h) => column.push(line),
            _ => columns.push(vec![line]),
        }
        max_right = max_right.max(left + i64::from(line.rect.width));
    }
    Some(columns)
}

fn split_section_bands<'a>(lines: &[&'a OcrLine], ref_h: u32) -> Option<Vec<Block<'a>>> {
    let gap_threshold = i64::from(ref_h.max(1)) * 3;
    let mut sorted = lines.to_vec();
    sorted.sort_by_key(|line| (line.rect.y, line.rect.x));

    let mut bands: Vec<Block> = Vec::new();
    let mut max_bottom = i64::MIN;
    for line in sorted {
        let top = i64::from(line.rect.y);
        match bands.last_mut() {
            Some(band) if (top - max_bottom) * 2 <= gap_threshold => band.push(line),
            _ => bands.push(vec![line]),
        }
        max_bottom = max_bottom.max(top + i64::from(line.rect.height));
    }
    (bands.len() >= 2).then_some(bands)
}

fn split_around_multiline_columns<'a>(
    lines: &[&'a OcrLine],
    ref_h: u32,
) -> Option<(Block<'a>, Block<'a>, Block<'a>)> {
    let rows = into_rows(lines.to_vec());
    if rows.len() < 3 {
        return None;
    }
    let gutter = gutter(ref_h);
    let mut extents_below = vec![(i64::MAX, i64::MIN)];
    for row in rows.iter().rev() {
        let below = extents_below[extents_below.len() - 1];
        extents_below.push(row.iter().map(|line| Column::of(line)).fold(
            below,
            |(first_right, last_left), line| {
                (first_right.min(line.right), last_left.max(line.left))
            },
        ));
    }
    extents_below.reverse();

    for start in 0..rows.len() {
        let mut columns = Columns::default();
        let mut found = None;
        for (row, end) in rows[start..].iter().zip(start + 1..) {
            for line in row {
                columns.add(line, gutter);
            }
            if end >= start + 2
                && (start, end) != (0, rows.len())
                && columns.are_side_by_side(ref_h)
            {
                found = Some(end);
            }
            let (first_right, last_left) = extents_below[end];
            if let [only] = columns.found.as_slice()
                && first_right > only.left - gutter
                && last_left < only.right + gutter
            {
                break;
            }
        }
        if let Some(end) = found {
            let block = |rows: &[Block<'a>]| rows.concat();
            return Some((
                block(&rows[..start]),
                block(&rows[start..end]),
                block(&rows[end..]),
            ));
        }
    }
    None
}

fn into_rows(mut lines: Block) -> Vec<Block> {
    lines.sort_by_key(|line| (line.rect.y, line.rect.x));
    let mut rows = Vec::new();
    let mut rest = lines.into_iter().peekable();
    while let Some(first) = rest.next() {
        let bottom = i64::from(first.rect.y) + i64::from(first.rect.height);
        let mut row = vec![first];
        while let Some(next) = rest
            .next_if(|line| 2 * i64::from(line.rect.y) + i64::from(line.rect.height) < 2 * bottom)
        {
            row.push(next);
        }
        rows.push(row);
    }
    rows
}

#[cfg(target_os = "macos")]
pub fn is_available() -> bool {
    mac::is_available()
}

#[cfg(not(target_os = "macos"))]
pub fn is_available() -> bool {
    false
}

#[cfg(target_os = "macos")]
pub fn read(image: &RgbImage) -> Option<Result<Vec<OcrLine>, String>> {
    mac::read(image)
}

#[cfg(not(target_os = "macos"))]
pub fn read(_image: &RgbImage) -> Option<Result<Vec<OcrLine>, String>> {
    None
}

#[cfg(any(target_os = "macos", test))]
fn keep_line(text: &str, confidence: f32) -> bool {
    let chars = text.chars().count();
    chars > 1 && (chars > SHORT_LINE_CHARS || confidence >= MIN_SHORT_CONFIDENCE)
}

#[cfg(any(target_os = "macos", test))]
fn is_structural_char(text: &str) -> bool {
    matches!(text, "}" | "{" | ")" | "]" | ";")
}

#[cfg(any(target_os = "macos", test))]
fn keep_candidate(text: &str, confidence: f32) -> bool {
    keep_line(text, confidence)
        || (is_structural_char(text) && confidence >= MIN_STRUCTURAL_CONFIDENCE)
}

#[cfg(any(target_os = "macos", test))]
fn should_upscale((width, height): (u32, u32)) -> bool {
    width > 0 && height > 0 && width <= UPSCALE_MAX_EDGE && height <= UPSCALE_MAX_EDGE
}

#[cfg(any(target_os = "macos", test))]
fn line_looks_like_code(text: &str) -> bool {
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return false;
    }
    if trimmed.ends_with('{') || trimmed.ends_with('}') || trimmed.ends_with(';') {
        return true;
    }
    if trimmed.contains('{') || trimmed.contains('}') {
        return true;
    }
    for token in [
        "::", "->", "=>", "!=", "==", "&&", "||", "()", "[]", "//", "/*", "~/", "% ./", "$ ./",
    ] {
        if trimmed.contains(token) {
            return true;
        }
    }
    let bytes = trimmed.as_bytes();
    for window in bytes.windows(3) {
        if window[0] == b'-' && window[1] == b'-' && window[2].is_ascii_alphabetic() {
            return true;
        }
    }
    for window in bytes.windows(3) {
        if window[0].is_ascii_alphanumeric()
            && window[1] == b'_'
            && window[2].is_ascii_alphanumeric()
        {
            return true;
        }
    }
    for keyword in [
        "fn ",
        "let ",
        "pub ",
        "match ",
        "return ",
        "impl ",
        "struct ",
        "enum ",
        "const ",
        "def ",
        "class ",
        "import ",
        "function ",
        "async ",
    ] {
        if trimmed.starts_with(keyword) {
            return true;
        }
    }
    false
}

#[cfg(any(target_os = "macos", test))]
fn is_code_like(lines: &[OcrLine]) -> bool {
    if lines.is_empty() {
        return false;
    }
    let code_lines = lines
        .iter()
        .filter(|line| line_looks_like_code(&line.text))
        .count();
    if code_lines >= 2 && code_lines * 5 >= lines.len() * 2 {
        return true;
    }
    if lines.len() == 1 && code_lines == 1 {
        let t = lines[0].text.trim();
        return t.contains("::")
            || t.contains("=>")
            || t.contains("->")
            || t.ends_with('{')
            || t.ends_with(';');
    }
    false
}

#[cfg(any(target_os = "macos", test))]
fn latin_lookalike(ch: char) -> Option<char> {
    Some(match ch {
        '\u{0410}' => 'A',
        '\u{0412}' => 'B',
        '\u{0421}' => 'C',
        '\u{0415}' => 'E',
        '\u{041d}' => 'H',
        '\u{0406}' => 'I',
        '\u{0408}' => 'J',
        '\u{041a}' => 'K',
        '\u{041c}' => 'M',
        '\u{041e}' => 'O',
        '\u{0420}' => 'P',
        '\u{0405}' => 'S',
        '\u{0422}' => 'T',
        '\u{0425}' => 'X',
        '\u{0423}' => 'Y',
        '\u{0430}' => 'a',
        '\u{0441}' => 'c',
        '\u{0435}' => 'e',
        '\u{0456}' => 'i',
        '\u{0458}' => 'j',
        '\u{043e}' => 'o',
        '\u{0440}' => 'p',
        '\u{0455}' => 's',
        '\u{0445}' => 'x',
        '\u{0443}' => 'y',
        _ => return None,
    })
}

#[cfg(any(target_os = "macos", test))]
fn fold_lookalikes(text: &str, folds: impl Fn(&str) -> bool) -> String {
    text.split_inclusive(char::is_whitespace)
        .map(|token| {
            if token.is_ascii() || !folds(token) {
                token.to_owned()
            } else {
                token
                    .chars()
                    .map(|ch| latin_lookalike(ch).unwrap_or(ch))
                    .collect()
            }
        })
        .collect()
}

#[cfg(any(target_os = "macos", test))]
fn has_latin(text: &str) -> bool {
    text.chars().any(|ch| ch.is_ascii_alphabetic())
}

#[cfg(any(target_os = "macos", test))]
fn normalise_mixed_script_homoglyphs(text: &str) -> String {
    fold_lookalikes(text, has_latin)
}

#[cfg(any(target_os = "macos", test))]
fn replace_stray_cyrillic(mut lines: Vec<OcrLine>) -> Vec<OcrLine> {
    let is_cyrillic =
        |ch: char| ('\u{0400}'..='\u{052f}').contains(&ch) && latin_lookalike(ch).is_none();
    if lines.iter().any(|line| line.text.chars().any(is_cyrillic)) {
        return lines;
    }
    let code = is_code_like(&lines);
    let latin = lines.iter().any(|line| has_latin(&line.text));
    let folds = |token: &str| {
        code || has_latin(token)
            || (latin && token.chars().filter(|ch| ch.is_alphabetic()).count() == 1)
    };
    for line in &mut lines {
        line.text = fold_lookalikes(&line.text, folds);
        for word in &mut line.words {
            word.text = fold_lookalikes(&word.text, folds);
        }
    }
    lines
}

#[cfg(any(target_os = "macos", test))]
fn filter_structural_lines(lines: Vec<OcrLine>) -> Vec<OcrLine> {
    let anchors: Vec<Rect> = lines
        .iter()
        .filter(|line| !is_structural_char(&line.text) && line.rect.height > 0)
        .map(|line| line.rect)
        .collect();
    if anchors.is_empty() {
        return lines
            .into_iter()
            .filter(|line| !is_structural_char(&line.text))
            .collect();
    }
    let mut heights: Vec<u32> = anchors.iter().map(|rect| rect.height).collect();
    heights.sort_unstable();
    let median_h = heights[heights.len() / 2].max(1);
    let max_dim = median_h * 2 + 4;
    let x_tol = i64::from(median_h.max(16));
    let near_y = i64::from((median_h * 5).max(40));

    lines
        .into_iter()
        .filter(|line| {
            if !is_structural_char(&line.text) {
                return true;
            }
            if line.rect.height == 0 || line.rect.height > max_dim || line.rect.width > max_dim {
                return false;
            }
            let top = i64::from(line.rect.y);
            let bottom = top + i64::from(line.rect.height);
            let left = i64::from(line.rect.x);
            let right = left + i64::from(line.rect.width);

            let has_nearby_anchor = anchors.iter().any(|anchor| {
                let a_top = i64::from(anchor.y);
                let a_bottom = a_top + i64::from(anchor.height);
                let v_gap = if bottom < a_top {
                    a_top - bottom
                } else if a_bottom < top {
                    top - a_bottom
                } else {
                    0
                };
                if v_gap > near_y {
                    return false;
                }
                let a_left = i64::from(anchor.x);
                let a_right = a_left + i64::from(anchor.width);
                right + x_tol * 4 >= a_left && left <= a_right + x_tol * 4
            });
            if !has_nearby_anchor {
                return false;
            }

            anchors.iter().any(|anchor| {
                let a_left = i64::from(anchor.x);
                let a_right = a_left + i64::from(anchor.width);
                if (left - a_left).abs() <= x_tol {
                    return true;
                }
                let a_top = i64::from(anchor.y);
                let a_bottom = a_top + i64::from(anchor.height);
                let overlap_y = (bottom.min(a_bottom) - top.max(a_top)).max(0);
                overlap_y > 0 && left >= a_right - x_tol && left <= a_right + x_tol * 2
            })
        })
        .collect()
}

#[cfg(any(target_os = "macos", test))]
fn is_icon_symbol(ch: char) -> bool {
    if ch.is_alphanumeric() {
        return false;
    }
    !matches!(
        ch,
        '-' | '+'
            | '*'
            | '#'
            | '$'
            | '%'
            | '/'
            | '~'
            | '('
            | ')'
            | '['
            | ']'
            | '{'
            | '}'
            | '"'
            | '\''
            | '>'
            | '<'
            | '!'
            | '&'
            | '_'
            | '|'
            | '='
            | ':'
            | ';'
            | ','
            | '.'
            | '?'
            | '\\'
            | '€'
            | '£'
            | '¥'
    )
}

#[cfg(any(target_os = "macos", test))]
fn is_short_icon_candidate(line: &OcrLine) -> bool {
    if line.words.len() < 2 || line.words.len() > 4 {
        return false;
    }
    let mut chars = line.words[0].text.chars();
    let Some(ch) = chars.next() else {
        return false;
    };
    if chars.next().is_some() {
        return false;
    }
    if !ch.is_alphanumeric() && !is_icon_symbol(ch) {
        return false;
    }
    if !line.words[1]
        .text
        .chars()
        .next()
        .is_some_and(char::is_alphanumeric)
    {
        return false;
    }
    !line_looks_like_code(&line.text)
}

#[cfg(any(target_os = "macos", test))]
fn has_icon_box_geometry(line: &OcrLine) -> bool {
    let first = &line.words[0];
    let second = &line.words[1];
    if first.rect.height == 0 || second.rect.height == 0 || second.rect.width == 0 {
        return false;
    }
    let h = first.rect.height.max(second.rect.height) as f32;
    let gap = second.rect.x - (first.rect.x + first.rect.width as i32);
    if gap >= 6 && (gap as f32) >= h * 0.35 {
        return true;
    }
    let second_chars = second.text.chars().count().max(1) as f32;
    let avg_char_w = second.rect.width as f32 / second_chars;
    let aspect = first.rect.width as f32 / first.rect.height as f32;
    let width_ratio = first.rect.width as f32 / avg_char_w;
    aspect >= 1.15 || (aspect >= 0.95 && width_ratio >= 1.85)
}

#[cfg(any(target_os = "macos", test))]
fn is_list_markers(chars: &[char]) -> bool {
    if chars.len() < 2 {
        return false;
    }
    if chars.iter().all(|c| c.is_ascii_digit()) {
        return true;
    }
    chars
        .windows(2)
        .all(|w| (w[1] as u32) == (w[0] as u32) + 1 && w[0].is_ascii_alphabetic())
}

#[cfg(any(target_os = "macos", test))]
fn vertical_icon_column(idx: usize, lines: &[OcrLine]) -> Option<Option<i32>> {
    let line = &lines[idx];
    let first = &line.words[0];
    let second = &line.words[1];
    if line.rect.height == 0 {
        return None;
    }
    let h = i64::from(line.rect.height);
    let first_x = i64::from(first.rect.x);
    let second_x = i64::from(second.rect.x);
    let max_step_gap = (h * 3).max(40);

    let mut column_items: Vec<(usize, bool)> = Vec::new();
    for (j, other) in lines.iter().enumerate() {
        if other.rect.height == 0 || other.words.is_empty() || other.words.len() > 4 {
            continue;
        }
        if other.rect.height * 2 < line.rect.height || line.rect.height * 2 < other.rect.height {
            continue;
        }
        if j == idx {
            column_items.push((j, true));
            continue;
        }
        if is_short_icon_candidate(other) {
            let o_first_x = i64::from(other.words[0].rect.x);
            let o_second_x = i64::from(other.words[1].rect.x);
            if (o_first_x - first_x).abs() <= (h / 2).max(8)
                && (o_second_x - second_x).abs() <= h.max(16)
            {
                column_items.push((j, true));
            }
        } else {
            let o_x = i64::from(other.rect.x);
            let shift = o_x - first_x;
            if shift >= (h * 3) / 5
                && shift <= (h * 7) / 2
                && (second_x - o_x).abs() < (first_x - o_x).abs()
            {
                column_items.push((j, false));
            }
        }
    }

    column_items.sort_by_key(|&(j, _)| (lines[j].rect.y, lines[j].rect.x));
    let pos = column_items.iter().position(|&(j, _)| j == idx)?;

    let mut start = pos;
    while start > 0 {
        let prev = &lines[column_items[start - 1].0];
        let curr = &lines[column_items[start].0];
        let gap = i64::from(curr.rect.y) - (i64::from(prev.rect.y) + i64::from(prev.rect.height));
        if gap > max_step_gap {
            break;
        }
        start -= 1;
    }
    let mut end = pos + 1;
    while end < column_items.len() {
        let prev = &lines[column_items[end - 1].0];
        let curr = &lines[column_items[end].0];
        let gap = i64::from(curr.rect.y) - (i64::from(prev.rect.y) + i64::from(prev.rect.height));
        if gap > max_step_gap {
            break;
        }
        end += 1;
    }

    let mut clean_label_xs: Vec<i32> = Vec::new();
    let mut aligned_candidates: Vec<usize> = Vec::new();
    for &(j, is_cand) in &column_items[start..end] {
        if j != idx {
            let line_top = i64::from(line.rect.y);
            let line_bottom = line_top + h;
            let o_top = i64::from(lines[j].rect.y);
            let o_bottom = o_top + i64::from(lines[j].rect.height);
            let overlap_y = (line_bottom.min(o_bottom) - line_top.max(o_top)).max(0);
            if overlap_y * 2 >= i64::from(line.rect.height.min(lines[j].rect.height)) {
                continue;
            }
        }
        if is_cand {
            aligned_candidates.push(j);
        } else {
            clean_label_xs.push(lines[j].rect.x);
        }
    }

    if !clean_label_xs.is_empty() {
        clean_label_xs.sort_unstable();
        let median_x = clean_label_xs[clean_label_xs.len() / 2];
        if clean_label_xs.len() >= 2 || aligned_candidates.len() >= 2 {
            return Some(Some(median_x));
        }
    }

    if aligned_candidates.len() >= 3 {
        let chars: Vec<char> = aligned_candidates
            .iter()
            .filter_map(|&j| lines[j].words[0].text.chars().next())
            .collect();
        let has_strong_icon = aligned_candidates.iter().any(|&j| {
            lines[j].words[0]
                .text
                .chars()
                .next()
                .is_some_and(is_icon_symbol)
                || has_icon_box_geometry(&lines[j])
        });
        if has_strong_icon && !is_list_markers(&chars) {
            return Some(None);
        }
    }

    None
}

#[cfg(any(target_os = "macos", test))]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Ink {
    width: u32,
    height: u32,
}

#[cfg(any(target_os = "macos", test))]
fn leading_ink(image: &RgbImage, line: &OcrLine) -> Option<(Ink, Ink)> {
    let first = &line.words[0].rect;
    let second = &line.words[1].rect;
    let left = first.x.max(0) as u32;
    let right = (line.rect.x.max(0) as u32 + line.rect.width).min(image.width());
    let top = line.rect.y.max(0) as u32;
    let bottom = (top + line.rect.height).min(image.height());
    if left >= right || top >= bottom {
        return None;
    }
    let luma = |x: u32, y: u32| image::Pixel::to_luma(image.get_pixel(x, y)).0[0];
    let mut counts = [0u32; 256];
    for y in top..bottom {
        for x in left..right {
            counts[usize::from(luma(x, y))] += 1;
        }
    }
    let paper = (0..=255u8).max_by_key(|&shade| counts[usize::from(shade)])?;
    let contrast = (0..=255u8)
        .filter(|&shade| counts[usize::from(shade)] > 0)
        .map(|shade| shade.abs_diff(paper))
        .max()?;
    let is_ink =
        |x: u32, y: u32| f32::from(luma(x, y).abs_diff(paper)) > f32::from(contrast) * INK_CONTRAST;
    let inked: Vec<bool> = (left..right)
        .map(|x| (top..bottom).any(|y| is_ink(x, y)))
        .collect();

    let until = (second.x + second.width as i32 / 4 - left as i32).max(0) as usize;
    let mut gap = (0, 0);
    let mut at = inked.iter().position(|&ink| ink)?;
    while at < inked.len().min(until) {
        let blank = inked[at..].iter().take_while(|&&ink| !ink).count();
        if blank > gap.1 {
            gap = (at, blank);
        }
        at += blank.max(1);
    }
    let (end, blank) = gap;
    if blank == 0 {
        return None;
    }
    let measure = |from: u32, to: u32| {
        let columns: Vec<u32> = (from..to).filter(|&x| inked[(x - left) as usize]).collect();
        let rows: Vec<u32> = (top..bottom)
            .filter(|&y| columns.iter().any(|&x| is_ink(x, y)))
            .collect();
        Some(Ink {
            width: columns.last()? - columns.first()? + 1,
            height: rows.last()? - rows.first()? + 1,
        })
    };
    Some((
        measure(left, left + end as u32)?,
        measure(left + (end + blank) as u32, right)?,
    ))
}

#[cfg(any(target_os = "macos", test))]
fn cap_height(text: &str, ink: Ink) -> f32 {
    let small = |ch: char| "acegmnopqrsuvwxyz".contains(ch) || !ch.is_alphanumeric();
    let hangs = |ch: char| "gjpqyQ,;()[]{}".contains(ch);
    let above = if text.chars().all(small) {
        SMALL_LETTER
    } else {
        1.0
    };
    let below = if text.chars().any(hangs) { TAIL } else { 0.0 };
    ink.height as f32 / (above + below)
}

#[cfg(any(target_os = "macos", test))]
fn is_drawn_like(ch: char, glyph: Ink, cap: f32) -> bool {
    let (width, height) = match ch {
        '•' | '·' | '◦' | '▪' | '‣' | '–' | '—' => (1.5, 0.85),
        'I' | 'i' | 'l' | '1' | 'j' => (0.75, 1.3),
        'X' | 'x' | 'Х' | 'х' | '×' => (1.1, 1.05),
        'J' | 'Q' => (1.15, 1.3),
        'm' | 'w' => (1.2, 0.8),
        'a' | 'c' | 'e' | 'n' | 'o' | 'r' | 's' | 'u' | 'v' | 'z' => (0.8, 0.8),
        '0'..='9' => (0.8, 1.1),
        'M' | 'W' => (1.35, 1.1),
        'A'..='Z' => (1.05, 1.1),
        '§' | '¶' => (1.5, 1.45),
        '@' => return false,
        _ => (1.45, 1.35),
    };
    glyph.width as f32 <= cap * width + 1.0 && glyph.height as f32 <= cap * height + 1.0
}

#[cfg(any(target_os = "macos", test))]
fn starts_with_text(image: &RgbImage, line: &OcrLine) -> bool {
    let Some(ch) = line.words[0].text.chars().next() else {
        return false;
    };
    let Some((glyph, label)) = leading_ink(image, line) else {
        return false;
    };
    let rest: String = line.words[1..]
        .iter()
        .map(|word| word.text.as_str())
        .collect();
    let cap = cap_height(&rest, label);
    is_drawn_like(ch, glyph, cap)
}

#[cfg(any(target_os = "macos", test))]
fn strip_leading_icons(
    mut lines: Vec<OcrLine>,
    is_text: impl Fn(&OcrLine) -> bool,
) -> Vec<OcrLine> {
    let mut decisions: Vec<Option<Option<i32>>> = Vec::with_capacity(lines.len());
    for idx in 0..lines.len() {
        let line = &lines[idx];
        if !is_short_icon_candidate(line) {
            decisions.push(None);
            continue;
        }
        let Some(ch) = line.words[0].text.chars().next() else {
            decisions.push(None);
            continue;
        };
        let column = vertical_icon_column(idx, &lines);
        let is_common_word = matches!(ch, 'a' | 'A' | 'I');
        let strip = if is_icon_symbol(ch) {
            true
        } else if is_common_word {
            column.is_some()
        } else {
            column.is_some() || has_icon_box_geometry(line)
        };
        if strip && !is_text(line) {
            decisions.push(Some(column.flatten()));
        } else {
            decisions.push(None);
        }
    }

    for (line, decision) in lines.iter_mut().zip(decisions) {
        let Some(anchor_x) = decision else {
            continue;
        };
        if line.words.len() < 2 {
            continue;
        }
        let removed = line.words.remove(0);
        if let Some(rest) = line.text.strip_prefix(&removed.text) {
            line.text = rest.trim_start().to_owned();
        } else {
            line.text = line
                .words
                .iter()
                .map(|w| w.text.as_str())
                .collect::<Vec<_>>()
                .join(" ");
        }
        let mut rect = words_union(&line.words);
        if let Some(label_x) = anchor_x
            && rect.x < label_x
            && rect.x + rect.width as i32 > label_x
        {
            let shift = (label_x - rect.x) as u32;
            rect.x = label_x;
            rect.width = rect.width.saturating_sub(shift);
        }
        line.rect = rect;
    }

    lines
}

#[cfg(any(target_os = "macos", test))]
fn words_union(words: &[crate::ocr::OcrWord]) -> Rect {
    let Some(first) = words.first() else {
        return Rect {
            x: 0,
            y: 0,
            width: 0,
            height: 0,
        };
    };
    let mut left = first.rect.x;
    let mut top = first.rect.y;
    let mut right = i64::from(first.rect.x) + i64::from(first.rect.width);
    let mut bottom = i64::from(first.rect.y) + i64::from(first.rect.height);
    for word in &words[1..] {
        left = left.min(word.rect.x);
        top = top.min(word.rect.y);
        right = right.max(i64::from(word.rect.x) + i64::from(word.rect.width));
        bottom = bottom.max(i64::from(word.rect.y) + i64::from(word.rect.height));
    }
    Rect {
        x: left,
        y: top,
        width: (right - i64::from(left)).max(0) as u32,
        height: (bottom - i64::from(top)).max(0) as u32,
    }
}

#[cfg(any(target_os = "macos", test))]
fn pixel_rect(x: f64, y: f64, width: f64, height: f64, (w, h): (u32, u32)) -> Rect {
    let (w, h) = (f64::from(w), f64::from(h));
    let left = (x * w).floor().clamp(0.0, w);
    let right = ((x + width) * w).ceil().clamp(0.0, w);
    let top = ((1.0 - (y + height)) * h).floor().clamp(0.0, h);
    let bottom = ((1.0 - y) * h).ceil().clamp(0.0, h);
    Rect {
        x: left as i32,
        y: top as i32,
        width: (right - left).max(0.0) as u32,
        height: (bottom - top).max(0.0) as u32,
    }
}

#[cfg(any(target_os = "macos", test))]
fn word_ranges(text: &str) -> Vec<(&str, usize, usize)> {
    let mut words = Vec::new();
    let mut utf16 = 0;
    let mut start: Option<(usize, usize)> = None;
    for (byte, ch) in text.char_indices() {
        if ch.is_whitespace() {
            if let Some((from, from16)) = start.take() {
                words.push((&text[from..byte], from16, utf16 - from16));
            }
        } else if start.is_none() {
            start = Some((byte, utf16));
        }
        utf16 += ch.len_utf16();
    }
    if let Some((from, from16)) = start {
        words.push((&text[from..], from16, utf16 - from16));
    }
    words
}

#[cfg(any(target_os = "macos", test))]
fn pick_languages(preferred: &[String], supported: &[String]) -> Vec<String> {
    let language = |tag: &str| tag.split(['-', '_']).next().unwrap_or("").to_lowercase();
    let mut picked: Vec<String> = Vec::new();
    for tag in preferred {
        let tag_lower = tag.replace('_', "-").to_lowercase();
        let exact = supported
            .iter()
            .find(|s| s.replace('_', "-").to_lowercase() == tag_lower);
        let prefix = || {
            supported
                .iter()
                .filter(|s| {
                    let s = s.replace('_', "-").to_lowercase();
                    tag_lower.starts_with(&format!("{s}-"))
                })
                .max_by_key(|s| s.len())
        };
        let same_language = || {
            supported
                .iter()
                .find(|s| language(s.as_str()) == language(tag.as_str()))
        };
        if let Some(found) = exact.or_else(prefix).or_else(same_language)
            && !picked.contains(found)
        {
            picked.push(found.clone());
        }
    }
    picked
}

#[cfg(target_os = "macos")]
mod mac {
    use image::RgbImage;
    use objc2::{
        AnyThread, msg_send,
        rc::{Retained, autoreleasepool},
        runtime::{AnyClass, NSObjectProtocol},
        sel,
    };
    use objc2_core_foundation::{CFData, CGRect};
    use objc2_core_graphics::{
        CGBitmapInfo, CGColorRenderingIntent, CGColorSpace, CGDataProvider, CGImage,
        CGImageAlphaInfo,
    };
    use objc2_foundation::{NSArray, NSDictionary, NSError, NSLocale, NSRange, NSString};
    use objc2_vision::{
        VNImageRequestHandler, VNRecognizeTextRequest, VNRecognizedText, VNRectangleObservation,
        VNRequest, VNRequestTextRecognitionLevel,
    };

    use super::{
        filter_structural_lines, is_code_like, keep_candidate, normalise_mixed_script_homoglyphs,
        pick_languages, pixel_rect, reading_order, replace_stray_cyrillic, should_upscale,
        starts_with_text, strip_leading_icons, vision_tiles, word_ranges,
    };
    use crate::ocr::{OcrLine, OcrWord};
    use crate::ocr_tiles::{merge_tiles, tile_lines};

    pub fn is_available() -> bool {
        AnyClass::get(c"VNRecognizeTextRequest").is_some()
    }

    pub fn read(image: &RgbImage) -> Option<Result<Vec<OcrLine>, String>> {
        AnyClass::get(c"VNRecognizeTextRequest")?;
        Some(autoreleasepool(|_| recognize(image)))
    }

    fn error_text(err: &NSError) -> String {
        err.localizedDescription().to_string()
    }

    fn cg_image(image: &RgbImage) -> Result<objc2_core_foundation::CFRetained<CGImage>, String> {
        let (width, height) = image.dimensions();
        let (width, height) = (width as usize, height as usize);
        let data = CFData::from_bytes(image.as_raw());
        let provider = CGDataProvider::with_cf_data(Some(&data))
            .ok_or("could not hand the image to Vision")?;
        let space = CGColorSpace::new_device_rgb().ok_or("no RGB colour space")?;
        unsafe {
            CGImage::new(
                width,
                height,
                8,
                24,
                width * 3,
                Some(&space),
                CGBitmapInfo(CGImageAlphaInfo::None.0),
                Some(&provider),
                std::ptr::null(),
                false,
                CGColorRenderingIntent::RenderingIntentDefault,
            )
        }
        .ok_or_else(|| "could not make an image for Vision".to_owned())
    }

    fn languages(request: &VNRecognizeTextRequest) -> Option<Retained<NSArray<NSString>>> {
        if !request.respondsToSelector(sel!(supportedRecognitionLanguagesAndReturnError:)) {
            return None;
        }
        let supported = unsafe { request.supportedRecognitionLanguagesAndReturnError() }.ok()?;
        let supported: Vec<String> = supported.iter().map(|tag| tag.to_string()).collect();
        let preferred: Vec<String> = NSLocale::preferredLanguages()
            .iter()
            .map(|tag| tag.to_string())
            .collect();
        let picked = pick_languages(&preferred, &supported);
        if picked.is_empty() {
            return None;
        }
        let picked: Vec<Retained<NSString>> =
            picked.iter().map(|tag| NSString::from_str(tag)).collect();
        Some(NSArray::from_retained_slice(&picked))
    }

    fn recognize(image: &RgbImage) -> Result<Vec<OcrLine>, String> {
        let upscale = should_upscale(image.dimensions());
        let tiles = vision_tiles(image.dimensions(), upscale);
        if let [_] = tiles.as_slice() {
            return recognize_one(image, upscale).map(replace_stray_cyrillic);
        }
        let mut lines = Vec::new();
        for tile in &tiles {
            let part = tile.crop(image);
            let read = autoreleasepool(|_| recognize_one(&part, upscale))?;
            lines.extend(tile_lines(read, tile));
        }
        Ok(replace_stray_cyrillic(reading_order(merge_tiles(lines))))
    }

    fn recognize_one(image: &RgbImage, upscale: bool) -> Result<Vec<OcrLine>, String> {
        let orig_size = image.dimensions();
        let upscaled;
        let source = if upscale {
            upscaled = image::imageops::resize(
                image,
                orig_size.0 * 2,
                orig_size.1 * 2,
                image::imageops::FilterType::Triangle,
            );
            &upscaled
        } else {
            image
        };
        let cg_image = cg_image(source)?;

        let first = run_text_request(&cg_image, orig_size, true)?;
        let lines = if is_code_like(&first) {
            match run_text_request(&cg_image, orig_size, false) {
                Ok(mut raw) if !raw.is_empty() && raw.len() >= first.len() => {
                    for line in &mut raw {
                        line.text = normalise_mixed_script_homoglyphs(&line.text);
                        for word in &mut line.words {
                            word.text = normalise_mixed_script_homoglyphs(&word.text);
                        }
                    }
                    raw
                }
                _ => first,
            }
        } else {
            first
        };
        Ok(strip_leading_icons(lines, |line| {
            starts_with_text(image, line)
        }))
    }

    fn run_text_request(
        cg_image: &CGImage,
        orig_size: (u32, u32),
        use_language_correction: bool,
    ) -> Result<Vec<OcrLine>, String> {
        let request = VNRecognizeTextRequest::new();
        request.setRecognitionLevel(VNRequestTextRecognitionLevel::Accurate);
        request.setUsesLanguageCorrection(use_language_correction);
        if let Some(languages) = languages(&request) {
            request.setRecognitionLanguages(&languages);
        }

        let handler = unsafe {
            VNImageRequestHandler::initWithCGImage_options(
                VNImageRequestHandler::alloc(),
                cg_image,
                &NSDictionary::new(),
            )
        };
        let requests: &VNRequest = &request;
        handler
            .performRequests_error(&NSArray::from_slice(&[requests]))
            .map_err(|err| error_text(&err))?;

        let Some(observations) = request.results() else {
            return Ok(Vec::new());
        };
        let mut lines = Vec::new();
        for observation in observations.iter() {
            let Some(candidate) = observation.topCandidates(1).firstObject() else {
                continue;
            };
            let full = candidate.string().to_string();
            let text = full.trim();
            let confidence = candidate.confidence();
            if !keep_candidate(text, confidence) {
                continue;
            }
            let rect = to_pixels(unsafe { observation.boundingBox() }, orig_size);
            let words = word_ranges(&full)
                .into_iter()
                .map(|(word, start, length)| OcrWord {
                    text: word.to_owned(),
                    rect: word_box(&candidate, start, length)
                        .map_or(rect, |found| to_pixels(found, orig_size)),
                })
                .collect();
            lines.push(OcrLine {
                text: text.to_owned(),
                rect,
                words,
            });
        }
        Ok(filter_structural_lines(lines))
    }

    fn to_pixels(rect: CGRect, size: (u32, u32)) -> crate::capture::Rect {
        pixel_rect(
            rect.origin.x,
            rect.origin.y,
            rect.size.width,
            rect.size.height,
            size,
        )
    }

    fn word_box(text: &VNRecognizedText, start: usize, length: usize) -> Option<CGRect> {
        let range = NSRange::new(start, length);
        let found: Result<Retained<VNRectangleObservation>, Retained<NSError>> =
            unsafe { msg_send![text, boundingBoxForRange: range, error: _] };
        found
            .ok()
            .map(|observation| unsafe { observation.boundingBox() })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ocr_tiles::tests::boxed;

    fn strip_leading_icons(lines: Vec<OcrLine>) -> Vec<OcrLine> {
        super::strip_leading_icons(lines, |_| false)
    }

    fn texts(lines: Vec<OcrLine>) -> Vec<String> {
        lines.into_iter().map(|line| line.text).collect()
    }

    #[test]
    fn a_long_capture_is_put_in_order_quickly() {
        let started = std::time::Instant::now();
        let column = |name: &str, x: i32| -> Vec<OcrLine> {
            (0..2000)
                .map(|row| boxed(&format!("{name}{row}"), x, 40 + row * 15, 200, 12))
                .collect()
        };
        let order = |lines: &[OcrLine]| {
            let mut mixed = lines.to_vec();
            mixed.sort_by_key(|line| (line.rect.y, -line.rect.x));
            assert_eq!(texts(reading_order(mixed)), texts(lines.to_vec()));
        };
        let mut lines = column("a", 0);
        order(&lines);
        lines.insert(0, boxed("title", 0, 0, 900, 20));
        lines.extend(column("b", 300));
        lines.extend(column("c", 600));
        order(&lines);
        let took = started.elapsed();
        assert!(took.as_secs() < 10, "{took:?}");
    }

    #[test]
    fn columns_whose_rows_never_line_up_are_read_one_by_one() {
        let lines = vec![
            boxed("title", 0, 0, 500, 20),
            boxed("left 1", 0, 30, 100, 20),
            boxed("right 1", 300, 60, 100, 20),
            boxed("left 2", 0, 90, 100, 20),
            boxed("right 2", 300, 120, 100, 20),
        ];
        assert_eq!(
            texts(reading_order(lines)),
            ["title", "left 1", "left 2", "right 1", "right 2"]
        );
    }

    #[test]
    fn a_box_at_the_bottom_left_lands_at_the_bottom_left_in_pixels() {
        assert_eq!(
            pixel_rect(0.0, 0.0, 0.5, 0.5, (200, 100)),
            Rect {
                x: 0,
                y: 50,
                width: 100,
                height: 50,
            }
        );
    }

    #[test]
    fn a_box_near_the_top_is_measured_from_the_top() {
        assert_eq!(
            pixel_rect(0.125, 0.5, 0.25, 0.25, (800, 400)),
            Rect {
                x: 100,
                y: 100,
                width: 200,
                height: 100,
            }
        );
    }

    #[test]
    fn a_box_grows_to_whole_pixels() {
        let rect = pixel_rect(0.101, 0.5, 0.2, 0.101, (10, 10));
        assert_eq!(
            rect,
            Rect {
                x: 1,
                y: 3,
                width: 3,
                height: 2,
            }
        );
    }

    #[test]
    fn a_box_past_the_edges_is_clipped_to_the_image() {
        assert_eq!(
            pixel_rect(-0.2, -0.2, 1.5, 1.5, (100, 50)),
            Rect {
                x: 0,
                y: 0,
                width: 100,
                height: 50,
            }
        );
        let outside = pixel_rect(1.5, 0.2, 0.2, 0.2, (100, 50));
        assert_eq!((outside.x, outside.width), (100, 0));
    }

    #[test]
    fn a_malformed_box_is_empty() {
        let rect = pixel_rect(f64::NAN, 0.0, 0.5, 0.5, (100, 100));
        assert_eq!(rect.width, 0);
    }

    #[test]
    fn short_lines_need_confidence() {
        assert!(!keep_line("xQ", 0.3));
        assert!(!keep_line("xQ", 0.49));
        assert!(keep_line("OK", 0.5));
        assert!(keep_line("OK", 0.9));
    }

    #[test]
    fn single_characters_are_always_dropped() {
        assert!(!keep_line("x", 1.0));
        assert!(!keep_line("", 1.0));
    }

    #[test]
    fn longer_lines_are_kept_however_unsure() {
        assert!(keep_line("New", 0.1));
        assert!(keep_line("Newest", 0.0));
    }

    #[test]
    fn characters_not_bytes_count_towards_a_short_line() {
        assert!(!keep_line("éé", 0.2));
        assert!(keep_line("éé", 0.8));
    }

    #[test]
    fn words_carry_their_utf16_ranges() {
        assert_eq!(
            word_ranges("is:issue  state:open"),
            vec![("is:issue", 0, 8), ("state:open", 10, 10)]
        );
        assert_eq!(word_ranges("  Newest "), vec![("Newest", 2, 6)]);
        assert_eq!(word_ranges(""), vec![]);
    }

    #[test]
    fn word_ranges_count_utf16_units() {
        assert_eq!(
            word_ranges("café 😀 ok"),
            vec![("café", 0, 4), ("😀", 5, 2), ("ok", 8, 2)]
        );
    }

    #[test]
    fn lines_on_one_row_read_left_to_right() {
        let lines = vec![
            boxed("right", 300, 10, 50, 20),
            boxed("below", 0, 40, 50, 20),
            boxed("left", 0, 12, 50, 20),
        ];
        let text: Vec<String> = reading_order(lines)
            .into_iter()
            .map(|line| line.text)
            .collect();
        assert_eq!(text, ["left", "right", "below"]);
    }

    fn tags(tags: &[&str]) -> Vec<String> {
        tags.iter().map(|tag| (*tag).to_owned()).collect()
    }

    #[test]
    fn preferred_languages_are_matched_to_supported_ones() {
        let supported = tags(&["en-US", "fr-FR", "zh-Hans", "zh-Hant", "pt-BR"]);
        assert_eq!(
            pick_languages(&tags(&["fr-FR", "en-GB"]), &supported),
            tags(&["fr-FR", "en-US"])
        );
        assert_eq!(
            pick_languages(&tags(&["zh-Hant-TW", "zh-Hans-CN"]), &supported),
            tags(&["zh-Hant", "zh-Hans"])
        );
        assert_eq!(
            pick_languages(&tags(&["pt_PT", "en", "en-AU"]), &supported),
            tags(&["pt-BR", "en-US"])
        );
    }

    #[test]
    fn unsupported_languages_are_left_out() {
        let supported = tags(&["en-US"]);
        assert_eq!(pick_languages(&tags(&["tlh"]), &supported), tags(&[]));
        assert_eq!(
            pick_languages(&tags(&["tlh", "en-NZ"]), &supported),
            tags(&["en-US"])
        );
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn vision_reads_the_fixture_word() {
        use crate::ocr::{lines_text, tests::FIXTURE_WORD, tests::fixture_png};
        let image = image::open(fixture_png()).unwrap().into_rgb8();
        let Some(read) = read(&image) else {
            return;
        };
        let lines = read.unwrap();
        let text = lines_text(&lines);
        assert!(
            text.to_lowercase().contains(FIXTURE_WORD),
            "Vision read {text:?}"
        );
        let (width, height) = image.dimensions();
        let word = lines
            .iter()
            .flat_map(|line| &line.words)
            .find(|word| word.text.to_lowercase() == FIXTURE_WORD)
            .unwrap_or_else(|| panic!("no word {FIXTURE_WORD:?} in {lines:?}"));
        let rect = word.rect;
        assert!(rect.width > 0 && rect.height > 0, "{rect:?}");
        assert!(rect.x.unsigned_abs() + rect.width <= width, "{rect:?}");
        assert!(rect.y.unsigned_abs() + rect.height <= height, "{rect:?}");
        let middle_y = rect.y.unsigned_abs() + rect.height / 2;
        assert!(
            middle_y > height / 4 && middle_y < height * 3 / 4,
            "{rect:?}"
        );
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn vision_reads_text_across_a_wide_image_once() {
        use crate::ocr::tests::{FIXTURE_WORD, fixture_png};
        let fixture = image::open(fixture_png()).unwrap().into_rgb8();
        let mut wide = RgbImage::from_pixel(9000, 400, image::Rgb([255, 255, 255]));
        let tiles = vision_tiles((9000, 400), false);
        let seam = (tiles[0].rect.width + tiles[1].rect.x.unsigned_abs()) / 2;
        for x in [200, seam - fixture.width() / 2, 8000] {
            image::imageops::overlay(&mut wide, &fixture, i64::from(x), 120);
        }
        let Some(read) = read(&wide) else {
            return;
        };
        let lines = read.unwrap();
        let found = lines
            .iter()
            .flat_map(|line| &line.words)
            .filter(|word| word.text.to_lowercase() == FIXTURE_WORD)
            .count();
        assert_eq!(found, 3, "{lines:?}");
    }

    #[test]
    fn a_capture_is_read_in_tiles_vision_does_not_shrink() {
        let sizes = |size, upscale| -> Vec<(u32, u32)> {
            vision_tiles(size, upscale)
                .iter()
                .map(|tile| (tile.rect.width, tile.rect.height))
                .collect()
        };
        assert_eq!(sizes((900, 500), true), [(900, 500)]);
        assert_eq!(sizes((1920, 1080), true), [(1920, 604); 2]);
        assert_eq!(sizes((3024, 1964), false), [(1768, 1046); 4]);
        assert_eq!(sizes((3840, 2160), false).len(), 6);
        for (width, height) in sizes((1000, 20000), false) {
            assert!(width == 1000 && height <= 1000, "{width} x {height}");
        }
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn vision_reads_small_text_in_large_and_tall_captures() {
        use crate::ocr::tests::{email_rows, emails_read};
        for (columns, rows) in [(8, 98), (2, 260)] {
            let Some(read) = read(&email_rows(columns, rows)) else {
                return;
            };
            let found = emails_read(&read.unwrap());
            let all = (columns * rows) as usize;
            assert!(found >= all * 95 / 100 && found <= all, "{found} of {all}");
        }
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn vision_finds_no_text_in_a_blank_image() {
        let blank = RgbImage::from_pixel(200, 80, image::Rgb([255, 255, 255]));
        if let Some(read) = read(&blank) {
            assert_eq!(read.unwrap(), vec![]);
        }
    }

    fn line_with_words(text: &str, words: &[(&str, i32, i32, u32, u32)]) -> OcrLine {
        let ocr_words: Vec<crate::ocr::OcrWord> = words
            .iter()
            .map(|&(w, x, y, width, height)| crate::ocr::OcrWord {
                text: w.to_owned(),
                rect: Rect {
                    x,
                    y,
                    width,
                    height,
                },
            })
            .collect();
        let rect = words_union(&ocr_words);
        OcrLine {
            text: text.to_owned(),
            rect,
            words: ocr_words,
        }
    }

    #[test]
    fn upscale_applies_only_to_compact_non_empty_crops() {
        assert!(should_upscale((1544, 654)));
        assert!(should_upscale((1664, 706)));
        assert!(should_upscale((UPSCALE_MAX_EDGE, UPSCALE_MAX_EDGE)));
        assert!(!should_upscale((3360, 1890)));
        assert!(!should_upscale((0, 100)));
        assert!(!should_upscale((100, 0)));
    }

    #[test]
    fn code_detection_separates_code_from_ui_and_prose() {
        let code = vec![
            boxed("fn load_config(path: &std::path::Path) {", 67, 70, 800, 33),
            boxed("let items = vec![\"--dry-run\"];", 99, 110, 500, 33),
            boxed("return Ok(items);", 99, 150, 300, 33),
        ];
        assert!(is_code_like(&code));

        let ui = vec![
            boxed(
                "Status: Active (98.5% uptime) — @ops-team #release-2026",
                69,
                71,
                632,
                26,
            ),
            boxed("Export CSV (UTF-8) — 12.5% faster", 98, 264, 407, 26),
            boxed(
                "Filter: status:open, tag:#ocr-test & author:@alex",
                98,
                319,
                549,
                34,
            ),
            boxed(
                "Path: /Users/demo/notes — 3 items (100% synced)",
                64,
                550,
                625,
                34,
            ),
        ];
        assert!(!is_code_like(&ui));

        let prose = vec![
            boxed("Grab-it reads screenshots locally.", 69, 73, 500, 32),
            boxed("Keeping paragraph breaks intact helps.", 69, 117, 520, 31),
        ];
        assert!(!is_code_like(&prose));
    }

    #[test]
    fn structural_lines_are_kept_when_aligned_and_dropped_when_isolated() {
        let kept = filter_structural_lines(vec![
            boxed("fn demo() {", 67, 70, 200, 32),
            boxed("if ready {", 99, 110, 180, 32),
            boxed("work();", 131, 150, 120, 32),
            boxed("}", 99, 190, 16, 32),
            boxed("}", 67, 230, 16, 32),
            boxed(";", 900, 900, 12, 30),
            boxed("]", 67, 270, 120, 120),
        ]);
        let texts: Vec<&str> = kept.iter().map(|l| l.text.as_str()).collect();
        assert_eq!(texts, ["fn demo() {", "if ready {", "work();", "}", "}"]);

        assert!(filter_structural_lines(vec![boxed("}", 50, 50, 16, 30)]).is_empty());
        assert!(keep_candidate("}", 0.3));
        assert!(!keep_candidate("}", 0.29));
        assert!(!keep_candidate("x", 1.0));
    }

    #[test]
    fn icon_stripping_removes_leading_glyphs_without_touching_real_labels() {
        let stripped = strip_leading_icons(vec![
            line_with_words(
                "• Save",
                &[("•", 97, 81, 24, 31), ("Save", 124, 81, 79, 32)],
            ),
            line_with_words(
                "@ Share link",
                &[
                    ("@", 278, 83, 21, 30),
                    ("Share", 302, 83, 88, 30),
                    ("link", 393, 83, 49, 30),
                ],
            ),
            line_with_words(
                "o Settings",
                &[("o", 515, 84, 38, 28), ("Settings", 555, 84, 112, 28)],
            ),
            boxed("Save", 147, 249, 59, 23),
            boxed("Share link", 147, 313, 122, 24),
            boxed("Settings", 145, 375, 106, 27),
            line_with_words(
                "Q Search",
                &[("Q", 102, 436, 25, 29), ("Search", 129, 436, 105, 29)],
            ),
            line_with_words("v OK", &[("v", 104, 506, 17, 22), ("OK", 123, 506, 63, 22)]),
            line_with_words(
                "1 Save",
                &[("1", 731, 252, 10, 19), ("Save", 750, 251, 65, 20)],
            ),
        ]);
        let texts: Vec<&str> = stripped.iter().map(|l| l.text.as_str()).collect();
        assert_eq!(
            texts,
            [
                "Save",
                "Share link",
                "Settings",
                "Save",
                "Share link",
                "Settings",
                "Search",
                "OK",
                "Save",
            ]
        );
        assert_eq!(stripped[0].words.len(), 1);
        assert_eq!(stripped[0].words[0].text, "Save");
        assert_eq!(stripped[0].rect.x, 124);

        let preserved = strip_leading_icons(vec![
            line_with_words(
                "I agree",
                &[("I", 40, 20, 8, 24), ("agree", 52, 20, 65, 24)],
            ),
            line_with_words("A note", &[("A", 40, 60, 14, 24), ("note", 58, 60, 52, 24)]),
            line_with_words(
                "- Save",
                &[("-", 40, 100, 10, 24), ("Save", 54, 100, 56, 24)],
            ),
            line_with_words(
                "1 First",
                &[("1", 40, 200, 12, 24), ("First", 56, 200, 54, 24)],
            ),
            line_with_words(
                "2 Second",
                &[("2", 40, 240, 12, 24), ("Second", 56, 240, 74, 24)],
            ),
            line_with_words(
                "3 Third",
                &[("3", 40, 280, 12, 24), ("Third", 56, 280, 60, 24)],
            ),
        ]);
        let kept_texts: Vec<&str> = preserved.iter().map(|l| l.text.as_str()).collect();
        assert_eq!(
            kept_texts,
            [
                "I agree", "A note", "- Save", "1 First", "2 Second", "3 Third"
            ]
        );

        let bullets_and_prompts = strip_leading_icons(vec![
            line_with_words("- Save", &[("-", 40, 20, 10, 24), ("Save", 62, 20, 56, 24)]),
            line_with_words(
                "- Share link",
                &[
                    ("-", 40, 60, 10, 24),
                    ("Share", 62, 60, 64, 24),
                    ("link", 130, 60, 40, 24),
                ],
            ),
            line_with_words(
                "- Settings",
                &[("-", 40, 100, 10, 24), ("Settings", 62, 100, 88, 24)],
            ),
            line_with_words("$ ls", &[("$", 40, 200, 12, 24), ("ls", 64, 200, 24, 24)]),
            line_with_words("$ pwd", &[("$", 40, 240, 12, 24), ("pwd", 64, 240, 36, 24)]),
            line_with_words("$ id", &[("$", 40, 280, 12, 24), ("id", 64, 280, 24, 24)]),
        ]);
        let kept_bp: Vec<&str> = bullets_and_prompts
            .iter()
            .map(|l| l.text.as_str())
            .collect();
        assert_eq!(
            kept_bp,
            [
                "- Save",
                "- Share link",
                "- Settings",
                "$ ls",
                "$ pwd",
                "$ id"
            ]
        );
    }

    #[test]
    fn reading_order_keeps_header_row_above_two_multiline_columns() {
        let lines = vec![
            boxed("Right Two", 600, 140, 120, 24),
            boxed("Toolbar Right", 400, 20, 120, 24),
            boxed("Left Two", 40, 140, 120, 24),
            boxed("Right One", 600, 100, 120, 24),
            boxed("Toolbar Left", 40, 20, 120, 24),
            boxed("Left One", 40, 100, 120, 24),
        ];
        let ordered: Vec<String> = reading_order(lines).into_iter().map(|l| l.text).collect();
        assert_eq!(
            ordered,
            [
                "Toolbar Left",
                "Toolbar Right",
                "Left One",
                "Left Two",
                "Right One",
                "Right Two",
            ]
        );

        let with_banner = vec![
            boxed("Full Width Banner Across Columns", 40, 20, 680, 24),
            boxed("Right Two", 600, 96, 120, 24),
            boxed("Left One", 40, 60, 120, 24),
            boxed("Right One", 600, 60, 120, 24),
            boxed("Left Two", 40, 96, 120, 24),
        ];
        let ordered_banner: Vec<String> = reading_order(with_banner)
            .into_iter()
            .map(|l| l.text)
            .collect();
        assert_eq!(
            ordered_banner,
            [
                "Full Width Banner Across Columns",
                "Left One",
                "Left Two",
                "Right One",
                "Right Two",
            ]
        );
    }

    #[cfg(target_os = "macos")]
    fn fixture_image(name: &str) -> RgbImage {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests")
            .join("fixtures")
            .join(name);
        image::open(path).unwrap().into_rgb8()
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn vision_reads_small_ui_fixture_cleanly() {
        let image = fixture_image("ocr-small-ui.png");
        let Some(res) = read(&image) else {
            return;
        };
        let text = crate::ocr::lines_text(&res.unwrap());
        assert!(text.contains("100% synced"), "small UI read:\n{text}");
        assert!(!text.contains("svnced"), "small UI read:\n{text}");
        assert!(!text.contains("….."), "malformed ellipsis:\n{text}");
        assert!(text.contains("Confirm & Save"), "small UI read:\n{text}");
        assert!(text.contains("Cancel (Esc)"), "small UI read:\n{text}");
        assert!(
            text.contains("More options…") || text.contains("More options..."),
            "small UI read:\n{text}"
        );
        assert!(
            !text.contains("Confirm & Save Cancel (Esc)"),
            "buttons collapsed onto one line:\n{text}"
        );
    }

    #[test]
    fn mixed_script_homoglyphs_are_folded_only_in_latin_tokens() {
        assert_eq!(
            normalise_mixed_script_homoglyphs("Som\u{0435}(\"js\u{043e}n\") => {"),
            "Some(\"json\") => {"
        );
        assert_eq!(
            normalise_mixed_script_homoglyphs("Привет мир"),
            "Привет мир"
        );
        assert_eq!(
            normalise_mixed_script_homoglyphs("plain ascii"),
            "plain ascii"
        );
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn vision_reads_dark_code_fixture_with_lines_braces_and_indent() {
        let image = fixture_image("ocr-dark-code.png");
        let Some(res) = read(&image) else {
            return;
        };
        let text = crate::ocr::lines_text(&res.unwrap());
        assert!(
            text.contains("-> Result<Vec<String>, io::Error> {")
                || text.contains("→ Result<Vec<String>, io::Error> {"),
            "signature mangled:\n{text}"
        );
        assert!(
            text.contains("--dry-run") && text.contains("--max-width=1280"),
            "missing line 2:\n{text}"
        );
        assert!(
            text.contains("Some(\"json\") => {") || text.contains("Some (\"json\") => {"),
            "match arm mangled or mixed-script:\n{text}"
        );
        assert!(
            text.contains("if !items.is_empty() {"),
            "if line split or mangled:\n{text}"
        );
        assert!(
            text.contains("io::Error::new(io::Error") && text.contains("::InvalidInput"),
            "operators or identifier mangled:\n{text}"
        );
        assert!(!text.contains(": :"), "split `::` operator:\n{text}");
        assert!(
            text.contains("Ok(Vec::new())") || text.contains("Ok (Vec::new())"),
            "Ok line mangled:\n{text}"
        );
        let indented_lines = text
            .lines()
            .filter(|line| line.starts_with("  ") && !line.trim().is_empty())
            .count();
        assert!(
            indented_lines >= 5,
            "indentation lost ({indented_lines}):\n{text}"
        );
        assert!(
            text.contains(
                "dev@mac ~/work/demo % ./scripts/check.sh --strict --out=/var/tmp/report.json"
            ),
            "missing or mangled terminal prompt:\n{text}"
        );
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn vision_reads_two_columns_fixture_with_column_break() {
        let image = fixture_image("ocr-two-columns.png");
        let Some(res) = read(&image) else {
            return;
        };
        let text = crate::ocr::lines_text(&res.unwrap());
        let left_pos = text.find("Third line finishes the left block.");
        let right_pos = text.find("Right Column Heading");
        assert!(
            left_pos.is_some() && right_pos.is_some() && left_pos < right_pos,
            "columns out of order:\n{text}"
        );
        assert!(
            text.contains("Third line finishes the left block.\n\nRight Column Heading"),
            "missing blank line between columns:\n{text}"
        );
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn vision_reads_two_paragraphs_fixture_with_blank_line() {
        let image = fixture_image("ocr-two-paragraphs.png");
        let Some(res) = read(&image) else {
            return;
        };
        let text = crate::ocr::lines_text(&res.unwrap());
        assert!(
            text.contains("documents.\n\nThis second paragraph"),
            "missing blank line between paragraphs:\n{text}"
        );
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn vision_reads_svg_icons_fixture_without_stray_icon_glyphs() {
        let image = fixture_image("ocr-svg-icons.png");
        let Some(res) = read(&image) else {
            return;
        };
        let text = crate::ocr::lines_text(&res.unwrap());
        let lines: Vec<&str> = text.lines().filter(|l| !l.trim().is_empty()).collect();
        assert_eq!(
            lines,
            ["Save", "Share link", "Settings", "Search", "OK"],
            "SVG icon list had stray glyphs:\n{text}"
        );
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn vision_reads_icons_toolbar_fixture_without_stray_glyphs() {
        let image = fixture_image("ocr-icons-toolbar.png");
        let Some(res) = read(&image) else {
            return;
        };
        let text = crate::ocr::lines_text(&res.unwrap());
        for bad in [
            "• Save",
            "@ Share link",
            "o Settings",
            "§ Settings",
            "Q Search",
            "v OK",
            "1 Save",
        ] {
            assert!(!text.contains(bad), "stray icon glyph {bad:?} in:\n{text}");
        }
        for expected in ["Save", "Share link", "Settings", "Search", "OK", "Delete"] {
            assert!(text.contains(expected), "missing {expected:?} in:\n{text}");
        }
    }

    #[test]
    fn a_first_character_that_is_drawn_like_text_is_kept() {
        let list = || {
            vec![
                line_with_words(
                    "J Smith",
                    &[("J", 40, 20, 10, 24), ("Smith", 70, 20, 60, 24)],
                ),
                line_with_words(
                    "5 apples",
                    &[("5", 40, 60, 12, 24), ("apples", 70, 60, 70, 24)],
                ),
                line_with_words(
                    "• Milk",
                    &[("•", 40, 100, 8, 24), ("Milk", 70, 100, 50, 24)],
                ),
            ]
        };
        assert_eq!(
            texts(strip_leading_icons(list())),
            ["Smith", "apples", "Milk"]
        );
        assert_eq!(
            texts(super::strip_leading_icons(list(), |_| true)),
            ["J Smith", "5 apples", "• Milk"]
        );
    }

    #[test]
    fn the_ink_of_a_line_tells_a_character_from_an_icon() {
        let line = |first: &str| {
            line_with_words(
                &format!("{first} Milk"),
                &[(first, 10, 10, 34, 40), ("Milk", 50, 10, 60, 40)],
            )
        };
        let page = |glyph: (u32, u32), paper: u8, ink: u8| {
            let mut page = RgbImage::from_pixel(120, 60, image::Rgb([paper; 3]));
            let mut fill = |left: u32, top: u32, (width, height): (u32, u32)| {
                for (x, y) in
                    (top..top + height).flat_map(|y| (left..left + width).map(move |x| (x, y)))
                {
                    page.put_pixel(x, y, image::Rgb([ink; 3]));
                }
            };
            fill(12, 30 - glyph.1 / 2, glyph);
            fill(50, 20, (56, 20));
            page
        };
        for (paper, ink) in [(255, 20), (20, 230)] {
            for (first, glyph, text) in [
                ("•", (7, 7), true),
                ("•", (28, 28), false),
                ("5", (14, 20), true),
                ("4", (28, 28), false),
                ("o", (14, 15), true),
                ("o", (28, 28), false),
                ("v", (24, 17), false),
                ("J", (12, 20), true),
                ("©", (22, 22), true),
                ("@", (32, 32), false),
                ("@", (24, 26), false),
                ("V", (20, 20), true),
                ("V", (24, 17), false),
                ("W", (27, 20), true),
            ] {
                assert_eq!(
                    starts_with_text(&page(glyph, paper, ink), &line(first)),
                    text,
                    "{first} {glyph:?} on {paper}"
                );
            }
        }
        let blank = RgbImage::from_pixel(120, 60, image::Rgb([255; 3]));
        assert!(!starts_with_text(&blank, &line("•")));
        assert!(!starts_with_text(&RgbImage::new(5, 5), &line("•")));
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn vision_keeps_the_first_character_of_short_lines() {
        let Some(res) = read(&fixture_image("ocr-short-lines.png")) else {
            return;
        };
        assert_eq!(
            texts(res.unwrap()),
            [
                "Attendees",
                "J Smith",
                "T Jones",
                "Shopping list",
                "5 apples",
                "2 pears",
                "R 20.00",
                "≥ 18 years",
                "© 2026 Acme",
                "• Milk",
                "• Bread",
            ]
        );
    }

    #[test]
    fn cyrillic_lookalikes_in_code_become_latin() {
        let read = |lines: &[&str]| {
            let lines = lines
                .iter()
                .zip(0..)
                .map(|(text, row)| boxed(text, 10, 30 * row, 200, 20))
                .collect();
            texts(replace_stray_cyrillic(lines))
        };
        assert_eq!(
            read(&[
                "\u{0456}f (\u{0445} === 1) {",
                "\u{0441} = \u{0430} + \u{0456};",
                "}"
            ]),
            ["if (x === 1) {", "c = a + i;", "}"]
        );
        assert_eq!(
            read(&["\u{0441} = \u{0430};", "\u{0443} = 2;"]),
            ["c = a;", "y = 2;"]
        );
        assert_eq!(
            read(&["Home", "\u{0425} Close", "\u{0410} Nkosi"]),
            ["Home", "X Close", "A Nkosi"]
        );
        for kept in [
            &["if (x) {", "// а это ось", "с = 1;"][..],
            &["НЕТ"],
            &["СМС", "OK"],
            &["і так далі", "OK"],
        ] {
            assert_eq!(read(kept), kept);
        }
    }
}
