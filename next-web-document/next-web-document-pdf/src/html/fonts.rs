use std::{
    collections::HashMap,
    fs,
    path::{Path, PathBuf},
    sync::Arc,
};

use ttf_parser::{Face, GlyphId};

use crate::{PdfResult, error::pdf_error::PdfError, html::options::HtmlToPdfOptions};

/// One glyph emitted while shaping a text run.
#[derive(Debug, Clone)]
pub struct ShapedGlyph {
    /// First character of the source cluster (kept for convenience).
    pub ch: char,
    /// Full source text of the cluster (ligatures may span multiple characters).
    pub text: String,
    pub gid: u16,
    pub advance_px: f32,
}

/// Consecutive glyphs rendered with the same font face.
#[derive(Debug, Clone)]
pub struct ShapedPiece {
    pub font_id: usize,
    pub glyphs: Vec<ShapedGlyph>,
    pub width_px: f32,
}

/// An embedded font face (already validated with `ttf-parser`).
pub struct LoadedFont {
    pub data: Arc<Vec<u8>>,
    pub face_index: u32,
    pub path: PathBuf,
    pub family: String,
    pub bold: bool,
    pub italic: bool,
    pub units_per_em: u16,
    pub ascender: i16,
    pub descender: i16,
    pub bbox: [i16; 4],
    pub weight: u16,
    pub italic_angle: f32,
}

impl LoadedFont {
    fn face(&self) -> Option<Face<'_>> {
        Face::parse(&self.data, self.face_index).ok()
    }

    pub fn glyph_index(&self, ch: char) -> Option<u16> {
        self.face()
            .and_then(|face| face.glyph_index(ch))
            .map(|gid| gid.0)
    }

    pub fn has_glyph(&self, ch: char) -> bool {
        self.glyph_index(ch).is_some()
    }

    /// Horizontal advance of `gid` in font units.
    pub fn advance_units(&self, gid: u16) -> f32 {
        let fallback = f32::from(self.units_per_em) * 0.5;
        self.face()
            .and_then(|face| face.glyph_hor_advance(GlyphId(gid)))
            .map(f32::from)
            .unwrap_or(fallback)
    }

    pub fn advance_px(&self, gid: u16, size_px: f32) -> f32 {
        self.advance_units(gid) * size_px / f32::from(self.units_per_em.max(1))
    }

    pub fn advance_1000(&self, gid: u16) -> f32 {
        self.advance_units(gid) * 1000.0 / f32::from(self.units_per_em.max(1))
    }

    pub fn ascent_px(&self, size_px: f32) -> f32 {
        f32::from(self.ascender) * size_px / f32::from(self.units_per_em.max(1))
    }

    pub fn descent_px(&self, size_px: f32) -> f32 {
        -(f32::from(self.descender) * size_px / f32::from(self.units_per_em.max(1)))
    }

    /// PostScript-ish name used for PDF font dictionaries.
    pub fn postscript_name(&self) -> String {
        let raw = if self.family.trim().is_empty() {
            "Embedded".to_string()
        } else {
            self.family.clone()
        };
        let sanitized: String = raw
            .chars()
            .filter(|c| c.is_ascii_alphanumeric() || *c == '-' || *c == '_')
            .collect();
        if sanitized.is_empty() {
            "Embedded".to_string()
        } else {
            sanitized
        }
    }
}

#[derive(Debug, Clone)]
struct FontCandidate {
    family: String,
    bold: bool,
    italic: bool,
    path: PathBuf,
    face_index: u32,
}

/// Font registry, resolver and shaper.
pub struct FontStore {
    fonts: Vec<LoadedFont>,
    loaded_map: HashMap<(PathBuf, u32), usize>,
    file_cache: HashMap<PathBuf, Arc<Vec<u8>>>,
    candidates: Vec<FontCandidate>,
    resolved: HashMap<(Vec<String>, u16, bool), usize>,
    glyph_cache: HashMap<(usize, char), Option<(u16, f32)>>,
    default_font_path: Option<PathBuf>,
    default_loaded: Option<usize>,
}

impl FontStore {
    pub fn new(options: &HtmlToPdfOptions) -> Self {
        let mut store = Self {
            fonts: Vec::new(),
            loaded_map: HashMap::new(),
            file_cache: HashMap::new(),
            candidates: Vec::new(),
            resolved: HashMap::new(),
            glyph_cache: HashMap::new(),
            default_font_path: options.default_font.clone(),
            default_loaded: None,
        };
        store.register_system_fonts();
        for path in &options.font_paths {
            store.register_font_file(path);
        }
        store
    }

    fn register_system_fonts(&mut self) {
        let win = |file: &str| PathBuf::from(format!(r"C:\Windows\Fonts\{file}"));
        let mac = |file: &str| PathBuf::from(file);
        let linux = |file: &str| PathBuf::from(file);

        // (aliases, regular, bold, italic, bold_italic, face_index)
        let families: Vec<(Vec<&str>, PathBuf, PathBuf, Option<PathBuf>, Option<PathBuf>, u32)> = vec![
            (
                vec!["microsoft yahei", "微软雅黑"],
                win("msyh.ttc"),
                win("msyhbd.ttc"),
                None,
                None,
                0,
            ),
            (
                vec!["simsun", "宋体", "nsimsun", "新宋体"],
                win("simsun.ttc"),
                win("simsunb.ttf"),
                None,
                None,
                0,
            ),
            (
                vec!["simhei", "黑体"],
                win("simhei.ttf"),
                win("simhei.ttf"),
                None,
                None,
                0,
            ),
            (
                vec!["dengxian", "等线"],
                win("Deng.ttf"),
                win("Dengb.ttf"),
                Some(win("Dengl.ttf")),
                None,
                0,
            ),
            (
                vec!["kaiti", "楷体", "stkaiti"],
                win("STKAITI.TTF"),
                win("STKAITI.TTF"),
                None,
                None,
                0,
            ),
            (
                vec!["fangsong", "仿宋", "simfang"],
                win("simfang.ttf"),
                win("simfang.ttf"),
                None,
                None,
                0,
            ),
            (
                vec!["arial"],
                win("arial.ttf"),
                win("arialbd.ttf"),
                Some(win("ariali.ttf")),
                Some(win("arialbi.ttf")),
                0,
            ),
            (
                vec!["arial unicode ms"],
                win("ARIALUNI.TTF"),
                win("ARIALUNI.TTF"),
                None,
                None,
                0,
            ),
            (
                vec!["times new roman", "times"],
                win("times.ttf"),
                win("timesbd.ttf"),
                Some(win("timesi.ttf")),
                Some(win("timesbi.ttf")),
                0,
            ),
            (
                vec!["courier new", "courier"],
                win("cour.ttf"),
                win("courbd.ttf"),
                Some(win("couri.ttf")),
                Some(win("courbi.ttf")),
                0,
            ),
            (
                vec!["consolas"],
                win("consola.ttf"),
                win("consolab.ttf"),
                Some(win("consolai.ttf")),
                Some(win("consolaz.ttf")),
                0,
            ),
            (
                vec!["calibri"],
                win("calibri.ttf"),
                win("calibrib.ttf"),
                Some(win("calibrii.ttf")),
                Some(win("calibriz.ttf")),
                0,
            ),
            (
                vec!["georgia"],
                win("georgia.ttf"),
                win("georgiab.ttf"),
                Some(win("georgiai.ttf")),
                Some(win("georgiaz.ttf")),
                0,
            ),
            (
                vec!["verdana"],
                win("verdana.ttf"),
                win("verdanab.ttf"),
                Some(win("verdanai.ttf")),
                Some(win("verdanaz.ttf")),
                0,
            ),
            (
                vec!["segoe ui"],
                win("segoeui.ttf"),
                win("segoeuib.ttf"),
                Some(win("segoeuii.ttf")),
                Some(win("segoeuiz.ttf")),
                0,
            ),
            (
                vec!["tahoma"],
                win("tahoma.ttf"),
                win("tahomabd.ttf"),
                None,
                None,
                0,
            ),
            // macOS common fonts
            (
                vec!["pingfang sc", "pingfang"],
                mac("/System/Library/Fonts/PingFang.ttc"),
                mac("/System/Library/Fonts/PingFang.ttc"),
                None,
                None,
                0,
            ),
            (
                vec!["songti sc", "songti"],
                mac("/System/Library/Fonts/Supplemental/Songti.ttc"),
                mac("/System/Library/Fonts/Supplemental/Songti.ttc"),
                None,
                None,
                0,
            ),
            (
                vec!["heiti sc", "heiti"],
                mac("/System/Library/Fonts/STHeiti Light.ttc"),
                mac("/System/Library/Fonts/STHeiti Medium.ttc"),
                None,
                None,
                0,
            ),
            (
                vec!["arial unicode ms"],
                mac("/System/Library/Fonts/Supplemental/Arial Unicode.ttf"),
                mac("/System/Library/Fonts/Supplemental/Arial Unicode.ttf"),
                None,
                None,
                0,
            ),
            (
                vec!["times new roman", "times"],
                mac("/System/Library/Fonts/Supplemental/Times New Roman.ttf"),
                mac("/System/Library/Fonts/Supplemental/Times New Roman Bold.ttf"),
                Some(mac("/System/Library/Fonts/Supplemental/Times New Roman Italic.ttf")),
                None,
                0,
            ),
            // Linux common fonts
            (
                vec!["noto sans cjk sc", "noto sans cjk"],
                linux("/usr/share/fonts/opentype/noto/NotoSansCJK-Regular.ttc"),
                linux("/usr/share/fonts/opentype/noto/NotoSansCJK-Bold.ttc"),
                None,
                None,
                0,
            ),
            (
                vec!["noto serif cjk sc", "noto serif cjk"],
                linux("/usr/share/fonts/opentype/noto/NotoSerifCJK-Regular.ttc"),
                linux("/usr/share/fonts/opentype/noto/NotoSerifCJK-Bold.ttc"),
                None,
                None,
                0,
            ),
            (
                vec!["dejavu sans"],
                linux("/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf"),
                linux("/usr/share/fonts/truetype/dejavu/DejaVuSans-Bold.ttf"),
                Some(linux("/usr/share/fonts/truetype/dejavu/DejaVuSans-Oblique.ttf")),
                Some(linux("/usr/share/fonts/truetype/dejavu/DejaVuSans-BoldOblique.ttf")),
                0,
            ),
            (
                vec!["dejavu serif"],
                linux("/usr/share/fonts/truetype/dejavu/DejaVuSerif.ttf"),
                linux("/usr/share/fonts/truetype/dejavu/DejaVuSerif-Bold.ttf"),
                None,
                None,
                0,
            ),
            (
                vec!["dejavu sans mono"],
                linux("/usr/share/fonts/truetype/dejavu/DejaVuSansMono.ttf"),
                linux("/usr/share/fonts/truetype/dejavu/DejaVuSansMono-Bold.ttf"),
                None,
                None,
                0,
            ),
            (
                vec!["liberation sans"],
                linux("/usr/share/fonts/truetype/liberation/LiberationSans-Regular.ttf"),
                linux("/usr/share/fonts/truetype/liberation/LiberationSans-Bold.ttf"),
                Some(linux("/usr/share/fonts/truetype/liberation/LiberationSans-Italic.ttf")),
                Some(linux("/usr/share/fonts/truetype/liberation/LiberationSans-BoldItalic.ttf")),
                0,
            ),
            (
                vec!["liberation serif"],
                linux("/usr/share/fonts/truetype/liberation/LiberationSerif-Regular.ttf"),
                linux("/usr/share/fonts/truetype/liberation/LiberationSerif-Bold.ttf"),
                Some(linux("/usr/share/fonts/truetype/liberation/LiberationSerif-Italic.ttf")),
                Some(linux("/usr/share/fonts/truetype/liberation/LiberationSerif-BoldItalic.ttf")),
                0,
            ),
            (
                vec!["liberation mono"],
                linux("/usr/share/fonts/truetype/liberation/LiberationMono-Regular.ttf"),
                linux("/usr/share/fonts/truetype/liberation/LiberationMono-Bold.ttf"),
                None,
                None,
                0,
            ),
        ];

        for (aliases, regular, bold, italic, bold_italic, face_index) in families {
            if !regular.exists() {
                continue;
            }
            for alias in aliases {
                let family = normalize_family(alias);
                self.candidates.push(FontCandidate {
                    family: family.clone(),
                    bold: false,
                    italic: false,
                    path: regular.clone(),
                    face_index,
                });
                self.candidates.push(FontCandidate {
                    family: family.clone(),
                    bold: true,
                    italic: false,
                    path: if bold.exists() { bold.clone() } else { regular.clone() },
                    face_index,
                });
                let italic_path = italic.clone().filter(|p| p.exists()).unwrap_or_else(|| regular.clone());
                self.candidates.push(FontCandidate {
                    family: family.clone(),
                    bold: false,
                    italic: true,
                    path: italic_path,
                    face_index,
                });
                let bi_path = bold_italic
                    .clone()
                    .filter(|p| p.exists())
                    .unwrap_or_else(|| self.candidates.last().map(|c| c.path.clone()).unwrap_or_else(|| regular.clone()));
                self.candidates.push(FontCandidate {
                    family,
                    bold: true,
                    italic: true,
                    path: bi_path,
                    face_index,
                });
            }
        }
    }

    /// Register all faces of an arbitrary font file under their internal family names.
    pub fn register_font_file(&mut self, path: &Path) {
        let Ok(data) = fs::read(path) else {
            tracing::warn!("font file not readable: {}", path.display());
            return;
        };
        let count = ttf_parser::fonts_in_collection(&data).unwrap_or(1).max(1);
        for index in 0..count {
            let Ok(face) = Face::parse(&data, index) else {
                continue;
            };
            let family = face_family_name(&face).unwrap_or_else(|| {
                path.file_stem()
                    .and_then(|stem| stem.to_str())
                    .unwrap_or("custom")
                    .to_string()
            });
            let family = normalize_family(&family);
            let bold = face.is_bold() || face.weight().to_number() >= 600;
            let italic = face.is_italic();
            self.candidates.push(FontCandidate {
                family,
                bold,
                italic,
                path: path.to_path_buf(),
                face_index: index,
            });
        }
        self.resolved.clear();
    }

    /// Register faces of a font file under an explicit CSS family name (`@font-face`).
    pub fn register_font_file_as(&mut self, path: &Path, family: &str) {
        let Ok(data) = fs::read(path) else {
            tracing::warn!("font file not readable: {}", path.display());
            return;
        };
        let family = normalize_family(family);
        let count = ttf_parser::fonts_in_collection(&data).unwrap_or(1).max(1);
        for index in 0..count {
            let Ok(face) = Face::parse(&data, index) else {
                continue;
            };
            let bold = face.is_bold() || face.weight().to_number() >= 600;
            let italic = face.is_italic();
            self.candidates.push(FontCandidate {
                family: family.clone(),
                bold,
                italic,
                path: path.to_path_buf(),
                face_index: index,
            });
        }
        self.resolved.clear();
    }

    fn load_candidate(&mut self, candidate: &FontCandidate) -> Option<usize> {
        let key = (candidate.path.clone(), candidate.face_index);
        if let Some(&id) = self.loaded_map.get(&key) {
            return Some(id);
        }
        let data = if let Some(data) = self.file_cache.get(&candidate.path) {
            data.clone()
        } else {
            let data = fs::read(&candidate.path).ok()?;
            let data = Arc::new(data);
            self.file_cache.insert(candidate.path.clone(), data.clone());
            data
        };
        let face = Face::parse(&data, candidate.face_index).ok()?;
        let bbox = face.global_bounding_box();
        let loaded = LoadedFont {
            data: data.clone(),
            face_index: candidate.face_index,
            path: candidate.path.clone(),
            family: candidate.family.clone(),
            bold: candidate.bold,
            italic: candidate.italic,
            units_per_em: face.units_per_em(),
            ascender: face.ascender(),
            descender: face.descender(),
            bbox: [bbox.x_min, bbox.y_min, bbox.x_max, bbox.y_max],
            weight: face.weight().to_number(),
            italic_angle: face.italic_angle(),
        };
        let id = self.fonts.len();
        self.fonts.push(loaded);
        self.loaded_map.insert(key, id);
        Some(id)
    }

    fn load_default_font(&mut self) -> Option<usize> {
        if let Some(id) = self.default_loaded {
            return Some(id);
        }
        let path = self.default_font_path.clone()?;
        let data = Arc::new(fs::read(&path).ok()?);
        let (family, units_per_em, ascender, descender, bbox, weight, italic_angle) = {
            let face = Face::parse(&data, 0).ok()?;
            let box_data = face.global_bounding_box();
            (
                face_family_name(&face).unwrap_or_else(|| "Default".to_string()),
                face.units_per_em(),
                face.ascender(),
                face.descender(),
                [box_data.x_min, box_data.y_min, box_data.x_max, box_data.y_max],
                face.weight().to_number(),
                face.italic_angle(),
            )
        };
        let loaded = LoadedFont {
            data,
            face_index: 0,
            path,
            family,
            bold: false,
            italic: false,
            units_per_em,
            ascender,
            descender,
            bbox,
            weight,
            italic_angle,
        };
        let id = self.fonts.len();
        self.fonts.push(loaded);
        self.default_loaded = Some(id);
        Some(id)
    }

    /// Resolve a CSS font-family list to a loaded face id.
    pub fn resolve(
        &mut self,
        families: &[String],
        weight: u16,
        italic: bool,
    ) -> PdfResult<usize> {
        let bold = weight >= 600;
        let key = (families.to_vec(), weight, italic);
        if let Some(&id) = self.resolved.get(&key) {
            return Ok(id);
        }

        let mut expanded: Vec<String> = Vec::new();
        for family in families {
            for name in expand_family(family) {
                if !expanded.contains(&name) {
                    expanded.push(name);
                }
            }
        }
        if expanded.is_empty() {
            expanded = expand_family("sans-serif");
        }

        for family in &expanded {
            let matches: Vec<usize> = self
                .candidates
                .iter()
                .enumerate()
                .filter(|(_, candidate)| candidate.family == *family)
                .map(|(index, _)| index)
                .collect();
            if matches.is_empty() {
                continue;
            }
            // Rank variants: exact style first, then same bold, then same italic, then regular.
            let mut ranked: Vec<(u8, usize)> = matches
                .into_iter()
                .map(|index| {
                    let candidate = &self.candidates[index];
                    let score = match (candidate.bold == bold, candidate.italic == italic) {
                        (true, true) => 0,
                        (true, false) => 1,
                        (false, true) => 2,
                        (false, false) => 3,
                    };
                    (score, index)
                })
                .collect();
            ranked.sort_by_key(|(score, _)| *score);
            for (_, index) in ranked {
                let candidate = self.candidates[index].clone();
                if let Some(id) = self.load_candidate(&candidate) {
                    self.resolved.insert(key.clone(), id);
                    return Ok(id);
                }
            }
        }

        if let Some(id) = self.load_default_font() {
            self.resolved.insert(key, id);
            return Ok(id);
        }

        if let Some(candidate) = self.candidates.first().cloned() {
            if let Some(id) = self.load_candidate(&candidate) {
                self.resolved.insert(key, id);
                return Ok(id);
            }
        }

        Err(PdfError::font(
            "no usable font found; install a system font or set HtmlToPdfOptions.default_font",
        ))
    }

    /// Resolve the default body font (sans-serif, regular).
    pub fn default_primary(&mut self) -> PdfResult<usize> {
        self.resolve(&["sans-serif".to_string()], 400, false)
    }

    fn glyph_for_char(&mut self, primary: usize, ch: char) -> (usize, Option<(u16, f32)>) {
        if let Some(cached) = self.glyph_cache.get(&(primary, ch)) {
            return (primary, *cached);
        }
        let primary_font = &self.fonts[primary];
        if let Some(gid) = primary_font.glyph_index(ch) {
            let entry = (gid, primary_font.advance_units(gid));
            self.glyph_cache.insert((primary, ch), Some(entry));
            return (primary, Some(entry));
        }
        // Whitespace always uses the space glyph of the primary font when available.
        if ch.is_whitespace() {
            if let Some(gid) = primary_font.glyph_index(' ') {
                let entry = (gid, primary_font.advance_units(gid));
                self.glyph_cache.insert((primary, ch), Some(entry));
                return (primary, Some(entry));
            }
            let units = f32::from(primary_font.units_per_em) * 0.5;
            let entry = (0u16, units);
            self.glyph_cache.insert((primary, ch), Some(entry));
            return (primary, Some(entry));
        }

        // Fallback chain for missing glyphs (CJK, symbols, ...).
        let fallback_families = [
            "microsoft yahei",
            "simsun",
            "simhei",
            "arial unicode ms",
            "noto sans cjk sc",
            "dejavu sans",
            "arial",
        ];
        for family in fallback_families {
            let Some(index) = self
                .candidates
                .iter()
                .position(|c| c.family == family && !c.bold && !c.italic)
            else {
                continue;
            };
            let candidate = self.candidates[index].clone();
            let Some(id) = self.load_candidate(&candidate) else {
                continue;
            };
            if let Some(gid) = self.fonts[id].glyph_index(ch) {
                let entry = (gid, self.fonts[id].advance_units(gid));
                self.glyph_cache.insert((primary, ch), Some(entry));
                return (id, Some(entry));
            }
        }

        self.glyph_cache.insert((primary, ch), None);
        (primary, None)
    }

    /// Shape `text` with `primary`, falling back to other faces for missing glyphs.
    ///
    /// Uses `rustybuzz` for OpenType shaping (kerning, ligatures, complex scripts) and
    /// `unicode-bidi` to reorder bidirectional text into visual chunks. Each glyph keeps
    /// its source cluster text so ToUnicode maps ligatures back to the full string.
    pub fn shape_text(&mut self, primary: usize, text: &str, size_px: f32) -> Vec<ShapedPiece> {
        let mut pieces: Vec<ShapedPiece> = Vec::new();
        let mut runs: Vec<(usize, String)> = Vec::new();
        for ch in text.chars() {
            if ch == '\n' || ch == '\r' {
                continue;
            }
            let (font_id, _) = self.glyph_for_char(primary, ch);
            if let Some((last_font, buffer)) = runs.last_mut() {
                if *last_font == font_id {
                    buffer.push(ch);
                    continue;
                }
            }
            runs.push((font_id, ch.to_string()));
        }
        for (font_id, run_text) in runs {
            self.shape_run(font_id, &run_text, size_px, &mut pieces);
        }
        pieces
    }

    fn shape_run(
        &self,
        font_id: usize,
        text: &str,
        size_px: f32,
        pieces: &mut Vec<ShapedPiece>,
    ) {
        let mut chunks: Vec<(String, bool)> = Vec::new();
        if text.is_ascii() {
            chunks.push((text.to_string(), false));
        } else {
            let bidi = unicode_bidi::BidiInfo::new(text, None);
            if bidi.has_rtl() {
                for paragraph in &bidi.paragraphs {
                    let (levels, visual_runs) = bidi.visual_runs(paragraph, paragraph.range.clone());
                    for run in visual_runs {
                        let relative = run.start.saturating_sub(paragraph.range.start);
                        let rtl = levels
                            .get(relative)
                            .map(|level| level.is_rtl())
                            .unwrap_or(false);
                        chunks.push((text[run].to_string(), rtl));
                    }
                }
            } else {
                chunks.push((text.to_string(), false));
            }
        }
        for (chunk, rtl) in chunks {
            if chunk.is_empty() {
                continue;
            }
            let glyphs = match self.shape_chunk(font_id, &chunk, size_px, rtl) {
                Some(glyphs) if !glyphs.is_empty() => glyphs,
                _ => self.shape_chunk_fallback(font_id, &chunk, size_px),
            };
            let width: f32 = glyphs.iter().map(|glyph| glyph.advance_px).sum();
            if let Some(last) = pieces.last_mut() {
                if last.font_id == font_id {
                    last.glyphs.extend(glyphs);
                    last.width_px += width;
                    continue;
                }
            }
            pieces.push(ShapedPiece {
                font_id,
                glyphs,
                width_px: width,
            });
        }
    }

    fn shape_chunk(
        &self,
        font_id: usize,
        chunk: &str,
        size_px: f32,
        rtl: bool,
    ) -> Option<Vec<ShapedGlyph>> {
        let font = self.fonts.get(font_id)?;
        let upem = f32::from(font.units_per_em.max(1));
        let face = rustybuzz::Face::from_slice(&font.data, font.face_index)?;
        let mut buffer = rustybuzz::UnicodeBuffer::new();
        buffer.push_str(chunk);
        buffer.set_direction(if rtl {
            rustybuzz::Direction::RightToLeft
        } else {
            rustybuzz::Direction::LeftToRight
        });
        let shaped = rustybuzz::shape(&face, &[], buffer);
        let infos = shaped.glyph_infos();
        let positions = shaped.glyph_positions();

        let mut boundaries: Vec<usize> = infos.iter().map(|info| info.cluster as usize).collect();
        boundaries.sort_unstable();
        boundaries.dedup();
        boundaries.push(chunk.len());

        let mut glyphs = Vec::with_capacity(infos.len());
        for (info, position) in infos.iter().zip(positions.iter()) {
            let cluster = info.cluster as usize;
            let end = boundaries
                .iter()
                .copied()
                .find(|boundary| *boundary > cluster)
                .unwrap_or(chunk.len());
            let cluster_text = chunk.get(cluster..end).unwrap_or("").to_string();
            let first = cluster_text.chars().next().unwrap_or('\u{FFFD}');
            let mut advance_px = position.x_advance as f32 / upem * size_px;
            if advance_px < 0.0 {
                advance_px = -advance_px;
            }
            glyphs.push(ShapedGlyph {
                ch: first,
                text: cluster_text,
                gid: info.glyph_id as u16,
                advance_px,
            });
        }
        Some(glyphs)
    }

    fn shape_chunk_fallback(&self, font_id: usize, chunk: &str, size_px: f32) -> Vec<ShapedGlyph> {
        let font = &self.fonts[font_id];
        let mut glyphs = Vec::new();
        for ch in chunk.chars() {
            let gid = font.glyph_index(ch).unwrap_or(0);
            let advance_px = if gid == 0 {
                size_px * 0.5
            } else {
                font.advance_px(gid, size_px)
            };
            glyphs.push(ShapedGlyph {
                ch,
                text: ch.to_string(),
                gid,
                advance_px,
            });
        }
        glyphs
    }

    /// Measure the width of `text` in CSS pixels (matches [`Self::shape_text`]).
    pub fn measure_text(&mut self, primary: usize, text: &str, size_px: f32) -> f32 {
        self.shape_text(primary, text, size_px)
            .iter()
            .map(|piece| piece.width_px)
            .sum()
    }

    pub fn ascent_px(&self, font_id: usize, size_px: f32) -> f32 {
        self.fonts
            .get(font_id)
            .map(|font| font.ascent_px(size_px))
            .unwrap_or(size_px * 0.8)
    }

    pub fn descent_px(&self, font_id: usize, size_px: f32) -> f32 {
        self.fonts
            .get(font_id)
            .map(|font| font.descent_px(size_px))
            .unwrap_or(size_px * 0.2)
    }

    pub fn font(&self, font_id: usize) -> Option<&LoadedFont> {
        self.fonts.get(font_id)
    }

    pub fn fonts(&self) -> &[LoadedFont] {
        &self.fonts
    }

    pub fn advance_1000(&self, font_id: usize, gid: u16) -> f32 {
        self.fonts
            .get(font_id)
            .map(|font| font.advance_1000(gid))
            .unwrap_or(500.0)
    }
}

fn face_family_name(face: &Face<'_>) -> Option<String> {
    let mut fallback = None;
    for name in face.names() {
        if name.name_id == ttf_parser::name_id::TYPOGRAPHIC_FAMILY {
            if let Some(value) = name.to_string() {
                return Some(value);
            }
        }
        if name.name_id == ttf_parser::name_id::FAMILY && fallback.is_none() {
            fallback = name.to_string();
        }
    }
    fallback
}

/// Normalize a CSS family name (lowercase, strip quotes, map CJK aliases).
pub fn normalize_family(name: &str) -> String {
    let cleaned = name
        .trim()
        .trim_matches(|c| c == '"' || c == '\'')
        .to_ascii_lowercase();
    match cleaned.as_str() {
        "微软雅黑" => "microsoft yahei".to_string(),
        "宋体" | "新宋体" => "simsun".to_string(),
        "黑体" => "simhei".to_string(),
        "等线" => "dengxian".to_string(),
        "楷体" => "kaiti".to_string(),
        "仿宋" => "fangsong".to_string(),
        "新宋体-简" => "songti sc".to_string(),
        other => other.to_string(),
    }
}

/// Expand generic families and aliases into concrete candidate family names.
fn expand_family(name: &str) -> Vec<String> {
    let normalized = normalize_family(name);
    let generic: &[&str] = match normalized.as_str() {
        "sans-serif" | "system-ui" | "-apple-system" | "ui-sans-serif" => &[
            "microsoft yahei",
            "pingfang sc",
            "noto sans cjk sc",
            "simhei",
            "arial",
            "dejavu sans",
            "liberation sans",
        ],
        "serif" | "ui-serif" => &[
            "simsun",
            "songti sc",
            "noto serif cjk sc",
            "times new roman",
            "dejavu serif",
            "liberation serif",
        ],
        "monospace" | "ui-monospace" => &[
            "consolas",
            "courier new",
            "dejavu sans mono",
            "liberation mono",
            "menlo",
        ],
        "cursive" => &["kaiti", "songti sc"],
        "fantasy" => &["simhei"],
        _ => {
            let mut result = vec![normalized];
            // Also offer English fallbacks for CJK font names.
            result.push("microsoft yahei".to_string());
            return result;
        }
    };
    generic.iter().map(|s| s.to_string()).collect()
}
