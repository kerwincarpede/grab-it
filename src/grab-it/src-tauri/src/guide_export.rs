use std::{
    fs,
    io::{Cursor, Write},
    path::Path,
};

use base64::{Engine, prelude::BASE64_STANDARD};
use zip::{CompressionMethod, ZipWriter, write::SimpleFileOptions};

use crate::whole_file::{WholeFile, replace};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Step {
    pub description: String,
    pub picture: Option<Picture>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Picture {
    pub png: Vec<u8>,
    pub width: u32,
    pub height: u32,
}

impl Step {
    pub fn new(description: String, png: Option<Vec<u8>>) -> Result<Self, String> {
        let picture = png.map(Picture::new).transpose()?;
        Ok(Self {
            description,
            picture,
        })
    }
}

impl Picture {
    fn new(png: Vec<u8>) -> Result<Self, String> {
        let (width, height) = image::ImageReader::new(Cursor::new(&png))
            .with_guessed_format()
            .map_err(|err| err.to_string())?
            .into_dimensions()
            .map_err(|err| format!("a step's image is not valid: {err}"))?;
        Ok(Self { png, width, height })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Format {
    Markdown,
    Html,
    Docx,
    Pptx,
}

impl Format {
    pub fn parse(name: &str) -> Result<Self, String> {
        match name {
            "markdown" | "md" => Ok(Self::Markdown),
            "html" => Ok(Self::Html),
            "docx" => Ok(Self::Docx),
            "pptx" => Ok(Self::Pptx),
            other => Err(format!("cannot export a guide as `{other}`")),
        }
    }
}

pub fn write(format: Format, path: &Path, title: &str, steps: &[Step]) -> Result<(), String> {
    let fail = |err: std::io::Error| format!("could not export the guide: {err}");
    match format {
        Format::Markdown => {
            let stem = path
                .file_stem()
                .map(|stem| stem.to_string_lossy().into_owned())
                .unwrap_or_else(|| "guide".into());
            let folder = path.parent().unwrap_or(Path::new("."));
            let replaced = fs::read(path).unwrap_or_default();
            let replaced = String::from_utf8_lossy(&replaced);
            let images = images_folder(folder, &stem, &replaced);
            let dir = folder.join(&images);
            fs::create_dir_all(&dir).map_err(fail)?;
            let mut written = pictures(steps)
                .map(|(index, picture)| {
                    WholeFile::write(&dir.join(image_name(index)), &picture.png)
                })
                .collect::<Result<Vec<_>, _>>()
                .map_err(fail)?;
            let text = markdown(title, steps, &images);
            written.push(WholeFile::write(path, text.as_bytes()).map_err(fail)?);
            written
                .into_iter()
                .try_for_each(WholeFile::put_in_place)
                .map_err(fail)?;
            remove_unused(&dir, &images, &replaced, &text);
            Ok(())
        }
        Format::Html => replace(path, html(title, steps).as_bytes()).map_err(fail),
        Format::Docx => replace(path, &docx(title, steps)?).map_err(fail),
        Format::Pptx => replace(path, &pptx(title, steps)?).map_err(fail),
    }
}

fn images_folder(folder: &Path, stem: &str, replaced: &str) -> String {
    let names = || {
        std::iter::once(format!("{stem} images"))
            .chain((2..).map(|n| format!("{stem} images ({n})")))
    };
    names()
        .take_while(|name| folder.join(name).exists())
        .find(|name| replaced.contains(&format!("](<{name}/step-")))
        .or_else(|| names().find(|name| !holds_files(&folder.join(name))))
        .unwrap_or_else(|| format!("{stem} images"))
}

fn holds_files(path: &Path) -> bool {
    path.exists() && !fs::read_dir(path).is_ok_and(|mut entries| entries.next().is_none())
}

fn remove_unused(dir: &Path, images: &str, replaced: &str, text: &str) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let link = image_link(images, &entry.file_name().to_string_lossy());
        if replaced.contains(&link)
            && !text.contains(&link)
            && let Err(err) = fs::remove_file(entry.path())
        {
            eprintln!("Grab-it: could not remove the picture of a deleted step: {err}");
        }
    }
}

fn image_link(images: &str, name: &str) -> String {
    format!("](<{images}/{name}>)")
}

pub fn image_name(index: usize) -> String {
    format!("step-{:02}.png", index + 1)
}

fn pictures(steps: &[Step]) -> impl Iterator<Item = (usize, &Picture)> {
    steps
        .iter()
        .enumerate()
        .filter_map(|(index, step)| Some((index, step.picture.as_ref()?)))
}

fn label(index: usize, step: &Step) -> String {
    let text = step.description.trim();
    if text.is_empty() {
        format!("Step {}", index + 1)
    } else {
        text.to_owned()
    }
}

pub fn markdown(title: &str, steps: &[Step], images: &str) -> String {
    let mut out = format!("# {}\n", escape_markdown(title));
    for (index, step) in steps.iter().enumerate() {
        let text = escape_markdown(&label(index, step)).replace('\n', "<br>");
        out.push_str(&format!("\n## {}. {text}\n", index + 1));
        if step.picture.is_some() {
            out.push_str(&format!(
                "\n![Step {}{}\n",
                index + 1,
                image_link(images, &image_name(index))
            ));
        }
    }
    out
}

pub fn markdown_text(title: &str, steps: &[Step]) -> String {
    let mut out = format!("# {}\n\n", escape_markdown(title));
    for (index, step) in steps.iter().enumerate() {
        let number = format!("{}. ", index + 1);
        let next_line = format!("  \n{}", " ".repeat(number.len()));
        let text = escape_markdown(&label(index, step)).replace('\n', &next_line);
        out.push_str(&format!("{number}{text}\n"));
    }
    out
}

fn escape_markdown(text: &str) -> String {
    let text = text
        .replace("\r\n", "\n")
        .replace(['\r', '\u{b}', '\u{c}'], "\n");
    let lines: Vec<String> = text.lines().map(escape_markdown_line).collect();
    lines.join("\n")
}

fn escape_markdown_line(line: &str) -> String {
    let line = line.trim();
    let digits = line.chars().take_while(char::is_ascii_digit).count();
    let mut out = String::with_capacity(line.len());
    let mut before = ' ';
    let mut chars = line.chars().enumerate().peekable();
    while let Some((at, ch)) = chars.next() {
        let after = chars.peek().map_or(' ', |(_, ch)| *ch);
        let special = match ch {
            '\\' | '`' | '*' | '[' | ']' | '<' | '>' | '~' | '|' | '#' => true,
            '_' => !(before.is_alphanumeric() && after.is_alphanumeric()),
            '&' => after.is_ascii_alphanumeric() || after == '#',
            '-' | '+' | '=' => at == 0,
            '.' | ')' => at > 0 && at == digits && after == ' ',
            _ => false,
        };
        if special {
            out.push('\\');
        }
        out.push(ch);
        before = ch;
    }
    out
}

pub fn escape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for ch in text.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&apos;"),
            '\u{b}' | '\u{c}' => out.push('\n'),
            '\t' | '\n' | '\r' | ' '.. if !matches!(ch, '\u{fffe}' | '\u{ffff}') => out.push(ch),
            _ => {}
        }
    }
    out
}

pub fn html(title: &str, steps: &[Step]) -> String {
    let title = escape(title);
    let mut out = format!(
        "<!doctype html>\n<html lang=\"en\">\n<head>\n<meta charset=\"utf-8\">\n<title>{title}</title>\n\
<style>body{{font-family:system-ui,sans-serif;max-width:960px;margin:2rem auto;padding:0 1rem;color:#1f2328}}\
img{{max-width:100%;border:1px solid #d0d7de;border-radius:6px}}h2{{margin-top:2rem}}</style>\n</head>\n<body>\n<h1>{title}</h1>\n"
    );
    for (index, step) in steps.iter().enumerate() {
        out.push_str(&format!(
            "<section>\n<h2>{}. {}</h2>\n",
            index + 1,
            escape(&label(index, step))
                .replace("\r\n", "\n")
                .replace(['\r', '\n'], "<br>"),
        ));
        if let Some(picture) = &step.picture {
            out.push_str(&format!(
                "<img src=\"data:image/png;base64,{}\" alt=\"Step {}\" width=\"{}\">\n",
                BASE64_STANDARD.encode(&picture.png),
                index + 1,
                picture.width
            ));
        }
        out.push_str("</section>\n");
    }
    out.push_str("</body>\n</html>\n");
    out
}

const EMU_PER_PIXEL: u64 = 9525;

pub fn fit_emu(width: u32, height: u32, max: (u64, u64)) -> (u64, u64) {
    let w = u64::from(width.max(1)) * EMU_PER_PIXEL;
    let h = u64::from(height.max(1)) * EMU_PER_PIXEL;
    let scale = (max.0 as f64 / w as f64)
        .min(max.1 as f64 / h as f64)
        .min(1.0);
    (
        ((w as f64 * scale).round() as u64).max(1),
        ((h as f64 * scale).round() as u64).max(1),
    )
}

struct Package {
    zip: ZipWriter<Cursor<Vec<u8>>>,
}

impl Package {
    fn new() -> Self {
        Self {
            zip: ZipWriter::new(Cursor::new(Vec::new())),
        }
    }

    fn add(&mut self, name: &str, bytes: &[u8]) -> Result<(), String> {
        let options = if name.ends_with(".png") {
            SimpleFileOptions::default().compression_method(CompressionMethod::Stored)
        } else {
            SimpleFileOptions::default()
        };
        self.zip
            .start_file(name, options)
            .map_err(|err| err.to_string())?;
        self.zip.write_all(bytes).map_err(|err| err.to_string())
    }

    fn finish(self) -> Result<Vec<u8>, String> {
        self.zip
            .finish()
            .map(Cursor::into_inner)
            .map_err(|err| err.to_string())
    }
}

const XML_HEAD: &str = "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n";
const REL_IMAGE: &str = "http://schemas.openxmlformats.org/officeDocument/2006/relationships/image";
const REL_DOCUMENT: &str =
    "http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument";

fn root_rels(target: &str) -> String {
    format!(
        "{XML_HEAD}<Relationships xmlns=\"http://schemas.openxmlformats.org/package/2006/relationships\">\
<Relationship Id=\"rId1\" Type=\"{REL_DOCUMENT}\" Target=\"{target}\"/></Relationships>"
    )
}

fn pic(id: usize, name: &str, rel: &str, cx: u64, cy: u64, x: u64, y: u64) -> String {
    format!(
        "<pic:pic xmlns:pic=\"http://schemas.openxmlformats.org/drawingml/2006/picture\">\
<pic:nvPicPr><pic:cNvPr id=\"{id}\" name=\"{name}\"/><pic:cNvPicPr/></pic:nvPicPr>\
<pic:blipFill><a:blip r:embed=\"{rel}\"/><a:stretch><a:fillRect/></a:stretch></pic:blipFill>\
<pic:spPr><a:xfrm><a:off x=\"{x}\" y=\"{y}\"/><a:ext cx=\"{cx}\" cy=\"{cy}\"/></a:xfrm>\
<a:prstGeom prst=\"rect\"><a:avLst/></a:prstGeom></pic:spPr></pic:pic>"
    )
}

pub fn docx(title: &str, steps: &[Step]) -> Result<Vec<u8>, String> {
    const MAX: (u64, u64) = (5_486_400, 7_315_200);
    let mut body = format!(
        "<w:p><w:pPr><w:pStyle w:val=\"Title\"/></w:pPr><w:r><w:t xml:space=\"preserve\">{}</w:t></w:r></w:p>",
        escape(title)
    );
    let mut rels = String::new();
    for (index, step) in steps.iter().enumerate() {
        let n = index + 1;
        body.push_str(&format!(
            "<w:p><w:pPr><w:pStyle w:val=\"Heading1\"/></w:pPr><w:r><w:t xml:space=\"preserve\">{n}. {}</w:t></w:r></w:p>",
            escape(&label(index, step))
        ));
        let Some(picture) = &step.picture else {
            continue;
        };
        let rel = format!("rIdImg{n}");
        let (cx, cy) = fit_emu(picture.width, picture.height, MAX);
        body.push_str(&format!(
            "<w:p><w:r><w:drawing><wp:inline distT=\"0\" distB=\"0\" distL=\"0\" distR=\"0\">\
<wp:extent cx=\"{cx}\" cy=\"{cy}\"/><wp:docPr id=\"{n}\" name=\"Step {n}\"/>\
<wp:cNvGraphicFramePr><a:graphicFrameLocks noChangeAspect=\"1\"/></wp:cNvGraphicFramePr>\
<a:graphic><a:graphicData uri=\"http://schemas.openxmlformats.org/drawingml/2006/picture\">{}</a:graphicData></a:graphic>\
</wp:inline></w:drawing></w:r></w:p>",
            pic(n, &image_name(index), &rel, cx, cy, 0, 0)
        ));
        rels.push_str(&format!(
            "<Relationship Id=\"{rel}\" Type=\"{REL_IMAGE}\" Target=\"media/{}\"/>",
            image_name(index)
        ));
    }
    let document = format!(
        "{XML_HEAD}<w:document xmlns:w=\"http://schemas.openxmlformats.org/wordprocessingml/2006/main\" \
xmlns:r=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships\" \
xmlns:wp=\"http://schemas.openxmlformats.org/drawingml/2006/wordprocessingDrawing\" \
xmlns:a=\"http://schemas.openxmlformats.org/drawingml/2006/main\">\
<w:body>{body}<w:sectPr><w:pgSz w:w=\"12240\" w:h=\"15840\"/>\
<w:pgMar w:top=\"1440\" w:right=\"1440\" w:bottom=\"1440\" w:left=\"1440\" w:header=\"720\" w:footer=\"720\" w:gutter=\"0\"/></w:sectPr></w:body></w:document>"
    );
    let document_rels = format!(
        "{XML_HEAD}<Relationships xmlns=\"http://schemas.openxmlformats.org/package/2006/relationships\">\
<Relationship Id=\"rIdStyles\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/styles\" Target=\"styles.xml\"/>{rels}</Relationships>"
    );
    let styles = format!(
        "{XML_HEAD}<w:styles xmlns:w=\"http://schemas.openxmlformats.org/wordprocessingml/2006/main\">\
<w:style w:type=\"paragraph\" w:default=\"1\" w:styleId=\"Normal\"><w:name w:val=\"Normal\"/><w:pPr><w:spacing w:after=\"160\"/></w:pPr><w:rPr><w:sz w:val=\"22\"/></w:rPr></w:style>\
<w:style w:type=\"paragraph\" w:styleId=\"Title\"><w:name w:val=\"Title\"/><w:basedOn w:val=\"Normal\"/><w:next w:val=\"Normal\"/><w:qFormat/><w:rPr><w:sz w:val=\"52\"/></w:rPr></w:style>\
<w:style w:type=\"paragraph\" w:styleId=\"Heading1\"><w:name w:val=\"heading 1\"/><w:basedOn w:val=\"Normal\"/><w:next w:val=\"Normal\"/><w:qFormat/>\
<w:pPr><w:keepNext/><w:spacing w:before=\"360\" w:after=\"120\"/><w:outlineLvl w:val=\"0\"/></w:pPr><w:rPr><w:b/><w:sz w:val=\"30\"/></w:rPr></w:style></w:styles>"
    );
    let content_types = format!(
        "{XML_HEAD}<Types xmlns=\"http://schemas.openxmlformats.org/package/2006/content-types\">\
<Default Extension=\"rels\" ContentType=\"application/vnd.openxmlformats-package.relationships+xml\"/>\
<Default Extension=\"xml\" ContentType=\"application/xml\"/><Default Extension=\"png\" ContentType=\"image/png\"/>\
<Override PartName=\"/word/document.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml\"/>\
<Override PartName=\"/word/styles.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.wordprocessingml.styles+xml\"/></Types>"
    );
    let mut package = Package::new();
    package.add("[Content_Types].xml", content_types.as_bytes())?;
    package.add("_rels/.rels", root_rels("word/document.xml").as_bytes())?;
    package.add("word/document.xml", document.as_bytes())?;
    package.add("word/_rels/document.xml.rels", document_rels.as_bytes())?;
    package.add("word/styles.xml", styles.as_bytes())?;
    for (index, picture) in pictures(steps) {
        package.add(&format!("word/media/{}", image_name(index)), &picture.png)?;
    }
    package.finish()
}

const SLIDE_WIDTH: u64 = 12_192_000;
const SLIDE_HEIGHT: u64 = 6_858_000;
const HEADING_TOP: u64 = 228_600;
const HEADING_HEIGHT: u64 = 914_400;
const NS_PML: &str = "xmlns:a=\"http://schemas.openxmlformats.org/drawingml/2006/main\" \
xmlns:r=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships\" \
xmlns:p=\"http://schemas.openxmlformats.org/presentationml/2006/main\"";
const EMPTY_TREE: &str = "<p:nvGrpSpPr><p:cNvPr id=\"1\" name=\"\"/><p:cNvGrpSpPr/><p:nvPr/></p:nvGrpSpPr>\
<p:grpSpPr><a:xfrm><a:off x=\"0\" y=\"0\"/><a:ext cx=\"0\" cy=\"0\"/><a:chOff x=\"0\" y=\"0\"/><a:chExt cx=\"0\" cy=\"0\"/></a:xfrm></p:grpSpPr>";

fn text_box(id: usize, text: &str, y: u64, height: u64, size: u32, bold: bool) -> String {
    format!(
        "<p:sp><p:nvSpPr><p:cNvPr id=\"{id}\" name=\"Text {id}\"/><p:cNvSpPr txBox=\"1\"/><p:nvPr/></p:nvSpPr>\
<p:spPr><a:xfrm><a:off x=\"457200\" y=\"{y}\"/><a:ext cx=\"11277600\" cy=\"{height}\"/></a:xfrm><a:prstGeom prst=\"rect\"><a:avLst/></a:prstGeom></p:spPr>\
<p:txBody><a:bodyPr wrap=\"square\" anchor=\"ctr\"><a:normAutofit/></a:bodyPr><a:lstStyle/><a:p><a:r><a:rPr lang=\"en-US\" sz=\"{size}\" b=\"{}\"/><a:t>{}</a:t></a:r></a:p></p:txBody></p:sp>",
        u8::from(bold),
        escape(text)
    )
}

const EMU_PER_POINT: u64 = 12_700;

fn text_height(text: &str, size: u32) -> u64 {
    const LINE_WIDTH: f64 = 870.0;
    let points = f64::from(size) / 100.0;
    let wide = |ch: char| if ch >= '\u{1100}' { 1.0 } else { 0.6 };
    let lines: f64 = text
        .lines()
        .map(|line| (line.chars().map(wide).sum::<f64>() * points / LINE_WIDTH).ceil())
        .map(|lines| lines.max(1.0))
        .sum();
    ((lines * points * 1.2 + 7.2) * EMU_PER_POINT as f64) as u64
}

fn heading_fit(text: &str) -> (u32, u64) {
    const SIZES: [u32; 4] = [2400, 2000, 1600, 1400];
    SIZES
        .into_iter()
        .map(|size| (size, HEADING_HEIGHT))
        .find(|(size, height)| text_height(text, *size) <= *height)
        .unwrap_or_else(|| {
            let height = text_height(text, 1200).clamp(HEADING_HEIGHT, SLIDE_HEIGHT / 2);
            (1200, height)
        })
}

fn slide_rels(extra: &str) -> String {
    format!(
        "{XML_HEAD}<Relationships xmlns=\"http://schemas.openxmlformats.org/package/2006/relationships\">\
<Relationship Id=\"rId1\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/slideLayout\" Target=\"../slideLayouts/slideLayout1.xml\"/>{extra}</Relationships>"
    )
}

pub fn pptx(title: &str, steps: &[Step]) -> Result<Vec<u8>, String> {
    let mut slides: Vec<(String, String)> = vec![(
        format!(
            "{XML_HEAD}<p:sld {NS_PML}><p:cSld><p:spTree>{EMPTY_TREE}{}</p:spTree></p:cSld><p:clrMapOvr><a:masterClrMapping/></p:clrMapOvr></p:sld>",
            text_box(2, title, 2_743_200, 1_371_600, 4000, true)
        ),
        slide_rels(""),
    )];
    for (index, step) in steps.iter().enumerate() {
        let heading = format!("{}. {}", index + 1, label(index, step));
        let (size, height) = heading_fit(&heading);
        let top = HEADING_TOP + height + 137_160;
        let max = (SLIDE_WIDTH - 914_400, SLIDE_HEIGHT - top - 457_200);
        let image = step.picture.as_ref().map_or_else(String::new, |picture| {
            let (cx, cy) = fit_emu(picture.width, picture.height, max);
            let x = (SLIDE_WIDTH - cx) / 2;
            pic(3, &image_name(index), "rId2", cx, cy, x, top)
                .replace("pic:pic", "p:pic")
                .replace("pic:nvPicPr", "p:nvPicPr")
                .replace("pic:cNvPr", "p:cNvPr")
                .replace("pic:cNvPicPr", "p:cNvPicPr")
                .replace("<p:cNvPicPr/>", "<p:cNvPicPr/><p:nvPr/>")
                .replace("pic:blipFill", "p:blipFill")
                .replace("pic:spPr", "p:spPr")
                .replace(
                    " xmlns:pic=\"http://schemas.openxmlformats.org/drawingml/2006/picture\"",
                    "",
                )
        });
        let xml = format!(
            "{XML_HEAD}<p:sld {NS_PML} xmlns:pic=\"http://schemas.openxmlformats.org/drawingml/2006/picture\"><p:cSld><p:spTree>{EMPTY_TREE}{}{}</p:spTree></p:cSld><p:clrMapOvr><a:masterClrMapping/></p:clrMapOvr></p:sld>",
            text_box(2, &heading, HEADING_TOP, height, size, true),
            image
        );
        let rels = if image.is_empty() {
            slide_rels("")
        } else {
            slide_rels(&format!(
                "<Relationship Id=\"rId2\" Type=\"{REL_IMAGE}\" Target=\"../media/{}\"/>",
                image_name(index)
            ))
        };
        slides.push((xml, rels));
    }

    let mut slide_ids = String::new();
    let mut presentation_rels = String::from(
        "<Relationship Id=\"rId1\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/slideMaster\" Target=\"slideMasters/slideMaster1.xml\"/>\
<Relationship Id=\"rId2\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/theme\" Target=\"theme/theme1.xml\"/>",
    );
    let mut overrides = String::new();
    for n in 1..=slides.len() {
        slide_ids.push_str(&format!(
            "<p:sldId id=\"{}\" r:id=\"rIdSlide{n}\"/>",
            255 + n
        ));
        presentation_rels.push_str(&format!(
            "<Relationship Id=\"rIdSlide{n}\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/slide\" Target=\"slides/slide{n}.xml\"/>"
        ));
        overrides.push_str(&format!(
            "<Override PartName=\"/ppt/slides/slide{n}.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.presentationml.slide+xml\"/>"
        ));
    }
    let presentation = format!(
        "{XML_HEAD}<p:presentation {NS_PML}><p:sldMasterIdLst><p:sldMasterId id=\"2147483648\" r:id=\"rId1\"/></p:sldMasterIdLst>\
<p:sldIdLst>{slide_ids}</p:sldIdLst><p:sldSz cx=\"{SLIDE_WIDTH}\" cy=\"{SLIDE_HEIGHT}\"/><p:notesSz cx=\"6858000\" cy=\"9144000\"/></p:presentation>"
    );
    let rels_head =
        "<Relationships xmlns=\"http://schemas.openxmlformats.org/package/2006/relationships\">";
    let master = format!(
        "{XML_HEAD}<p:sldMaster {NS_PML}><p:cSld><p:bg><p:bgRef idx=\"1001\"><a:schemeClr val=\"bg1\"/></p:bgRef></p:bg><p:spTree>{EMPTY_TREE}</p:spTree></p:cSld>\
<p:clrMap bg1=\"lt1\" tx1=\"dk1\" bg2=\"lt2\" tx2=\"dk2\" accent1=\"accent1\" accent2=\"accent2\" accent3=\"accent3\" accent4=\"accent4\" accent5=\"accent5\" accent6=\"accent6\" hlink=\"hlink\" folHlink=\"folHlink\"/>\
<p:sldLayoutIdLst><p:sldLayoutId id=\"2147483649\" r:id=\"rId1\"/></p:sldLayoutIdLst></p:sldMaster>"
    );
    let master_rels = format!(
        "{XML_HEAD}{rels_head}<Relationship Id=\"rId1\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/slideLayout\" Target=\"../slideLayouts/slideLayout1.xml\"/>\
<Relationship Id=\"rId2\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/theme\" Target=\"../theme/theme1.xml\"/></Relationships>"
    );
    let layout = format!(
        "{XML_HEAD}<p:sldLayout {NS_PML} type=\"blank\" preserve=\"1\"><p:cSld name=\"Blank\"><p:spTree>{EMPTY_TREE}</p:spTree></p:cSld>\
<p:clrMapOvr><a:masterClrMapping/></p:clrMapOvr></p:sldLayout>"
    );
    let layout_rels = format!(
        "{XML_HEAD}{rels_head}<Relationship Id=\"rId1\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/slideMaster\" Target=\"../slideMasters/slideMaster1.xml\"/></Relationships>"
    );
    let content_types = format!(
        "{XML_HEAD}<Types xmlns=\"http://schemas.openxmlformats.org/package/2006/content-types\">\
<Default Extension=\"rels\" ContentType=\"application/vnd.openxmlformats-package.relationships+xml\"/>\
<Default Extension=\"xml\" ContentType=\"application/xml\"/><Default Extension=\"png\" ContentType=\"image/png\"/>\
<Override PartName=\"/ppt/presentation.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.presentationml.presentation.main+xml\"/>\
<Override PartName=\"/ppt/slideMasters/slideMaster1.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.presentationml.slideMaster+xml\"/>\
<Override PartName=\"/ppt/slideLayouts/slideLayout1.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.presentationml.slideLayout+xml\"/>\
<Override PartName=\"/ppt/theme/theme1.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.theme+xml\"/>{overrides}</Types>"
    );

    let mut package = Package::new();
    package.add("[Content_Types].xml", content_types.as_bytes())?;
    package.add("_rels/.rels", root_rels("ppt/presentation.xml").as_bytes())?;
    package.add("ppt/presentation.xml", presentation.as_bytes())?;
    package.add(
        "ppt/_rels/presentation.xml.rels",
        format!("{XML_HEAD}{rels_head}{presentation_rels}</Relationships>").as_bytes(),
    )?;
    package.add("ppt/slideMasters/slideMaster1.xml", master.as_bytes())?;
    package.add(
        "ppt/slideMasters/_rels/slideMaster1.xml.rels",
        master_rels.as_bytes(),
    )?;
    package.add("ppt/slideLayouts/slideLayout1.xml", layout.as_bytes())?;
    package.add(
        "ppt/slideLayouts/_rels/slideLayout1.xml.rels",
        layout_rels.as_bytes(),
    )?;
    package.add("ppt/theme/theme1.xml", THEME.as_bytes())?;
    for (index, (xml, rels)) in slides.iter().enumerate() {
        let n = index + 1;
        package.add(&format!("ppt/slides/slide{n}.xml"), xml.as_bytes())?;
        package.add(
            &format!("ppt/slides/_rels/slide{n}.xml.rels"),
            rels.as_bytes(),
        )?;
    }
    for (index, picture) in pictures(steps) {
        package.add(&format!("ppt/media/{}", image_name(index)), &picture.png)?;
    }
    package.finish()
}

const THEME: &str = "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n\
<a:theme xmlns:a=\"http://schemas.openxmlformats.org/drawingml/2006/main\" name=\"Grab-it\"><a:themeElements>\
<a:clrScheme name=\"Grab-it\"><a:dk1><a:srgbClr val=\"1F2328\"/></a:dk1><a:lt1><a:srgbClr val=\"FFFFFF\"/></a:lt1>\
<a:dk2><a:srgbClr val=\"44546A\"/></a:dk2><a:lt2><a:srgbClr val=\"E7E6E6\"/></a:lt2>\
<a:accent1><a:srgbClr val=\"E5484D\"/></a:accent1><a:accent2><a:srgbClr val=\"F5A524\"/></a:accent2>\
<a:accent3><a:srgbClr val=\"30A46C\"/></a:accent3><a:accent4><a:srgbClr val=\"0090FF\"/></a:accent4>\
<a:accent5><a:srgbClr val=\"8E4EC6\"/></a:accent5><a:accent6><a:srgbClr val=\"70AD47\"/></a:accent6>\
<a:hlink><a:srgbClr val=\"0563C1\"/></a:hlink><a:folHlink><a:srgbClr val=\"954F72\"/></a:folHlink></a:clrScheme>\
<a:fontScheme name=\"Grab-it\"><a:majorFont><a:latin typeface=\"Calibri\"/><a:ea typeface=\"\"/><a:cs typeface=\"\"/></a:majorFont>\
<a:minorFont><a:latin typeface=\"Calibri\"/><a:ea typeface=\"\"/><a:cs typeface=\"\"/></a:minorFont></a:fontScheme>\
<a:fmtScheme name=\"Grab-it\"><a:fillStyleLst><a:solidFill><a:schemeClr val=\"phClr\"/></a:solidFill>\
<a:solidFill><a:schemeClr val=\"phClr\"/></a:solidFill><a:solidFill><a:schemeClr val=\"phClr\"/></a:solidFill></a:fillStyleLst>\
<a:lnStyleLst><a:ln w=\"6350\"><a:solidFill><a:schemeClr val=\"phClr\"/></a:solidFill></a:ln>\
<a:ln w=\"12700\"><a:solidFill><a:schemeClr val=\"phClr\"/></a:solidFill></a:ln>\
<a:ln w=\"19050\"><a:solidFill><a:schemeClr val=\"phClr\"/></a:solidFill></a:ln></a:lnStyleLst>\
<a:effectStyleLst><a:effectStyle><a:effectLst/></a:effectStyle><a:effectStyle><a:effectLst/></a:effectStyle>\
<a:effectStyle><a:effectLst/></a:effectStyle></a:effectStyleLst>\
<a:bgFillStyleLst><a:solidFill><a:schemeClr val=\"phClr\"/></a:solidFill><a:solidFill><a:schemeClr val=\"phClr\"/></a:solidFill>\
<a:solidFill><a:schemeClr val=\"phClr\"/></a:solidFill></a:bgFillStyleLst></a:fmtScheme></a:themeElements></a:theme>";

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Read;

    fn png(width: u32, height: u32) -> Vec<u8> {
        let image = image::RgbaImage::from_pixel(width, height, image::Rgba([1, 2, 3, 255]));
        let mut bytes = Vec::new();
        image
            .write_to(&mut Cursor::new(&mut bytes), image::ImageFormat::Png)
            .unwrap();
        bytes
    }

    fn steps() -> Vec<Step> {
        vec![
            Step::new("Open the <File> menu".into(), Some(png(40, 30))).unwrap(),
            Step::new(" ".into(), Some(png(20, 10))).unwrap(),
            Step::new("Click Save & close".into(), Some(png(10, 10))).unwrap(),
        ]
    }

    fn entry(archive: &[u8], name: &str) -> String {
        let mut zip = zip::ZipArchive::new(Cursor::new(archive)).unwrap();
        let mut text = String::new();
        zip.by_name(name)
            .unwrap()
            .read_to_string(&mut text)
            .unwrap();
        text
    }

    fn names(archive: &[u8]) -> Vec<String> {
        let zip = zip::ZipArchive::new(Cursor::new(archive)).unwrap();
        zip.file_names()
            .map(|name| name.unwrap().into_owned())
            .collect()
    }

    #[test]
    fn steps_know_their_image_size() {
        let step = Step::new("x".into(), Some(png(40, 30))).unwrap();
        let picture = step.picture.unwrap();
        assert_eq!((picture.width, picture.height), (40, 30));
        assert!(Step::new("x".into(), Some(b"not a png".to_vec())).is_err());
    }

    #[test]
    fn a_step_without_a_picture_keeps_its_number_and_description() {
        let mut steps = steps();
        steps[1] = Step::new("Pick a file".into(), None).unwrap();

        let text = markdown("G", &steps, "i");
        assert!(text.contains("## 2. Pick a file\n\n## 3. Click Save & close\n\n![Step 3]"));

        let page = html("G", &steps);
        assert!(page.contains("<h2>2. Pick a file</h2>\n</section>"));
        assert!(page.contains("<h2>3. Click Save &amp; close</h2>\n<img"));

        let word = docx("G", &steps).unwrap();
        let document = entry(&word, "word/document.xml");
        assert!(document.contains("2. Pick a file") && document.contains("3. Click Save"));
        assert_eq!(document.matches("<wp:inline").count(), 2);
        assert!(!entry(&word, "word/_rels/document.xml.rels").contains("step-02.png"));

        let deck = pptx("G", &steps).unwrap();
        let slide = entry(&deck, "ppt/slides/slide3.xml");
        assert!(slide.contains("2. Pick a file") && !slide.contains("<p:pic>"));
        assert!(!entry(&deck, "ppt/slides/_rels/slide3.xml.rels").contains("rId2"));
        for file in names(&word).iter().chain(&names(&deck)) {
            assert!(!file.ends_with("step-02.png"), "{file}");
        }
    }

    #[test]
    fn formats_are_named() {
        assert_eq!(Format::parse("markdown"), Ok(Format::Markdown));
        assert_eq!(Format::parse("html"), Ok(Format::Html));
        assert_eq!(Format::parse("docx"), Ok(Format::Docx));
        assert_eq!(Format::parse("pptx"), Ok(Format::Pptx));
        assert!(Format::parse("pdf").is_err());
    }

    #[test]
    fn markdown_numbers_each_step_and_links_its_image() {
        let text = markdown("My guide", &steps(), "My guide images");
        assert!(text.starts_with("# My guide\n"));
        assert!(text.contains(
            "## 1. Open the \\<File\\> menu\n\n![Step 1](<My guide images/step-01.png>)"
        ));
        assert!(text.contains("## 2. Step 2\n"));
        assert!(text.contains("## 3. Click Save & close"));
        assert_eq!(
            markdown_text("G", &steps()),
            "# G\n\n1. Open the \\<File\\> menu\n2. Step 2\n3. Click Save & close\n"
        );
    }

    #[test]
    fn markdown_shows_a_description_as_it_was_typed() {
        for (typed, written) in [
            ("Choose <Name>", r"Choose \<Name\>"),
            (
                "a*b* `c` [d](e) ~~f~~ | g",
                r"a\*b\* \`c\` \[d\](e) \~\~f\~\~ \| g",
            ),
            ("my_file_name _now_", r"my_file_name \_now\_"),
            ("Save & close &lt; C:\\x", r"Save & close \&lt; C:\\x"),
            ("2. Save 3.5 files", r"2\. Save 3.5 files"),
            ("- Save C#", r"\- Save C\#"),
        ] {
            let steps = [Step::new(typed.into(), None).unwrap()];
            assert_eq!(
                markdown("G_", &steps, "i"),
                format!("# G\\_\n\n## 1. {written}\n")
            );
            assert_eq!(markdown_text("G", &steps), format!("# G\n\n1. {written}\n"));
        }
    }

    #[test]
    fn line_breaks_in_a_description_are_kept() {
        for typed in ["Open\n- it", "Open\r\n- it", "Open\u{b}- it"] {
            let steps = [Step::new(typed.into(), None).unwrap()];
            assert!(html("G", &steps).contains("<h2>1. Open<br>- it</h2>"));
            assert!(markdown("G", &steps, "i").ends_with("\n## 1. Open<br>\\- it\n"));
            assert!(markdown_text("G", &steps).ends_with("\n1. Open  \n   \\- it\n"));
        }
    }

    #[test]
    fn markdown_export_writes_an_images_folder() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("My guide.md");
        write(Format::Markdown, &path, "My guide", &steps()).unwrap();
        let images = dir.path().join("My guide images");
        for name in ["step-01.png", "step-02.png", "step-03.png"] {
            assert!(images.join(name).is_file(), "{name}");
        }
        assert!(fs::read_to_string(&path).unwrap().contains("step-03.png"));
    }

    #[test]
    fn exporting_to_markdown_again_removes_only_the_pictures_of_deleted_steps() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("Setup.md");
        let images = dir.path().join("Setup images");
        write(Format::Markdown, &path, "Setup", &steps()).unwrap();
        fs::write(images.join("step-09.png"), b"mine").unwrap();
        write(Format::Markdown, &path, "Setup", &steps()[..1]).unwrap();
        assert!(images.join("step-01.png").is_file());
        assert!(!images.join("step-02.png").exists());
        assert!(!images.join("step-03.png").exists());
        assert_eq!(fs::read(images.join("step-09.png")).unwrap(), b"mine");
        assert!(!dir.path().join("Setup images (2)").exists());
    }

    #[test]
    fn exporting_to_markdown_keeps_the_pictures_of_another_guide() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("Setup.md");
        let first = dir.path().join("Setup images").join("step-01.png");
        write(Format::Markdown, &path, "First", &steps()).unwrap();
        let before = fs::read(&first).unwrap();
        fs::rename(&path, dir.path().join("Renamed.md")).unwrap();

        let other = [Step::new("Other".into(), Some(png(7, 7))).unwrap()];
        for _ in 0..2 {
            write(Format::Markdown, &path, "Second", &other).unwrap();
            let text = fs::read_to_string(&path).unwrap();
            assert!(text.contains("(<Setup images (2)/step-01.png>)"), "{text}");
            assert_eq!(fs::read(&first).unwrap(), before);
            assert!(!dir.path().join("Setup images (3)").exists());
        }
    }

    #[test]
    fn an_export_never_writes_into_the_file_it_replaces() {
        let dir = tempfile::tempdir().unwrap();
        for (format, name) in [
            (Format::Markdown, "guide.md"),
            (Format::Html, "guide.html"),
            (Format::Docx, "guide.docx"),
            (Format::Pptx, "guide.pptx"),
        ] {
            let path = dir.path().join(name);
            let old = dir.path().join(format!("old {name}"));
            fs::write(&path, b"old").unwrap();
            fs::hard_link(&path, &old).unwrap();
            write(format, &path, "My guide", &steps()).unwrap();
            assert_ne!(fs::read(&path).unwrap(), b"old", "{name}");
            assert_eq!(fs::read(&old).unwrap(), b"old", "{name}");
        }
    }

    #[test]
    fn html_is_one_file_with_its_images_inline() {
        let page = html("A & B", &steps());
        assert!(page.contains("<title>A &amp; B</title>"));
        assert!(page.contains("<h2>1. Open the &lt;File&gt; menu</h2>"));
        assert_eq!(page.matches("src=\"data:image/png;base64,").count(), 3);
    }

    #[test]
    fn images_are_shrunk_to_fit_keeping_their_shape() {
        assert_eq!(
            fit_emu(100, 50, (10_000_000, 10_000_000)),
            (952_500, 476_250)
        );
        let (cx, cy) = fit_emu(2000, 1000, (1_000_000, 1_000_000));
        assert_eq!(cx, 1_000_000);
        assert_eq!(cy, 500_000);
    }

    #[test]
    fn a_word_document_has_a_heading_and_image_per_step() {
        let bytes = docx("My guide", &steps()).unwrap();
        let files = names(&bytes);
        for name in [
            "[Content_Types].xml",
            "_rels/.rels",
            "word/document.xml",
            "word/_rels/document.xml.rels",
            "word/styles.xml",
            "word/media/step-01.png",
            "word/media/step-03.png",
        ] {
            assert!(files.iter().any(|file| file == name), "{name}");
        }
        let document = entry(&bytes, "word/document.xml");
        assert_eq!(document.matches("w:val=\"Heading1\"").count(), 3);
        assert!(document.contains("1. Open the &lt;File&gt; menu"));
        assert_eq!(document.matches("<wp:inline").count(), 3);
        assert!(entry(&bytes, "word/_rels/document.xml.rels").contains("media/step-02.png"));
        assert!(entry(&bytes, "_rels/.rels").contains("Target=\"word/document.xml\""));
    }

    #[test]
    fn a_control_character_in_a_description_keeps_the_office_files_valid() {
        let forbidden = |ch: char| {
            (ch < ' ' && !matches!(ch, '\t' | '\n' | '\r')) || matches!(ch, '\u{fffe}' | '\u{ffff}')
        };
        let text = "Choose\u{b}Save\u{0}\u{1b}\u{8} as…\u{fffe}\u{ffff} 😀";
        let steps = [Step::new(text.into(), None).unwrap()];
        for archive in [docx(text, &steps).unwrap(), pptx(text, &steps).unwrap()] {
            for name in names(&archive) {
                let part = entry(&archive, &name);
                assert!(!part.contains(forbidden), "{name}");
            }
            let step = ["word/document.xml", "ppt/slides/slide2.xml"]
                .into_iter()
                .find(|name| names(&archive).iter().any(|file| file == name))
                .unwrap();
            assert!(entry(&archive, step).contains("1. Choose\nSave as… 😀<"));
        }
    }

    #[test]
    fn office_files_do_not_compress_pictures_again() {
        for archive in [docx("G", &steps()).unwrap(), pptx("G", &steps()).unwrap()] {
            let mut zip = zip::ZipArchive::new(Cursor::new(archive)).unwrap();
            for index in 0..zip.len() {
                let file = zip.by_index(index).unwrap();
                let name = file.name().unwrap().into_owned();
                let stored = file.compression() == CompressionMethod::Stored;
                assert_eq!(stored, name.ends_with(".png"), "{name}");
            }
        }
    }

    #[test]
    fn a_long_description_stays_above_the_picture_on_its_slide() {
        let number = |slide: &str, before: &str| -> u64 {
            let rest = &slide[slide.find(before).unwrap() + before.len()..];
            rest[..rest.find('"').unwrap()].parse().unwrap()
        };
        let mut sizes = Vec::new();
        for length in [5, 50, 100, 400] {
            let text = "word ".repeat(length);
            let steps = [Step::new(text.clone(), Some(png(1600, 900))).unwrap()];
            let slide = entry(&pptx("G", &steps).unwrap(), "ppt/slides/slide2.xml");
            let size = number(&slide, "sz=\"");
            let box_height = number(&slide, "cx=\"11277600\" cy=\"");
            let picture = &slide[slide.find("<p:pic>").unwrap()..];
            let top = number(picture, " y=\"");
            assert!(text_height(&text, size as u32) <= box_height, "{length}");
            assert!(HEADING_TOP + box_height <= top, "{length}");
            assert!(top + number(picture, "cy=\"") <= SLIDE_HEIGHT, "{length}");
            sizes.push((size, top));
        }
        assert_eq!(sizes[0], (2400, 1_280_160));
        assert!(sizes[1].0 < 2400 && sizes[1].1 == 1_280_160);
        assert!(sizes[3].1 > 1_280_160);
    }

    #[test]
    fn a_deck_has_a_slide_per_step_after_the_title() {
        let bytes = pptx("My guide", &steps()).unwrap();
        let files = names(&bytes);
        for name in [
            "ppt/presentation.xml",
            "ppt/slideMasters/slideMaster1.xml",
            "ppt/slideLayouts/slideLayout1.xml",
            "ppt/theme/theme1.xml",
            "ppt/slides/slide4.xml",
            "ppt/media/step-03.png",
        ] {
            assert!(files.iter().any(|file| file == name), "{name}");
        }
        assert!(!files.iter().any(|file| file == "ppt/slides/slide5.xml"));
        assert_eq!(
            entry(&bytes, "ppt/presentation.xml")
                .matches("<p:sldId ")
                .count(),
            4
        );
        let slide = entry(&bytes, "ppt/slides/slide2.xml");
        assert!(slide.contains("1. Open the &lt;File&gt; menu"));
        assert!(slide.contains("<p:pic>") && slide.contains("r:embed=\"rId2\""));
        assert!(!slide.contains("pic:"));
        assert!(entry(&bytes, "ppt/slides/_rels/slide4.xml.rels").contains("../media/step-03.png"));
        assert!(entry(&bytes, "[Content_Types].xml").contains("/ppt/slides/slide4.xml"));
    }
}
