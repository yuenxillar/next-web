//! DOCX -> HTML conversion used by the HTML-based Word-to-PDF pipeline.
//!
//! The `.docx` archive is parsed into a small XML DOM (via `quick_xml`), then
//! translated into semantic HTML with inline CSS that the built-in HTML/CSS
//! paged-media engine renders:
//!
//! - paragraphs with styles (`styles.xml`), alignment, spacing, indentation,
//!   page-break-before, shading and list numbering (`numbering.xml`);
//! - runs with bold/italic/underline/strike, size, colour, highlight, fonts,
//!   superscript/subscript, tabs, line breaks and page breaks;
//! - hyperlinks (external targets via `.rels` and `#anchor` bookmarks);
//! - tables with borders, shading, fixed column widths, `colspan`, repeated
//!   header rows (`w:tblHeader` -> `<thead>`);
//! - inline images (`w:drawing` / VML `w:pict`) embedded as data URIs;
//! - `sectPr` page size/margins and header/footer text with `PAGE`/`NUMPAGES`
//!   fields mapped to `{page}`/`{pages}` placeholders.
//!
//! Text nodes stay real PDF text (searchable, selectable) and table borders are
//! drawn as vector paths, unlike the legacy rasterizing pipeline.

use std::collections::HashMap;
use std::io::{Cursor, Read};

use base64::Engine as _;
use quick_xml::Reader;
use quick_xml::events::Event;
use zip::ZipArchive;

use super::WordToPdfOptions;
use crate::{PdfResult, error::pdf_error::PdfError};

/// Output of the DOCX -> HTML conversion stage.
#[derive(Debug, Clone, Default)]
pub(crate) struct DocxRender {
    pub html: String,
    pub page_width_pt: Option<f32>,
    pub page_height_pt: Option<f32>,
    /// Top, right, bottom, left margins in points.
    pub margins_pt: Option<[f32; 4]>,
    pub header_text: Option<String>,
    pub footer_text: Option<String>,
    pub title: Option<String>,
}

/// Convert `.docx` bytes into an HTML document plus page setup metadata.
pub(crate) fn docx_to_render(bytes: &[u8], options: &WordToPdfOptions) -> PdfResult<DocxRender> {
    let mut archive = ZipArchive::new(Cursor::new(bytes))
        .map_err(|error| PdfError::WordParseFailed(error.to_string()))?;

    let document_xml = read_entry(&mut archive, "word/document.xml").ok_or_else(|| {
        PdfError::WordParseFailed("docx archive does not contain word/document.xml".to_string())
    })?;
    let document_text = String::from_utf8_lossy(&document_xml).into_owned();
    let doc = parse_xml(&document_text)?;
    let body = find_first(&doc, "body")
        .ok_or_else(|| PdfError::WordParseFailed("document.xml has no body".to_string()))?;

    let styles = parse_styles(read_entry(&mut archive, "word/styles.xml").as_deref());
    let numbering = read_entry(&mut archive, "word/numbering.xml")
        .map(|bytes| parse_numbering(&String::from_utf8_lossy(&bytes)))
        .unwrap_or_default();
    let rels = read_entry(&mut archive, "word/_rels/document.xml.rels")
        .map(|bytes| parse_rels(&String::from_utf8_lossy(&bytes)))
        .unwrap_or_default();
    let images = load_images(&mut archive, &rels);

    let title = read_entry(&mut archive, "docProps/core.xml")
        .and_then(|bytes| parse_xml(&String::from_utf8_lossy(&bytes)).ok())
        .and_then(|core| find_first(&core, "title").map(|node| node.all_text()))
        .map(|text| text.trim().to_string())
        .filter(|text| !text.is_empty());

    let section = body
        .children_named("sectPr")
        .last()
        .map(parse_section)
        .or_else(|| find_last(body, "sectPr").map(parse_section))
        .unwrap_or_default();

    let header_text = section
        .header_ref
        .as_deref()
        .and_then(|rid| header_footer_text(&mut archive, &rels, rid));
    let footer_text = section
        .footer_ref
        .as_deref()
        .and_then(|rid| header_footer_text(&mut archive, &rels, rid));

    let default_family = styles.def_run.fonts.first().cloned();
    let body_size = styles.def_run.size_pt.unwrap_or(options.font_size_pt.max(1.0));
    let line_height = options.line_height.max(1.0);

    let mut converter = Converter {
        styles,
        numbering,
        rels,
        images,
        counters: HashMap::new(),
        pending_bookmark: None,
        pending_page_break: false,
        default_size_pt: options.font_size_pt.max(1.0),
        default_line_height: line_height,
    };
    let body_html = converter.body_blocks(body);
    let html = wrap_html(&body_html, body_size, default_family.as_deref(), line_height);

    Ok(DocxRender {
        html,
        page_width_pt: section.page_width_pt,
        page_height_pt: section.page_height_pt,
        margins_pt: section.margins_pt,
        header_text,
        footer_text,
        title,
    })
}

// ---------------------------------------------------------------------------
// Minimal XML DOM
// ---------------------------------------------------------------------------

#[derive(Debug, Clone)]
struct XmlNode {
    /// Local name (namespace prefix stripped).
    name: String,
    /// Attributes keyed by local name (namespace prefix stripped).
    attrs: Vec<(String, String)>,
    children: Vec<XmlNode>,
    /// Direct text content (ignores descendants).
    text: String,
}

impl XmlNode {
    fn new(name: &str) -> Self {
        Self {
            name: name.to_string(),
            attrs: Vec::new(),
            children: Vec::new(),
            text: String::new(),
        }
    }

    fn child(&self, name: &str) -> Option<&XmlNode> {
        self.children.iter().find(|child| child.name == name)
    }

    fn children_named<'a>(&'a self, name: &'a str) -> impl Iterator<Item = &'a XmlNode> + 'a {
        self.children.iter().filter(move |child| child.name == name)
    }

    fn attr(&self, name: &str) -> Option<&str> {
        self.attrs
            .iter()
            .find(|(key, _)| key == name)
            .map(|(_, value)| value.as_str())
    }

    /// Concatenated text of this node and all descendants.
    fn all_text(&self) -> String {
        let mut out = String::new();
        collect_text(self, &mut out);
        out
    }
}

fn collect_text(node: &XmlNode, out: &mut String) {
    if !node.text.is_empty() {
        out.push_str(&node.text);
    }
    for child in &node.children {
        collect_text(child, out);
    }
}

fn parse_xml(xml: &str) -> PdfResult<XmlNode> {
    let mut reader = Reader::from_str(xml);
    reader.config_mut().trim_text(false);
    let mut buffer = Vec::new();
    let mut stack: Vec<XmlNode> = vec![XmlNode::new("#doc")];

    loop {
        match reader.read_event_into(&mut buffer) {
            Ok(Event::Start(event)) => {
                stack.push(node_from_start(&event, reader.decoder()));
            }
            Ok(Event::Empty(event)) => {
                let node = node_from_start(&event, reader.decoder());
                if let Some(parent) = stack.last_mut() {
                    parent.children.push(node);
                }
            }
            Ok(Event::End(_)) => {
                if stack.len() > 1 {
                    let node = stack.pop().unwrap();
                    if let Some(parent) = stack.last_mut() {
                        parent.children.push(node);
                    }
                }
            }
            Ok(Event::Text(text)) => {
                let value = text
                    .unescape()
                    .map_err(|error| PdfError::WordParseFailed(error.to_string()))?;
                if let Some(parent) = stack.last_mut() {
                    parent.text.push_str(&value);
                }
            }
            Ok(Event::CData(data)) => {
                let value = String::from_utf8_lossy(data.as_ref()).into_owned();
                if let Some(parent) = stack.last_mut() {
                    parent.text.push_str(&value);
                }
            }
            Ok(Event::Eof) => break,
            Err(error) => return Err(PdfError::WordParseFailed(error.to_string())),
            _ => {}
        }
        buffer.clear();
    }

    Ok(stack.remove(0))
}

fn node_from_start(
    event: &quick_xml::events::BytesStart<'_>,
    decoder: quick_xml::encoding::Decoder,
) -> XmlNode {
    let mut node = XmlNode::new(&local_name(event.name().as_ref()));
    for attribute in event.attributes().flatten() {
        let key = local_name(attribute.key.as_ref());
        if let Ok(value) = attribute.decode_and_unescape_value(decoder) {
            node.attrs.push((key, value.into_owned()));
        }
    }
    node
}

fn local_name(raw: &[u8]) -> String {
    let text = std::str::from_utf8(raw).unwrap_or_default();
    text.rsplit(':').next().unwrap_or(text).to_string()
}

fn find_first<'a>(node: &'a XmlNode, name: &str) -> Option<&'a XmlNode> {
    if node.name == name {
        return Some(node);
    }
    for child in &node.children {
        if let Some(found) = find_first(child, name) {
            return Some(found);
        }
    }
    None
}

fn find_last<'a>(node: &'a XmlNode, name: &str) -> Option<&'a XmlNode> {
    let mut found = None;
    let mut stack: Vec<&XmlNode> = vec![node];
    while let Some(current) = stack.pop() {
        if current.name == name {
            found = Some(current);
        }
        for child in &current.children {
            stack.push(child);
        }
    }
    found
}

fn toggle(node: &XmlNode) -> bool {
    !matches!(
        node.attr("val"),
        Some("0") | Some("false") | Some("off") | Some("none")
    )
}

fn normalize_hex(value: Option<&str>) -> Option<String> {
    let raw = value?.trim();
    if raw.is_empty() || raw.eq_ignore_ascii_case("auto") {
        return None;
    }
    let hex = raw.strip_prefix('#').unwrap_or(raw);
    if hex.len() == 6 && hex.chars().all(|c| c.is_ascii_hexdigit()) {
        Some(format!("#{}", hex.to_ascii_uppercase()))
    } else {
        None
    }
}

// ---------------------------------------------------------------------------
// Archive helpers / relationships
// ---------------------------------------------------------------------------

fn read_entry<R: Read + std::io::Seek>(archive: &mut ZipArchive<R>, name: &str) -> Option<Vec<u8>> {
    let mut file = archive.by_name(name).ok()?;
    let mut data = Vec::new();
    file.read_to_end(&mut data).ok()?;
    Some(data)
}

#[derive(Debug, Clone)]
struct Rel {
    target: String,
    external: bool,
}

fn parse_rels(xml: &str) -> HashMap<String, Rel> {
    let mut rels = HashMap::new();
    let Ok(doc) = parse_xml(xml) else {
        return rels;
    };
    let mut stack: Vec<&XmlNode> = vec![&doc];
    while let Some(node) = stack.pop() {
        if node.name == "Relationship" {
            if let Some(id) = node.attr("Id") {
                let target = node.attr("Target").unwrap_or("").to_string();
                let external = node
                    .attr("TargetMode")
                    .map(|mode| mode.eq_ignore_ascii_case("External"))
                    .unwrap_or(false);
                rels.insert(
                    id.to_string(),
                    Rel { target, external },
                );
            }
        }
        for child in &node.children {
            stack.push(child);
        }
    }
    rels
}

fn resolve_rel_path(target: &str) -> String {
    let trimmed = target.trim().trim_start_matches("./");
    if let Some(stripped) = trimmed.strip_prefix('/') {
        stripped.to_string()
    } else {
        format!("word/{trimmed}")
    }
}

fn mime_for(path: &str) -> Option<&'static str> {
    let ext = path.rsplit('.').next()?.to_ascii_lowercase();
    match ext.as_str() {
        "png" => Some("image/png"),
        "jpg" | "jpeg" => Some("image/jpeg"),
        "gif" => Some("image/gif"),
        "webp" => Some("image/webp"),
        "svg" => Some("image/svg+xml"),
        "bmp" => Some("image/bmp"),
        _ => None,
    }
}

fn load_images<R: Read + std::io::Seek>(
    archive: &mut ZipArchive<R>,
    rels: &HashMap<String, Rel>,
) -> HashMap<String, (String, Vec<u8>)> {
    let mut images = HashMap::new();
    for (rid, rel) in rels {
        if rel.external {
            continue;
        }
        let Some(mime) = mime_for(&rel.target) else {
            continue;
        };
        let path = resolve_rel_path(&rel.target);
        if let Some(data) = read_entry(archive, &path) {
            images.insert(rid.clone(), (mime.to_string(), data));
        }
    }
    images
}

// ---------------------------------------------------------------------------
// Run / paragraph properties & styles
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Default)]
struct RunProps {
    bold: Option<bool>,
    italic: Option<bool>,
    underline: Option<bool>,
    strike: Option<bool>,
    size_pt: Option<f32>,
    color: Option<String>,
    background: Option<String>,
    fonts: Vec<String>,
    vert_align: Option<&'static str>,
}

impl RunProps {
    fn apply_node(&mut self, rpr: &XmlNode) {
        for child in &rpr.children {
            match child.name.as_str() {
                "b" => self.bold = Some(toggle(child)),
                "i" => self.italic = Some(toggle(child)),
                "strike" | "dstrike" => self.strike = Some(toggle(child)),
                "u" => {
                    let enabled = child
                        .attr("val")
                        .map(|value| !matches!(value, "none" | "0" | "false"))
                        .unwrap_or(true);
                    self.underline = Some(enabled);
                }
                "sz" => {
                    if let Some(value) = child.attr("val").and_then(|v| v.parse::<f32>().ok()) {
                        if value > 0.0 {
                            self.size_pt = Some(value / 2.0);
                        }
                    }
                }
                "color" => {
                    if let Some(hex) = normalize_hex(child.attr("val")) {
                        self.color = Some(hex);
                    }
                }
                "highlight" => {
                    if let Some(hex) = highlight_color(child.attr("val").unwrap_or("")) {
                        self.background = Some(hex);
                    }
                }
                "shd" => {
                    if let Some(hex) = normalize_hex(child.attr("fill")) {
                        self.background = Some(hex);
                    }
                }
                "rFonts" => {
                    let mut fonts: Vec<String> = Vec::new();
                    for key in ["ascii", "hAnsi", "eastAsia"] {
                        if let Some(name) = child.attr(key) {
                            let name = name.trim();
                            if !name.is_empty() && !fonts.iter().any(|existing| existing == name) {
                                fonts.push(name.to_string());
                            }
                        }
                    }
                    if !fonts.is_empty() {
                        self.fonts = fonts;
                    }
                }
                "vertAlign" => {
                    self.vert_align = match child.attr("val") {
                        Some("superscript") => Some("sup"),
                        Some("subscript") => Some("sub"),
                        _ => None,
                    };
                }
                _ => {}
            }
        }
    }

    fn merge(&mut self, other: &RunProps) {
        if other.bold.is_some() {
            self.bold = other.bold;
        }
        if other.italic.is_some() {
            self.italic = other.italic;
        }
        if other.underline.is_some() {
            self.underline = other.underline;
        }
        if other.strike.is_some() {
            self.strike = other.strike;
        }
        if other.size_pt.is_some() {
            self.size_pt = other.size_pt;
        }
        if other.color.is_some() {
            self.color = other.color.clone();
        }
        if other.background.is_some() {
            self.background = other.background.clone();
        }
        if !other.fonts.is_empty() {
            self.fonts = other.fonts.clone();
        }
        if other.vert_align.is_some() {
            self.vert_align = other.vert_align;
        }
    }
}

#[derive(Debug, Clone, Default)]
struct ParaProps {
    align: Option<String>,
    margin_top_pt: Option<f32>,
    margin_bottom_pt: Option<f32>,
    margin_left_pt: Option<f32>,
    first_line_indent_pt: Option<f32>,
    line_height: Option<String>,
    num_id: Option<String>,
    ilvl: u32,
    page_break_before: bool,
    background: Option<String>,
    outline_level: Option<u8>,
}

impl ParaProps {
    fn apply_node(&mut self, ppr: &XmlNode) {
        for child in &ppr.children {
            match child.name.as_str() {
                "jc" => {
                    self.align = match child.attr("val").unwrap_or("") {
                        "center" => Some("center".to_string()),
                        "right" | "end" => Some("right".to_string()),
                        "both" | "distribute" | "justify" => Some("justify".to_string()),
                        "left" | "start" => Some("left".to_string()),
                        _ => None,
                    };
                }
                "spacing" => {
                    if let Some(before) = child.attr("before").and_then(|v| v.parse::<f32>().ok()) {
                        self.margin_top_pt = Some(before / 20.0);
                    }
                    if let Some(after) = child.attr("after").and_then(|v| v.parse::<f32>().ok()) {
                        self.margin_bottom_pt = Some(after / 20.0);
                    }
                    if let Some(line) = child.attr("line").and_then(|v| v.parse::<f32>().ok()) {
                        let rule = child.attr("lineRule").unwrap_or("auto");
                        if matches!(rule, "exact" | "atLeast") {
                            self.line_height = Some(format!("{:.1}pt", (line / 20.0).max(1.0)));
                        } else {
                            let multiplier = (line / 240.0).max(0.5);
                            self.line_height = Some(format!("{multiplier:.2}"));
                        }
                    }
                }
                "ind" => {
                    let left = child
                        .attr("left")
                        .or_else(|| child.attr("start"))
                        .and_then(|v| v.parse::<f32>().ok());
                    if let Some(left) = left {
                        self.margin_left_pt = Some(left / 20.0);
                    }
                    if let Some(first) = child.attr("firstLine").and_then(|v| v.parse::<f32>().ok())
                    {
                        self.first_line_indent_pt = Some(first / 20.0);
                    }
                    if let Some(hanging) = child.attr("hanging").and_then(|v| v.parse::<f32>().ok())
                    {
                        self.first_line_indent_pt = Some(-hanging / 20.0);
                    }
                }
                "numPr" => {
                    if let Some(num_id) = child.child("numId").and_then(|node| node.attr("val")) {
                        self.num_id = Some(num_id.to_string());
                    }
                    if let Some(ilvl) = child
                        .child("ilvl")
                        .and_then(|node| node.attr("val"))
                        .and_then(|value| value.parse::<u32>().ok())
                    {
                        self.ilvl = ilvl;
                    }
                }
                "pageBreakBefore" => self.page_break_before = toggle(child),
                "shd" => {
                    if let Some(hex) = normalize_hex(child.attr("fill")) {
                        self.background = Some(hex);
                    }
                }
                "outlineLvl" => {
                    if let Some(level) = child.attr("val").and_then(|v| v.parse::<u8>().ok()) {
                        if level < 9 {
                            self.outline_level = Some(level);
                        }
                    }
                }
                _ => {}
            }
        }
    }

    fn merge(&mut self, other: &ParaProps) {
        if other.align.is_some() {
            self.align = other.align.clone();
        }
        if other.margin_top_pt.is_some() {
            self.margin_top_pt = other.margin_top_pt;
        }
        if other.margin_bottom_pt.is_some() {
            self.margin_bottom_pt = other.margin_bottom_pt;
        }
        if other.margin_left_pt.is_some() {
            self.margin_left_pt = other.margin_left_pt;
        }
        if other.first_line_indent_pt.is_some() {
            self.first_line_indent_pt = other.first_line_indent_pt;
        }
        if other.line_height.is_some() {
            self.line_height = other.line_height.clone();
        }
        if other.num_id.is_some() {
            self.num_id = other.num_id.clone();
            self.ilvl = other.ilvl;
        }
        if other.page_break_before {
            self.page_break_before = true;
        }
        if other.background.is_some() {
            self.background = other.background.clone();
        }
        if other.outline_level.is_some() {
            self.outline_level = other.outline_level;
        }
    }
}

fn highlight_color(name: &str) -> Option<String> {
    let hex = match name.trim().to_ascii_lowercase().as_str() {
        "yellow" => "FFFF00",
        "green" => "00FF00",
        "cyan" => "00FFFF",
        "magenta" => "FF00FF",
        "blue" => "0000FF",
        "red" => "FF0000",
        "darkblue" => "000080",
        "darkcyan" => "008080",
        "darkgreen" => "008000",
        "darkmagenta" => "800080",
        "darkred" => "800000",
        "darkyellow" => "808000",
        "darkgray" => "808080",
        "lightgray" => "C0C0C0",
        "black" => "000000",
        "white" => "FFFFFF",
        _ => return None,
    };
    Some(format!("#{hex}"))
}

#[derive(Debug, Clone, Default)]
struct StyleDef {
    name: String,
    based_on: Option<String>,
    run: RunProps,
    para: ParaProps,
    table_borders: bool,
}

#[derive(Debug, Default)]
struct Styles {
    def_run: RunProps,
    def_para: ParaProps,
    styles: HashMap<String, StyleDef>,
    default_para: Option<String>,
}

impl Styles {
    /// Style chain from the root ancestor down to `id` (parents first).
    fn chain(&self, id: &str) -> Vec<&StyleDef> {
        let mut chain = Vec::new();
        let mut current = Some(id.to_string());
        let mut guard = 0;
        while let Some(style_id) = current {
            guard += 1;
            if guard > 12 {
                break;
            }
            let Some(def) = self.styles.get(&style_id) else {
                break;
            };
            chain.push(def);
            current = def.based_on.clone();
        }
        chain.reverse();
        chain
    }

    fn has_table_borders(&self, id: &str) -> bool {
        self.chain(id).iter().any(|def| def.table_borders)
    }
}

fn parse_styles(bytes: Option<&[u8]>) -> Styles {
    let mut styles = Styles::default();
    let Some(bytes) = bytes else {
        return styles;
    };
    let xml = String::from_utf8_lossy(bytes);
    let Ok(doc) = parse_xml(&xml) else {
        return styles;
    };
    if let Some(defaults) = find_first(&doc, "docDefaults") {
        if let Some(rpr) = find_first(defaults, "rPr") {
            styles.def_run.apply_node(rpr);
        }
        if let Some(ppr) = find_first(defaults, "pPr") {
            styles.def_para.apply_node(ppr);
        }
    }
    collect_styles(&doc, &mut styles);
    styles
}

fn collect_styles(node: &XmlNode, styles: &mut Styles) {
    if node.name == "style" {
        let Some(style_id) = node.attr("styleId") else {
            return;
        };
        let style_id = style_id.to_string();
        let style_type = node.attr("type").unwrap_or("").to_string();
        let is_default = node
            .attr("default")
            .map(|value| value == "1" || value.eq_ignore_ascii_case("true"))
            .unwrap_or(false);
        let name = node
            .child("name")
            .and_then(|child| child.attr("val"))
            .unwrap_or("")
            .to_string();
        let based_on = node
            .child("basedOn")
            .and_then(|child| child.attr("val"))
            .map(|value| value.to_string());
        let mut run = RunProps::default();
        if let Some(rpr) = node.child("rPr") {
            run.apply_node(rpr);
        }
        let mut para = ParaProps::default();
        if let Some(ppr) = node.child("pPr") {
            para.apply_node(ppr);
        }
        let mut table_borders = false;
        if let Some(tbl_pr) = node.child("tblPr") {
            if let Some(borders) = tbl_pr.child("tblBorders") {
                table_borders = borders.children.iter().any(|side| {
                    side.attr("val")
                        .map(|value| !value.is_empty() && !matches!(value, "nil" | "none"))
                        .unwrap_or(false)
                });
            }
        }
        if style_type == "paragraph" && is_default {
            styles.default_para = Some(style_id.clone());
        }
        styles.styles.insert(
            style_id,
            StyleDef {
                name,
                based_on,
                run,
                para,
                table_borders,
            },
        );
        return;
    }
    for child in &node.children {
        collect_styles(child, styles);
    }
}

// ---------------------------------------------------------------------------
// Numbering
// ---------------------------------------------------------------------------

#[derive(Debug, Clone)]
struct NumberingLevel {
    num_fmt: String,
    lvl_text: String,
    start: u32,
}

#[derive(Debug, Default)]
struct Numbering {
    /// `numId` -> levels indexed by `ilvl`.
    levels: HashMap<String, Vec<NumberingLevel>>,
}

impl Numbering {
    fn level(&self, num_id: &str, ilvl: u32) -> Option<&NumberingLevel> {
        self.levels.get(num_id).and_then(|levels| levels.get(ilvl as usize))
    }
}

fn parse_numbering(xml: &str) -> Numbering {
    let Ok(doc) = parse_xml(xml) else {
        return Numbering::default();
    };
    let mut abstracts: HashMap<String, Vec<NumberingLevel>> = HashMap::new();
    collect_abstract_nums(&doc, &mut abstracts);
    let mut numbering = Numbering::default();
    collect_nums(&doc, &abstracts, &mut numbering);
    numbering
}

fn collect_abstract_nums(node: &XmlNode, out: &mut HashMap<String, Vec<NumberingLevel>>) {
    if node.name == "abstractNum" {
        if let Some(id) = node.attr("abstractNumId") {
            let mut levels: Vec<NumberingLevel> = (0..9)
                .map(|_| NumberingLevel {
                    num_fmt: String::new(),
                    lvl_text: String::new(),
                    start: 1,
                })
                .collect();
            for lvl in node.children_named("lvl") {
                let ilvl = lvl
                    .attr("ilvl")
                    .and_then(|value| value.parse::<usize>().ok())
                    .unwrap_or(0);
                if ilvl >= levels.len() {
                    continue;
                }
                let num_fmt = lvl
                    .child("numFmt")
                    .and_then(|child| child.attr("val"))
                    .unwrap_or("")
                    .to_string();
                let lvl_text = lvl
                    .child("lvlText")
                    .and_then(|child| child.attr("val"))
                    .unwrap_or("")
                    .to_string();
                let start = lvl
                    .child("start")
                    .and_then(|child| child.attr("val"))
                    .and_then(|value| value.parse::<u32>().ok())
                    .unwrap_or(1);
                levels[ilvl] = NumberingLevel {
                    num_fmt,
                    lvl_text,
                    start,
                };
            }
            out.insert(id.to_string(), levels);
        }
        return;
    }
    for child in &node.children {
        collect_abstract_nums(child, out);
    }
}

fn collect_nums(
    node: &XmlNode,
    abstracts: &HashMap<String, Vec<NumberingLevel>>,
    numbering: &mut Numbering,
) {
    if node.name == "num" {
        if let Some(id) = node.attr("numId") {
            if let Some(abs_id) = node.child("abstractNumId").and_then(|c| c.attr("val")) {
                if let Some(levels) = abstracts.get(abs_id) {
                    numbering.levels.insert(id.to_string(), levels.clone());
                }
            }
        }
        return;
    }
    for child in &node.children {
        collect_nums(child, abstracts, numbering);
    }
}

fn alpha_number(mut value: u32, upper: bool) -> String {
    if value == 0 {
        value = 1;
    }
    let mut out = String::new();
    while value > 0 {
        let remainder = ((value - 1) % 26) as u8;
        let ch = (b'a' + remainder) as char;
        out.insert(0, if upper { ch.to_ascii_uppercase() } else { ch });
        value = (value - 1) / 26;
    }
    out
}

fn roman_number(mut value: u32) -> String {
    if value == 0 || value > 3999 {
        return value.to_string();
    }
    let table = [
        (1000, "M"),
        (900, "CM"),
        (500, "D"),
        (400, "CD"),
        (100, "C"),
        (90, "XC"),
        (50, "L"),
        (40, "XL"),
        (10, "X"),
        (9, "IX"),
        (5, "V"),
        (4, "IV"),
        (1, "I"),
    ];
    let mut out = String::new();
    for (amount, symbol) in table {
        while value >= amount {
            out.push_str(symbol);
            value -= amount;
        }
    }
    out
}

// ---------------------------------------------------------------------------
// Header / footer extraction
// ---------------------------------------------------------------------------

fn header_footer_text<R: Read + std::io::Seek>(
    archive: &mut ZipArchive<R>,
    rels: &HashMap<String, Rel>,
    rid: &str,
) -> Option<String> {
    let rel = rels.get(rid)?;
    let path = resolve_rel_path(&rel.target);
    let bytes = read_entry(archive, &path)?;
    let xml = String::from_utf8_lossy(&bytes);
    extract_flow_text(&xml)
}

/// Extract plain text from a header/footer part, mapping `PAGE`/`NUMPAGES`
/// fields to `{page}`/`{pages}` (header/footer template placeholders).
fn extract_flow_text(xml: &str) -> Option<String> {
    let doc = parse_xml(xml).ok()?;
    let mut extractor = FieldExtractor::default();
    extractor.walk(&doc);
    let collapsed = extractor
        .out
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    if collapsed.is_empty() {
        None
    } else {
        Some(collapsed)
    }
}

#[derive(Default)]
struct FieldExtractor {
    out: String,
    depth: usize,
    placeholder_emitted: bool,
    skip_result: bool,
}

impl FieldExtractor {
    fn walk(&mut self, node: &XmlNode) {
        match node.name.as_str() {
            "t" => {
                if !self.skip_result {
                    self.out.push_str(&node.text);
                }
            }
            "tab" | "br" => self.out.push(' '),
            "instrText" => {
                let instr = node.text.to_ascii_uppercase();
                if self.emit_instr(&instr) {
                    self.placeholder_emitted = true;
                }
            }
            "fldChar" => match node.attr("fldCharType").unwrap_or("") {
                "begin" => {
                    self.depth += 1;
                    self.placeholder_emitted = false;
                    self.skip_result = false;
                }
                "separate" => {
                    if self.depth > 0 && self.placeholder_emitted {
                        self.skip_result = true;
                    }
                }
                "end" => {
                    self.depth = self.depth.saturating_sub(1);
                    if self.depth == 0 {
                        self.skip_result = false;
                    }
                    self.placeholder_emitted = false;
                }
                _ => {}
            },
            "fldSimple" => {
                let instr = node.attr("instr").unwrap_or("").to_ascii_uppercase();
                if !self.emit_instr(&instr) {
                    for child in &node.children {
                        self.walk(child);
                    }
                }
            }
            "p" => {
                for child in &node.children {
                    self.walk(child);
                }
                self.out.push(' ');
            }
            _ => {
                for child in &node.children {
                    self.walk(child);
                }
            }
        }
    }

    fn emit_instr(&mut self, instr: &str) -> bool {
        if instr.contains("NUMPAGES") || instr.contains("SECTIONPAGES") {
            self.out.push_str("{pages}");
            true
        } else if instr.contains("PAGE") {
            self.out.push_str("{page}");
            true
        } else {
            false
        }
    }
}

// ---------------------------------------------------------------------------
// Section properties
// ---------------------------------------------------------------------------

#[derive(Debug, Default)]
struct SectionProps {
    page_width_pt: Option<f32>,
    page_height_pt: Option<f32>,
    margins_pt: Option<[f32; 4]>,
    header_ref: Option<String>,
    footer_ref: Option<String>,
}

fn parse_section(pr: &XmlNode) -> SectionProps {
    let mut out = SectionProps::default();
    if let Some(size) = pr.child("pgSz") {
        let width = size
            .attr("w")
            .and_then(|v| v.parse::<f32>().ok())
            .map(|v| v / 20.0);
        let height = size
            .attr("h")
            .and_then(|v| v.parse::<f32>().ok())
            .map(|v| v / 20.0);
        if width.is_some_and(|w| w > 10.0) && height.is_some_and(|h| h > 10.0) {
            out.page_width_pt = width;
            out.page_height_pt = height;
        }
    }
    if let Some(margins) = pr.child("pgMar") {
        let get = |key: &str| {
            margins
                .attr(key)
                .and_then(|v| v.parse::<f32>().ok())
                .map(|v| (v / 20.0).max(0.0))
        };
        if let (Some(top), Some(right), Some(bottom), Some(left)) =
            (get("top"), get("right"), get("bottom"), get("left"))
        {
            out.margins_pt = Some([top, right, bottom, left]);
        }
    }
    for kind in ["headerReference", "footerReference"] {
        let mut selected: Option<String> = None;
        for node in pr.children_named(kind) {
            if let Some(rid) = node.attr("id") {
                if node.attr("type").unwrap_or("default") == "default" {
                    selected = Some(rid.to_string());
                    break;
                }
                if selected.is_none() {
                    selected = Some(rid.to_string());
                }
            }
        }
        if kind == "headerReference" {
            out.header_ref = selected;
        } else {
            out.footer_ref = selected;
        }
    }
    out
}

// ---------------------------------------------------------------------------
// Converter
// ---------------------------------------------------------------------------

enum InlineFragment {
    Html(String),
    PageBreak,
}

struct Converter {
    styles: Styles,
    numbering: Numbering,
    rels: HashMap<String, Rel>,
    images: HashMap<String, (String, Vec<u8>)>,
    counters: HashMap<(String, u32), u32>,
    pending_bookmark: Option<String>,
    pending_page_break: bool,
    default_size_pt: f32,
    default_line_height: f32,
}

struct ResolvedParagraph {
    para: ParaProps,
    run: RunProps,
    names: Vec<String>,
    style_id: Option<String>,
}

impl Converter {
    fn body_blocks(&mut self, body: &XmlNode) -> String {
        let mut out = String::new();
        for child in &body.children {
            match child.name.as_str() {
                "p" => out.push_str(&self.paragraph_html(child, false)),
                "tbl" => out.push_str(&self.table_html(child)),
                "sdt" => {
                    if let Some(content) = child.child("sdtContent") {
                        out.push_str(&self.body_blocks(content));
                    }
                }
                "bookmarkStart" => self.record_bookmark(child),
                _ => {}
            }
        }
        out
    }

    fn record_bookmark(&mut self, node: &XmlNode) {
        if let Some(name) = node.attr("name") {
            let name = name.trim();
            if !name.is_empty() && !name.starts_with('_') && self.pending_bookmark.is_none() {
                self.pending_bookmark = Some(name.to_string());
            }
        }
    }

    fn resolve_paragraph(&self, ppr: Option<&XmlNode>) -> ResolvedParagraph {
        let mut out = ResolvedParagraph {
            para: self.styles.def_para.clone(),
            run: self.styles.def_run.clone(),
            names: Vec::new(),
            style_id: None,
        };
        if let Some(default_id) = self.styles.default_para.clone() {
            for def in self.styles.chain(&default_id) {
                out.para.merge(&def.para);
                out.run.merge(&def.run);
                if !def.name.is_empty() && !out.names.contains(&def.name) {
                    out.names.push(def.name.clone());
                }
            }
        }
        if let Some(node) = ppr {
            if let Some(style_value) = node.child("pStyle").and_then(|c| c.attr("val")) {
                let style_value = style_value.to_string();
                out.style_id = Some(style_value.clone());
                for def in self.styles.chain(&style_value) {
                    out.para.merge(&def.para);
                    out.run.merge(&def.run);
                    if !def.name.is_empty() && !out.names.contains(&def.name) {
                        out.names.push(def.name.clone());
                    }
                }
                if out.names.is_empty() {
                    out.names.push(style_value);
                }
            }
            out.para.apply_node(node);
        }
        out
    }

    // -----------------------------------------------------------------------
    // Paragraphs
    // -----------------------------------------------------------------------

    fn paragraph_html(&mut self, paragraph: &XmlNode, in_cell: bool) -> String {
        let resolved = self.resolve_paragraph(paragraph.child("pPr"));
        let para = resolved.para;
        let base = resolved.run;

        let incoming_break = std::mem::take(&mut self.pending_page_break);

        let mut prefix: Option<String> = None;
        let mut list_indent_pt = 0.0f32;
        if let Some(num_id) = para.num_id.clone() {
            if num_id != "0" {
                let text = self.next_list_prefix(&num_id, para.ilvl);
                if !text.is_empty() {
                    prefix = Some(text);
                    list_indent_pt = 18.0 * (para.ilvl as f32 + 1.0);
                }
            }
        }

        let heading = if in_cell {
            None
        } else {
            heading_level_from_style(&resolved.names, resolved.style_id.as_deref())
        };
        let is_title = is_title_style(&resolved.names, resolved.style_id.as_deref());
        let data_outline = if heading.is_none() && !in_cell && !is_title {
            para.outline_level
                .and_then(|level| if level < 6 { Some(level + 1) } else { None })
        } else {
            None
        };

        let mut fragments = Vec::new();
        self.collect_inline(&paragraph.children, &base, &mut fragments);

        let mut segments: Vec<Vec<InlineFragment>> = vec![Vec::new()];
        for fragment in fragments {
            match fragment {
                InlineFragment::PageBreak => segments.push(Vec::new()),
                other => segments.last_mut().unwrap().push(other),
            }
        }

        let id = if in_cell {
            None
        } else {
            self.pending_bookmark.take()
        };

        let segment_count = segments.len();
        let mut html = String::new();

        for (index, segment) in segments.iter().enumerate() {
            let is_first = index == 0;
            let is_last = index + 1 == segment_count;
            let empty = segment.is_empty();

            if empty {
                if is_first && segment_count > 1 {
                    // A page break at the start of a paragraph swallows this segment.
                    continue;
                }
                if is_last && !is_first {
                    // Trailing page break: defer it to the next block element.
                    self.pending_page_break = true;
                    continue;
                }
            }

            let break_before = if in_cell {
                false
            } else if is_first {
                incoming_break || para.page_break_before
            } else {
                true
            };

            let current_heading = if is_first { heading } else { None };
            let tag = match current_heading {
                Some(level) => format!("h{level}"),
                None => "p".to_string(),
            };

            let mut style = self.paragraph_style(
                &para,
                &base,
                in_cell,
                current_heading,
                is_title && is_first,
                list_indent_pt,
                break_before,
            );

            let mut attrs = String::new();
            if is_first {
                if let Some(id) = &id {
                    attrs.push_str(&format!(" id=\"{}\"", escape_attr(id)));
                }
                if let Some(level) = data_outline {
                    attrs.push_str(&format!(" data-outline-level=\"{level}\""));
                }
            }

            let mut content = String::new();
            if empty {
                if !in_cell {
                    let size = base.size_pt.unwrap_or(if is_title && is_first {
                        22.0
                    } else {
                        self.default_size_pt
                    });
                    style.push_str(&format!("height:{:.1}pt;", size * 1.35));
                }
            } else {
                if is_first {
                    if let Some(prefix_text) = &prefix {
                        let css = run_css(&base);
                        content.push_str(&format!(
                            "<span style=\"{css}\">{}{}</span>",
                            escape_text(prefix_text),
                            "&nbsp;"
                        ));
                    }
                }
                for fragment in segment {
                    if let InlineFragment::Html(fragment_html) = fragment {
                        content.push_str(fragment_html);
                    }
                }
            }

            html.push_str(&format!(
                "<{tag}{attrs} style=\"{style}\">{content}</{tag}>"
            ));
        }

        html
    }

    #[allow(clippy::too_many_arguments)]
    fn paragraph_style(
        &self,
        para: &ParaProps,
        base: &RunProps,
        in_cell: bool,
        heading: Option<u8>,
        is_title: bool,
        list_indent_pt: f32,
        break_before: bool,
    ) -> String {
        let mut style = String::new();
        let size = base.size_pt.unwrap_or(if is_title {
            22.0
        } else {
            self.default_size_pt
        });
        style.push_str(&format!("font-size:{size:.1}pt;"));
        if !base.fonts.is_empty() {
            style.push_str(&format!("font-family:{};", css_font_family(&base.fonts)));
        }
        let (default_top, default_bottom) = if in_cell {
            (0.0, 0.0)
        } else {
            match heading {
                Some(1) => (10.0, 6.0),
                Some(2) => (8.0, 4.0),
                Some(3) => (6.0, 3.0),
                Some(_) => (4.0, 2.0),
                None => (0.0, 3.0),
            }
        };
        let margin_top = para.margin_top_pt.unwrap_or(default_top);
        let margin_bottom = para.margin_bottom_pt.unwrap_or(default_bottom);
        style.push_str(&format!(
            "margin-top:{margin_top:.1}pt;margin-bottom:{margin_bottom:.1}pt;"
        ));
        let margin_left = para.margin_left_pt.unwrap_or(0.0) + list_indent_pt;
        if margin_left > 0.0 {
            style.push_str(&format!("margin-left:{margin_left:.1}pt;"));
        }
        if let Some(indent) = para.first_line_indent_pt {
            if indent.abs() > 0.01 {
                style.push_str(&format!("text-indent:{indent:.1}pt;"));
            }
        }
        if let Some(align) = &para.align {
            style.push_str(&format!("text-align:{align};"));
        }
        let line_height = para
            .line_height
            .clone()
            .unwrap_or_else(|| format!("{:.2}", self.default_line_height));
        style.push_str(&format!("line-height:{line_height};"));
        if let Some(background) = &para.background {
            style.push_str(&format!("background-color:{background};"));
        }
        if break_before {
            style.push_str("page-break-before:always;");
        }
        style
    }

    fn next_list_prefix(&mut self, num_id: &str, ilvl: u32) -> String {
        let Some(level) = self.numbering.level(num_id, ilvl).cloned() else {
            return "•".to_string();
        };
        let num_fmt = level.num_fmt.as_str();
        if num_fmt == "none" {
            return String::new();
        }
        if num_fmt == "bullet" {
            let text = level.lvl_text.trim();
            let usable = !text.is_empty() && text.chars().all(|ch| ch.is_ascii_graphic());
            return if usable {
                text.to_string()
            } else {
                "•".to_string()
            };
        }

        let counter = {
            let entry = self
                .counters
                .entry((num_id.to_string(), ilvl))
                .or_insert(level.start.saturating_sub(1));
            *entry += 1;
            *entry
        };
        let deeper: Vec<(String, u32)> = self
            .counters
            .keys()
            .filter(|(id, level)| id == num_id && *level > ilvl)
            .cloned()
            .collect();
        for key in deeper {
            self.counters.remove(&key);
        }

        let formatted = match num_fmt {
            "decimalZero" => format!("{counter:02}"),
            "lowerLetter" => alpha_number(counter, false),
            "upperLetter" => alpha_number(counter, true),
            "lowerRoman" => roman_number(counter).to_ascii_lowercase(),
            "upperRoman" => roman_number(counter),
            _ => counter.to_string(),
        };
        let lvl_text = level.lvl_text.as_str();
        if lvl_text.contains('%') {
            lvl_text.replace(&format!("%{}", ilvl + 1), &formatted)
        } else if lvl_text.trim().is_empty() {
            format!("{formatted}.")
        } else {
            lvl_text.to_string()
        }
    }

    // -----------------------------------------------------------------------
    // Inline content
    // -----------------------------------------------------------------------

    fn collect_inline(&mut self, nodes: &[XmlNode], base: &RunProps, out: &mut Vec<InlineFragment>) {
        for node in nodes {
            match node.name.as_str() {
                "r" => self.render_run(node, base, out),
                "hyperlink" => {
                    let mut inner = Vec::new();
                    self.collect_inline(&node.children, base, &mut inner);
                    let has_html = inner
                        .iter()
                        .any(|fragment| matches!(fragment, InlineFragment::Html(_)));
                    if has_html {
                        if let Some(href) = self.hyperlink_href(node) {
                            out.push(InlineFragment::Html(format!(
                                "<a href=\"{}\">",
                                escape_attr(&href)
                            )));
                            out.extend(inner);
                            out.push(InlineFragment::Html("</a>".to_string()));
                            continue;
                        }
                    }
                    out.extend(inner);
                }
                "ins" | "smartTag" | "fldSimple" | "customXml" | "moveTo" => {
                    self.collect_inline(&node.children, base, out);
                }
                "sdt" => {
                    if let Some(content) = node.child("sdtContent") {
                        self.collect_inline(&content.children, base, out);
                    }
                }
                "bookmarkStart" => self.record_bookmark(node),
                "oMath" | "oMathPara" => {
                    let text = node.all_text();
                    if !text.trim().is_empty() {
                        let css = run_css(base);
                        out.push(InlineFragment::Html(format!(
                            "<span style=\"{css}\">{}</span>",
                            escape_text(&text)
                        )));
                    }
                }
                "AlternateContent" => {
                    let chosen = node
                        .child("Choice")
                        .or_else(|| node.child("Fallback"));
                    if let Some(chosen) = chosen {
                        self.collect_inline(&chosen.children, base, out);
                    }
                }
                _ => {}
            }
        }
    }

    fn hyperlink_href(&self, link: &XmlNode) -> Option<String> {
        if let Some(anchor) = link.attr("anchor") {
            if !anchor.is_empty() {
                return Some(format!("#{anchor}"));
            }
        }
        if let Some(rid) = link.attr("id") {
            if let Some(rel) = self.rels.get(rid) {
                if !rel.target.is_empty() {
                    return Some(rel.target.clone());
                }
            }
        }
        None
    }

    fn render_run(&mut self, run: &XmlNode, base: &RunProps, out: &mut Vec<InlineFragment>) {
        let mut props = base.clone();
        if let Some(rpr) = run.child("rPr") {
            if let Some(char_style) = rpr.child("rStyle").and_then(|node| node.attr("val")) {
                for def in self.styles.chain(char_style) {
                    props.merge(&def.run);
                }
            }
            props.apply_node(rpr);
        }
        let css = run_css(&props);
        let mut text = String::new();

        for child in &run.children {
            match child.name.as_str() {
                "t" => text.push_str(&child.text),
                "tab" => text.push('\u{1}'),
                "br" | "cr" => {
                    if matches!(child.attr("type"), Some("page")) {
                        flush_text_piece(&mut text, &css, &props, out);
                        out.push(InlineFragment::PageBreak);
                    } else {
                        text.push('\n');
                    }
                }
                "noBreakHyphen" => text.push('-'),
                "sym" => {
                    if let Some(ch) = child
                        .attr("char")
                        .and_then(|value| u32::from_str_radix(value, 16).ok())
                        .and_then(char::from_u32)
                    {
                        text.push(ch);
                    }
                }
                "drawing" => {
                    flush_text_piece(&mut text, &css, &props, out);
                    if let Some(html) = self.drawing_html(child) {
                        out.push(InlineFragment::Html(html));
                    }
                }
                "pict" => {
                    flush_text_piece(&mut text, &css, &props, out);
                    if let Some(html) = self.vml_image_html(child) {
                        out.push(InlineFragment::Html(html));
                    }
                }
                _ => {}
            }
        }
        flush_text_piece(&mut text, &css, &props, out);
    }

    fn drawing_html(&mut self, drawing: &XmlNode) -> Option<String> {
        let blip = find_first(drawing, "blip")?;
        let embed = blip.attr("embed")?;
        self.image_html(embed, find_first(drawing, "extent"))
    }

    fn vml_image_html(&mut self, pict: &XmlNode) -> Option<String> {
        let imagedata = find_first(pict, "imagedata")?;
        let rid = imagedata.attr("id")?;
        let size = find_first(pict, "shape")
            .and_then(|shape| shape.attr("style"))
            .and_then(parse_vml_size)?;
        self.image_html_with_size(rid, Some(size))
    }

    fn image_html(&self, rid: &str, extent: Option<&XmlNode>) -> Option<String> {
        let size = extent.and_then(|node| {
            let cx = node.attr("cx").and_then(|v| v.parse::<f32>().ok())?;
            let cy = node.attr("cy").and_then(|v| v.parse::<f32>().ok())?;
            if cx > 0.0 && cy > 0.0 {
                Some((cx / 12700.0, cy / 12700.0))
            } else {
                None
            }
        });
        self.image_html_with_size(rid, size)
    }

    fn image_html_with_size(&self, rid: &str, size: Option<(f32, f32)>) -> Option<String> {
        let (mime, bytes) = self.images.get(rid)?;
        let encoded = base64::engine::general_purpose::STANDARD.encode(bytes);
        let style = match size {
            Some((width, height)) => format!(" style=\"width:{width:.1}pt;height:{height:.1}pt;\""),
            None => String::new(),
        };
        Some(format!(
            "<img src=\"data:{mime};base64,{encoded}\"{style}>"
        ))
    }

    // -----------------------------------------------------------------------
    // Tables
    // -----------------------------------------------------------------------

    fn table_html(&mut self, table: &XmlNode) -> String {
        let break_before = std::mem::take(&mut self.pending_page_break);
        let tbl_pr = table.child("tblPr");

        let mut bordered = false;
        let mut border_pt = 0.5f32;
        if let Some(borders) = tbl_pr.and_then(|node| node.child("tblBorders")) {
            for side in &borders.children {
                if let Some(val) = side.attr("val") {
                    if !matches!(val, "nil" | "none") {
                        bordered = true;
                        if let Some(sz) = side.attr("sz").and_then(|v| v.parse::<f32>().ok()) {
                            border_pt = (sz / 8.0).clamp(0.25, 6.0);
                        }
                    }
                }
            }
        }
        if !bordered {
            if let Some(style_id) = tbl_pr
                .and_then(|node| node.child("tblStyle"))
                .and_then(|node| node.attr("val"))
            {
                if self.styles.has_table_borders(style_id) {
                    bordered = true;
                }
            }
        }

        let mut width_css = "100%".to_string();
        if let Some(tbl_w) = tbl_pr.and_then(|node| node.child("tblW")) {
            if let Some(value) = tbl_w.attr("w") {
                match tbl_w.attr("type").unwrap_or("auto") {
                    "dxa" => {
                        if let Ok(twips) = value.parse::<f32>() {
                            let width_pt = twips / 20.0;
                            if width_pt > 20.0 {
                                width_css = format!("{width_pt:.1}pt");
                            }
                        }
                    }
                    "pct" => {
                        if let Ok(pct) = value.parse::<f32>() {
                            width_css = format!("{:.1}%", pct / 50.0);
                        }
                    }
                    _ => {}
                }
            }
        }

        let grid: Vec<f32> = table
            .child("tblGrid")
            .map(|grid| {
                grid.children_named("gridCol")
                    .filter_map(|column| {
                        column
                            .attr("w")
                            .and_then(|v| v.parse::<f32>().ok())
                            .map(|v| v / 20.0)
                    })
                    .collect()
            })
            .unwrap_or_default();

        let mut head_rows: Vec<&XmlNode> = Vec::new();
        let mut body_rows: Vec<&XmlNode> = Vec::new();
        for row in table.children_named("tr") {
            let is_header = row
                .child("trPr")
                .and_then(|node| node.child("tblHeader"))
                .map(toggle)
                .unwrap_or(false);
            if is_header && body_rows.is_empty() {
                head_rows.push(row);
            } else {
                body_rows.push(row);
            }
        }

        let mut html = String::new();
        if break_before {
            html.push_str(
                "<div style=\"page-break-before:always;height:0;line-height:0;font-size:1pt;margin:0;padding:0;\"></div>",
            );
        }
        html.push_str(&format!(
            "<table style=\"width:{width_css};border-collapse:collapse;margin-top:6pt;margin-bottom:6pt;\">"
        ));
        if !head_rows.is_empty() {
            html.push_str("<thead>");
            for row in head_rows {
                html.push_str(&self.table_row_html(row, &grid, bordered, border_pt));
            }
            html.push_str("</thead>");
        }
        html.push_str("<tbody>");
        for row in body_rows {
            html.push_str(&self.table_row_html(row, &grid, bordered, border_pt));
        }
        html.push_str("</tbody></table>");
        html
    }

    fn table_row_html(
        &mut self,
        row: &XmlNode,
        grid: &[f32],
        bordered: bool,
        border_pt: f32,
    ) -> String {
        let mut html = String::from("<tr>");
        let mut column = 0usize;

        for cell in row.children_named("tc") {
            let tc_pr = cell.child("tcPr");
            let span = tc_pr
                .and_then(|node| node.child("gridSpan"))
                .and_then(|node| node.attr("val"))
                .and_then(|value| value.parse::<usize>().ok())
                .unwrap_or(1)
                .max(1);
            let width = cell_width_pt(tc_pr, grid, column, span);
            let vmerge_continue = tc_pr
                .and_then(|node| node.child("vMerge"))
                .map(|node| node.attr("val").unwrap_or("continue") == "continue")
                .unwrap_or(false);
            let background = tc_pr
                .and_then(|node| node.child("shd"))
                .and_then(|node| node.attr("fill"))
                .and_then(|fill| normalize_hex(Some(fill)));
            let valign = match tc_pr
                .and_then(|node| node.child("vAlign"))
                .and_then(|node| node.attr("val"))
                .unwrap_or("top")
            {
                "center" => "middle",
                "bottom" => "bottom",
                _ => "top",
            };

            let mut style = String::new();
            if let Some(width) = width {
                style.push_str(&format!("width:{width:.1}pt;"));
            }
            if bordered {
                style.push_str(&format!("border:{border_pt:.2}pt solid #000000;"));
            }
            style.push_str(&format!("padding:3pt 5pt;vertical-align:{valign};"));
            if let Some(background) = &background {
                style.push_str(&format!("background-color:{background};"));
            }

            let colspan = if span > 1 {
                format!(" colspan=\"{span}\"")
            } else {
                String::new()
            };
            let content = if vmerge_continue {
                String::new()
            } else {
                self.cell_content(cell)
            };
            html.push_str(&format!(
                "<td{colspan} style=\"{style}\">{content}</td>"
            ));
            column += span;
        }

        html.push_str("</tr>");
        html
    }

    fn cell_content(&mut self, cell: &XmlNode) -> String {
        let mut out = String::new();
        for child in &cell.children {
            match child.name.as_str() {
                "p" => out.push_str(&self.paragraph_html(child, true)),
                "tbl" => {
                    for line in nested_table_lines(child) {
                        if line.trim().is_empty() {
                            continue;
                        }
                        out.push_str(&format!(
                            "<p style=\"margin:0 0 2pt 0;\">{}</p>",
                            escape_text(&line)
                        ));
                    }
                }
                "sdt" => {
                    if let Some(content) = child.child("sdtContent") {
                        out.push_str(&self.cell_content(content));
                    }
                }
                "bookmarkStart" => self.record_bookmark(child),
                _ => {}
            }
        }
        out
    }
}

fn cell_width_pt(tc_pr: Option<&XmlNode>, grid: &[f32], column: usize, span: usize) -> Option<f32> {
    if let Some(tc_w) = tc_pr.and_then(|node| node.child("tcW")) {
        if tc_w.attr("type").unwrap_or("dxa") == "dxa" {
            if let Some(value) = tc_w.attr("w").and_then(|v| v.parse::<f32>().ok()) {
                let width_pt = value / 20.0;
                if width_pt > 1.0 {
                    return Some(width_pt);
                }
            }
        }
    }
    if !grid.is_empty() {
        let total: f32 = grid.iter().skip(column).take(span).sum();
        if total > 1.0 {
            return Some(total);
        }
    }
    None
}

fn nested_table_lines(table: &XmlNode) -> Vec<String> {
    let mut lines = Vec::new();
    for row in table.children_named("tr") {
        let mut cells = Vec::new();
        for cell in row.children_named("tc") {
            cells.push(
                cell.all_text()
                    .split_whitespace()
                    .collect::<Vec<_>>()
                    .join(" "),
            );
        }
        lines.push(cells.join(" | "));
    }
    lines
}

// ---------------------------------------------------------------------------
// Style / HTML helpers
// ---------------------------------------------------------------------------

fn heading_level_from_style(names: &[String], style_id: Option<&str>) -> Option<u8> {
    if let Some(level) = names.iter().find_map(|name| parse_heading_name(name)) {
        return Some(level);
    }
    style_id.and_then(parse_heading_name)
}

fn parse_heading_name(name: &str) -> Option<u8> {
    let trimmed = name.trim();
    let lower = trimmed.to_ascii_lowercase();
    let rest = if let Some(rest) = lower.strip_prefix("heading") {
        rest
    } else if let Some(rest) = trimmed.strip_prefix("标题") {
        rest
    } else {
        return None;
    };
    match rest.trim() {
        "1" => Some(1),
        "2" => Some(2),
        "3" => Some(3),
        "4" => Some(4),
        "5" => Some(5),
        "6" => Some(6),
        _ => None,
    }
}

fn is_title_style(names: &[String], style_id: Option<&str>) -> bool {
    if names
        .iter()
        .any(|name| name.trim().eq_ignore_ascii_case("title"))
    {
        return true;
    }
    style_id
        .map(|id| id.trim().eq_ignore_ascii_case("title"))
        .unwrap_or(false)
}

fn css_font_family(fonts: &[String]) -> String {
    fonts
        .iter()
        .map(|family| format!("'{}'", family.replace(['\'', '"'], "")))
        .collect::<Vec<_>>()
        .join(",")
}

fn run_css(props: &RunProps) -> String {
    let mut css = String::new();
    if let Some(size) = props.size_pt {
        css.push_str(&format!("font-size:{size:.1}pt;"));
    }
    css.push_str(if props.bold == Some(true) {
        "font-weight:bold;"
    } else {
        "font-weight:normal;"
    });
    css.push_str(if props.italic == Some(true) {
        "font-style:italic;"
    } else {
        "font-style:normal;"
    });
    let mut decorations: Vec<&str> = Vec::new();
    if props.underline == Some(true) {
        decorations.push("underline");
    }
    if props.strike == Some(true) {
        decorations.push("line-through");
    }
    if !decorations.is_empty() {
        css.push_str(&format!("text-decoration:{};", decorations.join(" ")));
    }
    if let Some(color) = &props.color {
        css.push_str(&format!("color:{color};"));
    }
    if let Some(background) = &props.background {
        css.push_str(&format!("background-color:{background};"));
    }
    if !props.fonts.is_empty() {
        css.push_str(&format!("font-family:{};", css_font_family(&props.fonts)));
    }
    css
}

fn flush_text_piece(text: &mut String, css: &str, props: &RunProps, out: &mut Vec<InlineFragment>) {
    if text.is_empty() {
        return;
    }
    let raw = std::mem::take(text);
    let mut inner = String::new();
    for (line_index, line) in raw.split('\n').enumerate() {
        if line_index > 0 {
            inner.push_str("<br>");
        }
        for (tab_index, part) in line.split('\u{1}').enumerate() {
            if tab_index > 0 {
                inner.push_str("<span style=\"display:inline-block;width:21pt\"></span>");
            }
            if !part.is_empty() {
                inner.push_str(&escape_text(part));
            }
        }
    }
    if inner.is_empty() {
        return;
    }
    let wrapped = match props.vert_align {
        Some("sup") => format!("<sup>{inner}</sup>"),
        Some("sub") => format!("<sub>{inner}</sub>"),
        _ => inner,
    };
    out.push(InlineFragment::Html(format!(
        "<span style=\"{css}\">{wrapped}</span>"
    )));
}

fn escape_attr(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    for ch in value.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '"' => out.push_str("&quot;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            _ => out.push(ch),
        }
    }
    out
}

/// Escape text for HTML and keep runs of spaces visible (`&nbsp;`) so Word
/// spacing survives CSS whitespace collapsing.
fn escape_text(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut previous_space = true;
    for ch in text.chars() {
        match ch {
            '&' => {
                out.push_str("&amp;");
                previous_space = false;
            }
            '<' => {
                out.push_str("&lt;");
                previous_space = false;
            }
            '>' => {
                out.push_str("&gt;");
                previous_space = false;
            }
            ' ' => {
                if previous_space {
                    out.push_str("&nbsp;");
                } else {
                    out.push(' ');
                }
                previous_space = true;
            }
            '\t' | '\n' | '\r' => {
                out.push(' ');
                previous_space = true;
            }
            _ => {
                out.push(ch);
                previous_space = false;
            }
        }
    }
    out
}

fn parse_vml_size(style: &str) -> Option<(f32, f32)> {
    let mut width = None;
    let mut height = None;
    for part in style.split(';') {
        let Some((key, value)) = part.split_once(':') else {
            continue;
        };
        match key.trim() {
            "width" => width = vml_length_pt(value),
            "height" => height = vml_length_pt(value),
            _ => {}
        }
    }
    match (width, height) {
        (Some(width), Some(height)) if width > 0.0 && height > 0.0 => Some((width, height)),
        _ => None,
    }
}

fn vml_length_pt(value: &str) -> Option<f32> {
    let lower = value.trim().to_ascii_lowercase();
    if let Some(number) = lower.strip_suffix("pt") {
        return number.trim().parse::<f32>().ok();
    }
    if let Some(number) = lower.strip_suffix("px") {
        return number.trim().parse::<f32>().ok().map(|v| v * 0.75);
    }
    if let Some(number) = lower.strip_suffix("in") {
        return number.trim().parse::<f32>().ok().map(|v| v * 72.0);
    }
    if let Some(number) = lower.strip_suffix("cm") {
        return number.trim().parse::<f32>().ok().map(|v| v * 28.346_457);
    }
    if let Some(number) = lower.strip_suffix("mm") {
        return number.trim().parse::<f32>().ok().map(|v| v * 2.834_646);
    }
    lower.parse::<f32>().ok()
}

fn wrap_html(body: &str, body_size_pt: f32, family: Option<&str>, line_height: f32) -> String {
    let family_css = match family {
        Some(family) => format!("font-family:{};", css_font_family(&[family.to_string()])),
        None => String::new(),
    };
    format!(
        "<!DOCTYPE html><html><head><meta charset=\"utf-8\"><style>\
         html, body {{ margin: 0; padding: 0; }}\
         body {{ font-size: {body_size_pt:.1}pt; {family_css} line-height: {line_height:.2}; }}\
         p {{ margin: 0 0 3pt 0; }}\
         table {{ border-collapse: collapse; }}\
         td, th {{ padding: 3pt 5pt; vertical-align: top; }}\
         a {{ color: #0563c1; text-decoration: underline; }}\
         </style></head><body>{body}</body></html>"
    )
}
