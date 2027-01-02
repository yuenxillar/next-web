use std::collections::{BTreeMap, BTreeSet, HashMap};

use lopdf::content::{Content, Operation};
use lopdf::{Dictionary, Document, Object, ObjectId, Stream, StringFormat, dictionary};

use crate::{
    PdfResult,
    core::xobject::add_rgb_image,
    error::pdf_error::PdfError,
    html::{
        color::Color,
        fonts::{FontStore, LoadedFont},
        image_store::ImageStore,
        layout::{DrawItem, LayoutOutput, TextDraw, VectorCmd, VectorShape},
        style::{BorderStyle, Gradient, GradientKind},
        ttf,
    },
};

const PX_TO_PT: f32 = 72.0 / 96.0;

#[derive(Default)]
struct UsedFont {
    used_glyphs: BTreeSet<u16>,
    gid_to_text: HashMap<u16, String>,
    char_to_gid: BTreeMap<char, u16>,
}

struct EmbeddedFont {
    resource_name: String,
    object_id: ObjectId,
    old_to_new: HashMap<u16, u16>,
}

/// Convert a laid out document into a PDF `Document`.
pub fn build_pdf(
    layout: &LayoutOutput,
    fonts: &FontStore,
    images: &ImageStore,
    page_width_pt: f32,
    page_height_pt: f32,
    title: Option<&str>,
) -> PdfResult<Document> {
    // 1. Collect glyph and image usage.
    let mut used_fonts: HashMap<usize, UsedFont> = HashMap::new();
    let mut used_images: BTreeSet<usize> = BTreeSet::new();

    for page in &layout.pages {
        for item in page.backgrounds.iter().chain(page.items.iter()) {
            collect_item_usage(item, &mut used_fonts, &mut used_images);
        }
    }

    let mut doc = Document::with_version("1.7");
    let pages_id = doc.new_object_id();

    // 2. Embed images.
    let mut image_objects: HashMap<usize, (String, ObjectId)> = HashMap::new();
    for (index, image_id) in used_images.iter().enumerate() {
        let Some(image) = images.get(*image_id) else {
            continue;
        };
        let (rgb, alpha) = image.to_rgb_and_alpha();
        let object_id = match &image.jpeg {
            Some(jpeg)
                if matches!(jpeg.components, 1 | 3)
                    && jpeg.bits_per_component == 8 =>
            {
                match crate::core::xobject::add_jpeg_image(
                    &mut doc,
                    image.width,
                    image.height,
                    jpeg.components,
                    &jpeg.bytes,
                ) {
                    Some(id) => id,
                    None => add_rgb_image(&mut doc, image.width, image.height, &rgb, alpha.as_deref()),
                }
            }
            _ => add_rgb_image(&mut doc, image.width, image.height, &rgb, alpha.as_deref()),
        };
        image_objects.insert(*image_id, (format!("Im{}", index + 1), object_id));
    }

    // 3. Embed fonts.
    let mut embedded: HashMap<usize, EmbeddedFont> = HashMap::new();
    let sorted_fonts: BTreeMap<usize, &UsedFont> = used_fonts.iter().map(|(id, used)| (*id, used)).collect();
    for (font_id, used) in sorted_fonts {
        let Some(font) = fonts.font(font_id) else {
            continue;
        };
        let (object_id, old_to_new) =
            embed_font(&mut doc, fonts, font_id, font, used, embedded.len() + 1)?;
        embedded.insert(
            font_id,
            EmbeddedFont {
                resource_name: format!("F{}", embedded.len() + 1),
                object_id,
                old_to_new,
            },
        );
    }

    // 4. Build page content streams.
    let mut page_ids: Vec<ObjectId> = Vec::with_capacity(layout.pages.len());
    for page in &layout.pages {
        let (operations, shadings, extgstates) = {
            let mut ctx = EmitContext::new(&mut doc, page_height_pt, &embedded, &image_objects);
            for item in page.backgrounds.iter().chain(page.items.iter()) {
                emit_item(&mut ctx, item);
            }
            (ctx.operations, ctx.shadings, ctx.extgstates)
        };
        let content_bytes = Content { operations }.encode()?;
        let content_id = doc.add_object(Stream::new(Dictionary::new(), content_bytes));

        let mut font_dict = Dictionary::new();
        for font in embedded.values() {
            font_dict.set(font.resource_name.clone(), Object::Reference(font.object_id));
        }
        let mut xobject_dict = Dictionary::new();
        for (name, object_id) in image_objects.values() {
            xobject_dict.set(name.clone(), Object::Reference(*object_id));
        }
        let mut resources = Dictionary::new();
        if !font_dict.is_empty() {
            resources.set("Font", font_dict);
        }
        if !xobject_dict.is_empty() {
            resources.set("XObject", xobject_dict);
        }
        if !shadings.is_empty() {
            resources.set("Shading", shadings);
        }
        if !extgstates.is_empty() {
            resources.set("ExtGState", extgstates);
        }

        let page_dict = dictionary! {
            "Type" => "Page",
            "Parent" => pages_id,
            "MediaBox" => vec![0.into(), 0.into(), page_width_pt.into(), page_height_pt.into()],
            "Contents" => content_id,
            "Resources" => resources,
        };
        page_ids.push(doc.add_object(page_dict));
    }

    if page_ids.is_empty() {
        let page_dict = dictionary! {
            "Type" => "Page",
            "Parent" => pages_id,
            "MediaBox" => vec![0.into(), 0.into(), page_width_pt.into(), page_height_pt.into()],
        };
        page_ids.push(doc.add_object(page_dict));
    }

    let count = page_ids.len() as i64;
    let pages_dict = dictionary! {
        "Type" => "Pages",
        "Kids" => page_ids.iter().copied().map(Object::Reference).collect::<Vec<_>>(),
        "Count" => count,
    };
    doc.objects.insert(pages_id, Object::Dictionary(pages_dict));

    let catalog_id = doc.add_object(dictionary! {
        "Type" => "Catalog",
        "Pages" => pages_id,
    });
    doc.trailer.set("Root", catalog_id);

    add_link_annotations(&mut doc, &page_ids, layout, page_height_pt);
    add_outlines(&mut doc, &page_ids, layout, page_height_pt);

    if let Some(title) = title {
        let info_id = doc.add_object(dictionary! {
            "Title" => Object::string_literal(title),
            "Producer" => Object::string_literal("next-web-document-pdf"),
            "Creator" => Object::string_literal("next-web-document-pdf HTML renderer"),
        });
        doc.trailer.set("Info", info_id);
    }

    doc.compress();
    Ok(doc)
}

fn collect_text_usage(text: &TextDraw, used_fonts: &mut HashMap<usize, UsedFont>) {
    for piece in &text.pieces {
        let entry = used_fonts.entry(piece.font_id).or_default();
        for glyph in &piece.glyphs {
            if glyph.gid == 0 {
                continue;
            }
            entry.used_glyphs.insert(glyph.gid);
            entry
                .gid_to_text
                .entry(glyph.gid)
                .or_insert_with(|| glyph.text.clone());
            for ch in glyph.text.chars() {
                entry.char_to_gid.entry(ch).or_insert(glyph.gid);
            }
        }
    }
}

/// Embed a font face: subset TrueType outlines, or embed OpenType/CFF as FontFile3/OpenType.
fn embed_font(
    doc: &mut Document,
    fonts: &FontStore,
    font_id: usize,
    font: &LoadedFont,
    used: &UsedFont,
    index: usize,
) -> PdfResult<(ObjectId, HashMap<u16, u16>)> {
    if ttf::is_cff_font(&font.data, font.face_index) {
        let face_bytes = ttf::extract_face(&font.data, font.face_index)?;
        let object_id = build_cff_font(doc, fonts, font_id, font, used, &face_bytes, index)?;
        let mut mapping = HashMap::new();
        for gid in &used.used_glyphs {
            mapping.insert(*gid, *gid);
        }
        return Ok((object_id, mapping));
    }
    let face_bytes = ttf::extract_face(&font.data, font.face_index)?;
    let subset = ttf::subset_ttf(&face_bytes, &used.used_glyphs, &used.char_to_gid)?;
    let object_id = build_type0_font(doc, fonts, font_id, font, used, &subset, index)?;
    Ok((object_id, subset.old_to_new))
}

/// Embed a CFF-flavoured OpenType font as CIDFontType0 + FontFile3/OpenType (full face).
fn build_cff_font(
    doc: &mut Document,
    fonts: &FontStore,
    font_id: usize,
    font: &LoadedFont,
    used: &UsedFont,
    face_bytes: &[u8],
    index: usize,
) -> PdfResult<ObjectId> {
    let upem = f32::from(font.units_per_em.max(1));
    let scale = 1000.0 / upem;
    let bbox = [
        (font.bbox[0] as f32 * scale).round() as i64,
        (font.bbox[1] as f32 * scale).round() as i64,
        (font.bbox[2] as f32 * scale).round() as i64,
        (font.bbox[3] as f32 * scale).round() as i64,
    ];
    let ascent = (f32::from(font.ascender) * scale).round() as i64;
    let descent = (f32::from(font.descender) * scale).round() as i64;
    let cap_height = (ascent as f32 * 0.7).round() as i64;
    let italic_angle = font.italic_angle;
    let family = font.postscript_name();
    let tag = subset_tag(&family, index);
    let base_font = format!("{tag}+{family}");

    let mut file_dict = Dictionary::new();
    file_dict.set("Subtype", Object::Name(b"OpenType".to_vec()));
    let file_id = doc.add_object(Stream::new(file_dict, face_bytes.to_vec()));

    let mut flags = 32i64;
    if italic_angle.abs() > 0.1 {
        flags |= 64;
    }
    let descriptor = dictionary! {
        "Type" => "FontDescriptor",
        "FontName" => Object::Name(base_font.as_bytes().to_vec()),
        "Flags" => flags,
        "FontBBox" => vec![
            Object::Integer(bbox[0]),
            Object::Integer(bbox[1]),
            Object::Integer(bbox[2]),
            Object::Integer(bbox[3]),
        ],
        "ItalicAngle" => italic_angle,
        "Ascent" => ascent,
        "Descent" => descent,
        "CapHeight" => cap_height,
        "StemV" => 80,
        "FontFile3" => file_id,
    };
    let descriptor_id = doc.add_object(descriptor);

    let mut widths: BTreeMap<u16, i64> = BTreeMap::new();
    for gid in &used.used_glyphs {
        widths.insert(*gid, fonts.advance_1000(font_id, *gid).round() as i64);
    }
    let w_array = build_widths_array(&widths);

    let cid_font = dictionary! {
        "Type" => "Font",
        "Subtype" => "CIDFontType0",
        "BaseFont" => Object::Name(base_font.as_bytes().to_vec()),
        "CIDSystemInfo" => dictionary! {
            "Registry" => Object::string_literal("Adobe"),
            "Ordering" => Object::string_literal("Identity"),
            "Supplement" => 0,
        },
        "FontDescriptor" => descriptor_id,
        "DW" => 1000,
        "W" => Object::Array(w_array),
    };
    let cid_font_id = doc.add_object(cid_font);

    let identity: HashMap<u16, u16> = used.used_glyphs.iter().map(|gid| (*gid, *gid)).collect();
    let cmap = build_to_unicode(&used.gid_to_text, &identity);
    let to_unicode_id = doc.add_object(Stream::new(Dictionary::new(), cmap));

    let type0 = dictionary! {
        "Type" => "Font",
        "Subtype" => "Type0",
        "BaseFont" => Object::Name(base_font.as_bytes().to_vec()),
        "Encoding" => Object::Name(b"Identity-H".to_vec()),
        "DescendantFonts" => vec![Object::Reference(cid_font_id)],
        "ToUnicode" => to_unicode_id,
    };
    Ok(doc.add_object(type0))
}

fn build_type0_font(
    doc: &mut Document,
    fonts: &FontStore,
    font_id: usize,
    font: &LoadedFont,
    used: &UsedFont,
    subset: &ttf::SubsetFont,
    index: usize,
) -> PdfResult<ObjectId> {
    let upem = f32::from(font.units_per_em.max(1));
    let scale = 1000.0 / upem;
    let bbox = [
        (font.bbox[0] as f32 * scale).round() as i64,
        (font.bbox[1] as f32 * scale).round() as i64,
        (font.bbox[2] as f32 * scale).round() as i64,
        (font.bbox[3] as f32 * scale).round() as i64,
    ];
    let ascent = (f32::from(font.ascender) * scale).round() as i64;
    let descent = (f32::from(font.descender) * scale).round() as i64;
    let cap_height = (ascent as f32 * 0.7).round() as i64;
    let italic_angle = font.italic_angle;
    let family = font.postscript_name();
    let tag = subset_tag(&family, index);
    let base_font = format!("{tag}+{family}");

    // FontFile2
    let mut file_dict = Dictionary::new();
    file_dict.set("Length1", subset.data.len() as i64);
    let file_id = doc.add_object(Stream::new(file_dict, subset.data.clone()));

    // FontDescriptor
    let mut flags = 32i64; // non-symbolic
    if italic_angle.abs() > 0.1 {
        flags |= 64;
    }
    let descriptor = dictionary! {
        "Type" => "FontDescriptor",
        "FontName" => Object::Name(base_font.as_bytes().to_vec()),
        "Flags" => flags,
        "FontBBox" => vec![
            Object::Integer(bbox[0]),
            Object::Integer(bbox[1]),
            Object::Integer(bbox[2]),
            Object::Integer(bbox[3]),
        ],
        "ItalicAngle" => italic_angle,
        "Ascent" => ascent,
        "Descent" => descent,
        "CapHeight" => cap_height,
        "StemV" => 80,
        "FontFile2" => file_id,
    };
    let descriptor_id = doc.add_object(descriptor);

    // W array: widths for every glyph in the subset, keyed by new glyph id.
    let mut widths: BTreeMap<u16, i64> = BTreeMap::new();
    for old_gid in &used.used_glyphs {
        if let Some(&new_gid) = subset.old_to_new.get(old_gid) {
            let width = fonts.advance_1000(font_id, *old_gid).round() as i64;
            widths.insert(new_gid, width);
        }
    }
    let w_array = build_widths_array(&widths);

    let cid_font = dictionary! {
        "Type" => "Font",
        "Subtype" => "CIDFontType2",
        "BaseFont" => Object::Name(base_font.as_bytes().to_vec()),
        "CIDSystemInfo" => dictionary! {
            "Registry" => Object::string_literal("Adobe"),
            "Ordering" => Object::string_literal("Identity"),
            "Supplement" => 0,
        },
        "FontDescriptor" => descriptor_id,
        "DW" => 1000,
        "W" => Object::Array(w_array),
        "CIDToGIDMap" => Object::Name(b"Identity".to_vec()),
    };
    let cid_font_id = doc.add_object(cid_font);

    // ToUnicode CMap
    let cmap = build_to_unicode(&used.gid_to_text, &subset.old_to_new);
    let to_unicode_id = doc.add_object(Stream::new(Dictionary::new(), cmap));

    let type0 = dictionary! {
        "Type" => "Font",
        "Subtype" => "Type0",
        "BaseFont" => Object::Name(base_font.as_bytes().to_vec()),
        "Encoding" => Object::Name(b"Identity-H".to_vec()),
        "DescendantFonts" => vec![Object::Reference(cid_font_id)],
        "ToUnicode" => to_unicode_id,
    };
    Ok(doc.add_object(type0))
}

fn build_widths_array(widths: &BTreeMap<u16, i64>) -> Vec<Object> {
    let mut result = Vec::new();
    let mut iter = widths.iter().peekable();
    while let Some((start_ref, _)) = iter.peek() {
        let start = **start_ref;
        let mut run: Vec<i64> = Vec::new();
        let mut current = start;
        while let Some((gid_ref, width_ref)) = iter.peek() {
            let gid = **gid_ref;
            let width = **width_ref;
            if gid == current && run.len() < 256 {
                run.push(width);
                iter.next();
                current = current.saturating_add(1);
            } else {
                break;
            }
        }
        if run.is_empty() {
            iter.next();
            continue;
        }
        result.push(Object::Integer(i64::from(start)));
        result.push(Object::Array(
            run.into_iter().map(Object::Integer).collect(),
        ));
    }
    result
}

fn subset_tag(family: &str, index: usize) -> String {
    let mut hash: u32 = 2_166_136_261u32.wrapping_add(index as u32);
    for byte in family.bytes() {
        hash ^= u32::from(byte);
        hash = hash.wrapping_mul(16_777_619);
    }
    let mut tag = String::with_capacity(6);
    for slot in 0..6 {
        let value = (hash / 26u32.pow(slot)) % 26;
        tag.push(char::from_u32(u32::from(b'A') + value).unwrap_or('A'));
    }
    tag
}

fn encode_utf16_be_hex(text: &str) -> String {
    let mut hex = String::with_capacity(text.len() * 4);
    for unit in text.encode_utf16() {
        hex.push_str(&format!("{unit:04X}"));
    }
    hex
}

fn build_to_unicode(
    gid_to_text: &HashMap<u16, String>,
    old_to_new: &HashMap<u16, u16>,
) -> Vec<u8> {
    let mut entries: BTreeMap<u16, String> = BTreeMap::new();
    for (old_gid, text) in gid_to_text {
        if let Some(&new_gid) = old_to_new.get(old_gid) {
            entries.entry(new_gid).or_insert_with(|| text.clone());
        }
    }
    let mut cmap = String::from(
        "/CIDInit /ProcSet findresource begin\n\
         12 dict begin\n\
         begincmap\n\
         /CIDSystemInfo << /Registry (Adobe) /Ordering (UCS) /Supplement 0 >> def\n\
         /CMapName /Adobe-Identity-UCS def\n\
         /CMapType 2 def\n\
         1 begincodespacerange\n<0000> <FFFF>\nendcodespacerange\n",
    );
    let items: Vec<(u16, String)> = entries.into_iter().collect();
    for chunk in items.chunks(100) {
        cmap.push_str(&format!("{} beginbfchar\n", chunk.len()));
        for (gid, text) in chunk {
            cmap.push_str(&format!("<{:04X}> <{}>\n", gid, encode_utf16_be_hex(text)));
        }
        cmap.push_str("endbfchar\n");
    }
    cmap.push_str(
        "endcmap\n\
         CMapName currentdict /CMap defineresource pop\n\
         end\n\
         end\n",
    );
    cmap.into_bytes()
}

fn collect_item_usage(
    item: &DrawItem,
    used_fonts: &mut HashMap<usize, UsedFont>,
    used_images: &mut BTreeSet<usize>,
) {
    match item {
        DrawItem::Text(text) => collect_text_usage(text, used_fonts),
        DrawItem::Image { image_id, .. } | DrawItem::ClippedImage { image_id, .. } => {
            used_images.insert(*image_id);
        }
        DrawItem::Group { items, .. } => {
            for child in items {
                collect_item_usage(child, used_fonts, used_images);
            }
        }
        _ => {}
    }
}

struct EmitContext<'a> {
    doc: &'a mut Document,
    page_height_pt: f32,
    fonts: &'a HashMap<usize, EmbeddedFont>,
    images: &'a HashMap<usize, (String, ObjectId)>,
    operations: Vec<Operation>,
    shadings: Dictionary,
    extgstates: Dictionary,
    shading_count: usize,
    gs_count: usize,
    alpha_cache: BTreeMap<u8, String>,
}

impl<'a> EmitContext<'a> {
    fn new(
        doc: &'a mut Document,
        page_height_pt: f32,
        fonts: &'a HashMap<usize, EmbeddedFont>,
        images: &'a HashMap<usize, (String, ObjectId)>,
    ) -> Self {
        Self {
            doc,
            page_height_pt,
            fonts,
            images,
            operations: Vec::new(),
            shadings: Dictionary::new(),
            extgstates: Dictionary::new(),
            shading_count: 0,
            gs_count: 0,
            alpha_cache: BTreeMap::new(),
        }
    }

    fn op(&mut self, operation: Operation) {
        self.operations.push(operation);
    }

    fn alpha_state(&mut self, alpha: u8) -> String {
        if let Some(name) = self.alpha_cache.get(&alpha) {
            return name.clone();
        }
        self.gs_count += 1;
        let name = format!("GS{}", self.gs_count);
        let value = (f32::from(alpha) / 255.0).clamp(0.0, 1.0);
        let dict = dictionary! {
            "Type" => "ExtGState",
            "ca" => value,
            "CA" => value,
        };
        let id = self.doc.add_object(dict);
        self.extgstates.set(name.clone(), Object::Reference(id));
        self.alpha_cache.insert(alpha, name.clone());
        name
    }

    fn register_shading(&mut self, dict: Dictionary) -> String {
        self.shading_count += 1;
        let name = format!("Sh{}", self.shading_count);
        let id = self.doc.add_object(dict);
        self.shadings.set(name.clone(), Object::Reference(id));
        name
    }
}

fn push_dash(operations: &mut Vec<Operation>, width_pt: f32, style: BorderStyle) {
    match style {
        BorderStyle::Dashed => operations.push(Operation::new(
            "d",
            vec![
                Object::Array(vec![(width_pt * 3.0).into(), (width_pt * 2.0).into()]),
                0.into(),
            ],
        )),
        BorderStyle::Dotted => operations.push(Operation::new(
            "d",
            vec![Object::Array(vec![0.into(), (width_pt * 2.0).into()]), 0.into()],
        )),
        _ => operations.push(Operation::new(
            "d",
            vec![Object::Array(Vec::new()), 0.into()],
        )),
    }
}

fn push_cubic(
    operations: &mut Vec<Operation>,
    x1: f32,
    y1: f32,
    x2: f32,
    y2: f32,
    x: f32,
    y: f32,
) {
    operations.push(Operation::new(
        "c",
        vec![x1.into(), y1.into(), x2.into(), y2.into(), x.into(), y.into()],
    ));
}

/// Append a rounded rectangle subpath (PDF coordinates, counter-clockwise corners).
fn rounded_rect_path(
    operations: &mut Vec<Operation>,
    page_height_pt: f32,
    x: f32,
    y: f32,
    width: f32,
    height: f32,
    radius: [f32; 4],
) {
    let left = x * PX_TO_PT;
    let right = (x + width) * PX_TO_PT;
    let bottom = page_height_pt - (y + height) * PX_TO_PT;
    let top = page_height_pt - y * PX_TO_PT;
    let w = (right - left).max(0.0);
    let h = (top - bottom).max(0.0);
    let mut r = [
        radius[0].max(0.0) * PX_TO_PT,
        radius[1].max(0.0) * PX_TO_PT,
        radius[2].max(0.0) * PX_TO_PT,
        radius[3].max(0.0) * PX_TO_PT,
    ];
    let mut scale = 1.0f32;
    let pairs = [
        (r[0] + r[1], w),
        (r[3] + r[2], w),
        (r[0] + r[3], h),
        (r[1] + r[2], h),
    ];
    for (sum, limit) in pairs {
        if sum > limit && sum > 0.0 && limit > 0.0 {
            scale = scale.min(limit / sum);
        }
    }
    if scale < 1.0 {
        for value in &mut r {
            *value *= scale;
        }
    }
    let [tl, tr, br, bl] = r;
    const K: f32 = 0.552_284_75;

    operations.push(Operation::new("m", vec![(left + tl).into(), top.into()]));
    operations.push(Operation::new("l", vec![(right - tr).into(), top.into()]));
    if tr > 0.0 {
        push_cubic(
            operations,
            right - tr + K * tr,
            top,
            right,
            top - tr + K * tr,
            right,
            top - tr,
        );
    }
    operations.push(Operation::new("l", vec![right.into(), (bottom + br).into()]));
    if br > 0.0 {
        push_cubic(
            operations,
            right,
            bottom + br - K * br,
            right - br + K * br,
            bottom,
            right - br,
            bottom,
        );
    }
    operations.push(Operation::new("l", vec![(left + bl).into(), bottom.into()]));
    if bl > 0.0 {
        push_cubic(
            operations,
            left + bl - K * bl,
            bottom,
            left,
            bottom + bl - K * bl,
            left,
            bottom + bl,
        );
    }
    operations.push(Operation::new("l", vec![left.into(), (top - tl).into()]));
    if tl > 0.0 {
        push_cubic(
            operations,
            left,
            top - tl + K * tl,
            left + tl - K * tl,
            top,
            left + tl,
            top,
        );
    }
    operations.push(Operation::new("h", vec![]));
}

fn rgb_array(color: Color) -> Vec<Object> {
    let (r, g, b) = color.to_f32();
    vec![r.into(), g.into(), b.into()]
}

fn build_gradient_shading(
    ctx: &mut EmitContext<'_>,
    x: f32,
    y: f32,
    width: f32,
    height: f32,
    gradient: &Gradient,
) -> Option<String> {
    let stops = gradient.normalized_stops();
    if stops.len() < 2 {
        return None;
    }
    let mut filtered: Vec<(f32, Color)> = Vec::new();
    for (position, color) in stops {
        let position = position.clamp(0.0, 1.0);
        if let Some(last) = filtered.last_mut() {
            if (position - last.0).abs() < 1e-4 {
                last.1 = color;
                continue;
            }
            if position < last.0 {
                continue;
            }
        }
        filtered.push((position, color));
    }
    if filtered.len() < 2 {
        return None;
    }
    if filtered[0].0 > 1e-4 {
        let color = filtered[0].1;
        filtered.insert(0, (0.0, color));
    }
    if filtered.last().map(|last| last.0).unwrap_or(0.0) < 1.0 - 1e-4 {
        let color = filtered.last().map(|last| last.1).unwrap_or(Color::WHITE);
        filtered.push((1.0, color));
    }

    let mut functions: Vec<Object> = Vec::new();
    for pair in filtered.windows(2) {
        let mut function = Dictionary::new();
        function.set("FunctionType", Object::Integer(2));
        function.set("Domain", Object::Array(vec![0.into(), 1.into()]));
        function.set("C0", Object::Array(rgb_array(pair[0].1)));
        function.set("C1", Object::Array(rgb_array(pair[1].1)));
        function.set("N", Object::Integer(1));
        let id = ctx.doc.add_object(function);
        functions.push(Object::Reference(id));
    }
    let mut bounds: Vec<Object> = Vec::new();
    for stop in filtered.iter().skip(1).take(filtered.len().saturating_sub(2)) {
        bounds.push(stop.0.into());
    }
    let mut encode: Vec<Object> = Vec::new();
    for _ in 0..functions.len() {
        encode.push(0.into());
        encode.push(1.into());
    }
    let mut stitching = Dictionary::new();
    stitching.set("FunctionType", Object::Integer(3));
    stitching.set("Domain", Object::Array(vec![0.into(), 1.into()]));
    stitching.set("Functions", Object::Array(functions));
    stitching.set("Bounds", Object::Array(bounds));
    stitching.set("Encode", Object::Array(encode));
    let function_id = ctx.doc.add_object(stitching);

    let page_height = ctx.page_height_pt;
    let (shading_type, coords): (i64, Vec<Object>) = match &gradient.kind {
        GradientKind::Linear { angle_deg } => {
            let radians = angle_deg.to_radians();
            let (sin, cos) = radians.sin_cos();
            let dx = sin;
            let dy = -cos;
            let length = width * dx.abs() + height * dy.abs();
            let cx = x + width * 0.5;
            let cy = y + height * 0.5;
            let sx = cx - dx * length * 0.5;
            let sy = cy - dy * length * 0.5;
            let ex = cx + dx * length * 0.5;
            let ey = cy + dy * length * 0.5;
            let x0 = sx * PX_TO_PT;
            let y0 = page_height - sy * PX_TO_PT;
            let x1 = ex * PX_TO_PT;
            let y1 = page_height - ey * PX_TO_PT;
            (2, vec![x0.into(), y0.into(), x1.into(), y1.into()])
        }
        GradientKind::Radial { center } => {
            let cx = x + width * center[0] / 100.0;
            let cy = y + height * center[1] / 100.0;
            let corners = [
                (x, y),
                (x + width, y),
                (x, y + height),
                (x + width, y + height),
            ];
            let radius = corners
                .iter()
                .map(|(px, py)| ((px - cx).powi(2) + (py - cy).powi(2)).sqrt())
                .fold(0.0f32, f32::max);
            let cx_pt = cx * PX_TO_PT;
            let cy_pt = page_height - cy * PX_TO_PT;
            let radius_pt = (radius * PX_TO_PT).max(0.1);
            (
                3,
                vec![
                    cx_pt.into(),
                    cy_pt.into(),
                    0.into(),
                    cx_pt.into(),
                    cy_pt.into(),
                    radius_pt.into(),
                ],
            )
        }
    };
    let mut dict = Dictionary::new();
    dict.set("ShadingType", Object::Integer(shading_type));
    dict.set("ColorSpace", Object::Name(b"DeviceRGB".to_vec()));
    dict.set("Coords", Object::Array(coords));
    dict.set("Function", Object::Reference(function_id));
    dict.set(
        "Extend",
        Object::Array(vec![Object::Boolean(true), Object::Boolean(true)]),
    );
    Some(ctx.register_shading(dict))
}

fn emit_vector_path(
    operations: &mut Vec<Operation>,
    shape: &VectorShape,
    x: f32,
    y: f32,
    page_height_pt: f32,
) {
    for command in &shape.path {
        match *command {
            VectorCmd::MoveTo(px, py) => operations.push(Operation::new(
                "m",
                vec![
                    ((x + px) * PX_TO_PT).into(),
                    (page_height_pt - (y + py) * PX_TO_PT).into(),
                ],
            )),
            VectorCmd::LineTo(px, py) => operations.push(Operation::new(
                "l",
                vec![
                    ((x + px) * PX_TO_PT).into(),
                    (page_height_pt - (y + py) * PX_TO_PT).into(),
                ],
            )),
            VectorCmd::CubicTo(x1, y1, x2, y2, px, py) => operations.push(Operation::new(
                "c",
                vec![
                    ((x + x1) * PX_TO_PT).into(),
                    (page_height_pt - (y + y1) * PX_TO_PT).into(),
                    ((x + x2) * PX_TO_PT).into(),
                    (page_height_pt - (y + y2) * PX_TO_PT).into(),
                    ((x + px) * PX_TO_PT).into(),
                    (page_height_pt - (y + py) * PX_TO_PT).into(),
                ],
            )),
            VectorCmd::Close => operations.push(Operation::new("h", vec![])),
        }
    }
}

fn emit_item(ctx: &mut EmitContext<'_>, item: &DrawItem) {
    match item {
        DrawItem::Rect {
            x,
            y,
            width,
            height,
            color,
        } => {
            if color.is_transparent() || *width <= 0.0 || *height <= 0.0 {
                return;
            }
            let alpha = color.a < 255;
            if alpha {
                ctx.op(Operation::new("q", vec![]));
                let name = ctx.alpha_state(color.a);
                ctx.op(Operation::new("gs", vec![Object::Name(name.into_bytes())]));
            }
            push_fill_color(&mut ctx.operations, *color);
            let x_pt = x * PX_TO_PT;
            let y_pt = ctx.page_height_pt - (*y + *height) * PX_TO_PT;
            ctx.op(Operation::new(
                "re",
                vec![
                    x_pt.into(),
                    y_pt.into(),
                    (*width * PX_TO_PT).into(),
                    (*height * PX_TO_PT).into(),
                ],
            ));
            ctx.op(Operation::new("f", vec![]));
            if alpha {
                ctx.op(Operation::new("Q", vec![]));
            }
        }
        DrawItem::RoundedRect {
            x,
            y,
            width,
            height,
            radius,
            color,
        } => {
            if color.is_transparent() || *width <= 0.0 || *height <= 0.0 {
                return;
            }
            let alpha = color.a < 255;
            if alpha {
                ctx.op(Operation::new("q", vec![]));
                let name = ctx.alpha_state(color.a);
                ctx.op(Operation::new("gs", vec![Object::Name(name.into_bytes())]));
            }
            push_fill_color(&mut ctx.operations, *color);
            rounded_rect_path(
                &mut ctx.operations,
                ctx.page_height_pt,
                *x,
                *y,
                *width,
                *height,
                *radius,
            );
            ctx.op(Operation::new("f", vec![]));
            if alpha {
                ctx.op(Operation::new("Q", vec![]));
            }
        }
        DrawItem::RoundedRectStroke {
            x,
            y,
            width,
            height,
            radius,
            line_width,
            color,
            style,
        } => {
            if color.is_transparent() || *line_width <= 0.0 {
                return;
            }
            let alpha = color.a < 255;
            if alpha {
                ctx.op(Operation::new("q", vec![]));
                let name = ctx.alpha_state(color.a);
                ctx.op(Operation::new("gs", vec![Object::Name(name.into_bytes())]));
            }
            let width_pt = (*line_width * PX_TO_PT).max(0.3);
            push_stroke_color(&mut ctx.operations, *color);
            ctx.op(Operation::new("w", vec![width_pt.into()]));
            push_dash(&mut ctx.operations, width_pt, *style);
            rounded_rect_path(
                &mut ctx.operations,
                ctx.page_height_pt,
                *x,
                *y,
                *width,
                *height,
                *radius,
            );
            ctx.op(Operation::new("S", vec![]));
            push_dash(&mut ctx.operations, width_pt, BorderStyle::Solid);
            if alpha {
                ctx.op(Operation::new("Q", vec![]));
            }
        }
        DrawItem::GradientRect {
            x,
            y,
            width,
            height,
            radius,
            gradient,
        } => {
            if *width <= 0.0 || *height <= 0.0 {
                return;
            }
            let shading = build_gradient_shading(ctx, *x, *y, *width, *height, gradient);
            ctx.op(Operation::new("q", vec![]));
            if radius.iter().any(|r| *r > 0.01) {
                rounded_rect_path(
                    &mut ctx.operations,
                    ctx.page_height_pt,
                    *x,
                    *y,
                    *width,
                    *height,
                    *radius,
                );
            } else {
                let x_pt = x * PX_TO_PT;
                let y_pt = ctx.page_height_pt - (*y + *height) * PX_TO_PT;
                ctx.op(Operation::new(
                    "re",
                    vec![
                        x_pt.into(),
                        y_pt.into(),
                        (*width * PX_TO_PT).into(),
                        (*height * PX_TO_PT).into(),
                    ],
                ));
            }
            ctx.op(Operation::new("W", vec![]));
            ctx.op(Operation::new("n", vec![]));
            match shading {
                Some(name) => {
                    ctx.op(Operation::new("sh", vec![Object::Name(name.into_bytes())]));
                }
                None => {
                    let fallback = gradient
                        .stops
                        .last()
                        .map(|stop| stop.color)
                        .unwrap_or(Color::WHITE);
                    if !fallback.is_transparent() {
                        push_fill_color(&mut ctx.operations, fallback);
                        let x_pt = x * PX_TO_PT;
                        let y_pt = ctx.page_height_pt - (*y + *height) * PX_TO_PT;
                        ctx.op(Operation::new(
                            "re",
                            vec![
                                x_pt.into(),
                                y_pt.into(),
                                (*width * PX_TO_PT).into(),
                                (*height * PX_TO_PT).into(),
                            ],
                        ));
                        ctx.op(Operation::new("f", vec![]));
                    }
                }
            }
            ctx.op(Operation::new("Q", vec![]));
        }
        DrawItem::BorderLine {
            x1,
            y1,
            x2,
            y2,
            width,
            color,
            style,
        } => {
            if color.is_transparent() || *width <= 0.0 {
                return;
            }
            let alpha = color.a < 255;
            if alpha {
                ctx.op(Operation::new("q", vec![]));
                let name = ctx.alpha_state(color.a);
                ctx.op(Operation::new("gs", vec![Object::Name(name.into_bytes())]));
            }
            let width_pt = (*width * PX_TO_PT).max(0.3);
            push_stroke_color(&mut ctx.operations, *color);
            ctx.op(Operation::new("w", vec![width_pt.into()]));
            push_dash(&mut ctx.operations, width_pt, *style);
            ctx.op(Operation::new(
                "m",
                vec![(x1 * PX_TO_PT).into(), (ctx.page_height_pt - y1 * PX_TO_PT).into()],
            ));
            ctx.op(Operation::new(
                "l",
                vec![(x2 * PX_TO_PT).into(), (ctx.page_height_pt - y2 * PX_TO_PT).into()],
            ));
            ctx.op(Operation::new("S", vec![]));
            push_dash(&mut ctx.operations, width_pt, BorderStyle::Solid);
            if alpha {
                ctx.op(Operation::new("Q", vec![]));
            }
        }
        DrawItem::Image {
            x,
            y,
            width,
            height,
            image_id,
        } => {
            let Some((name, _)) = ctx.images.get(image_id) else {
                return;
            };
            let width_pt = width * PX_TO_PT;
            let height_pt = height * PX_TO_PT;
            let x_pt = x * PX_TO_PT;
            let y_pt = ctx.page_height_pt - (*y + *height) * PX_TO_PT;
            ctx.op(Operation::new("q", vec![]));
            ctx.op(Operation::new(
                "cm",
                vec![
                    width_pt.into(),
                    0.into(),
                    0.into(),
                    height_pt.into(),
                    x_pt.into(),
                    y_pt.into(),
                ],
            ));
            ctx.op(Operation::new(
                "Do",
                vec![Object::Name(name.as_bytes().to_vec())],
            ));
            ctx.op(Operation::new("Q", vec![]));
        }
        DrawItem::ClippedImage {
            clip_x,
            clip_y,
            clip_w,
            clip_h,
            x,
            y,
            width,
            height,
            image_id,
        } => {
            let Some((name, _)) = ctx.images.get(image_id) else {
                return;
            };
            let clip_w_pt = clip_w * PX_TO_PT;
            let clip_h_pt = clip_h * PX_TO_PT;
            if clip_w_pt <= 0.0 || clip_h_pt <= 0.0 {
                return;
            }
            let clip_x_pt = clip_x * PX_TO_PT;
            let clip_y_pt = ctx.page_height_pt - (clip_y + clip_h) * PX_TO_PT;
            let width_pt = width * PX_TO_PT;
            let height_pt = height * PX_TO_PT;
            let x_pt = x * PX_TO_PT;
            let y_pt = ctx.page_height_pt - (y + height) * PX_TO_PT;

            ctx.op(Operation::new("q", vec![]));
            ctx.op(Operation::new(
                "re",
                vec![
                    clip_x_pt.into(),
                    clip_y_pt.into(),
                    clip_w_pt.into(),
                    clip_h_pt.into(),
                ],
            ));
            ctx.op(Operation::new("W", vec![]));
            ctx.op(Operation::new("n", vec![]));
            ctx.op(Operation::new("q", vec![]));
            ctx.op(Operation::new(
                "cm",
                vec![
                    width_pt.into(),
                    0.0.into(),
                    0.0.into(),
                    height_pt.into(),
                    x_pt.into(),
                    y_pt.into(),
                ],
            ));
            ctx.op(Operation::new(
                "Do",
                vec![Object::Name(name.as_bytes().to_vec())],
            ));
            ctx.op(Operation::new("Q", vec![]));
            ctx.op(Operation::new("Q", vec![]));
        }
        DrawItem::Vector {
            x,
            y,
            graphic,
            ..
        } => {
            for shape in &graphic.shapes {
                if let Some(fill) = shape.fill {
                    if !fill.is_transparent() {
                        let alpha = fill.a < 255;
                        if alpha {
                            ctx.op(Operation::new("q", vec![]));
                            let name = ctx.alpha_state(fill.a);
                            ctx.op(Operation::new("gs", vec![Object::Name(name.into_bytes())]));
                        }
                        push_fill_color(&mut ctx.operations, fill);
                        emit_vector_path(&mut ctx.operations, shape, *x, *y, ctx.page_height_pt);
                        let operator = if shape.even_odd { "f*" } else { "f" };
                        ctx.op(Operation::new(operator, vec![]));
                        if alpha {
                            ctx.op(Operation::new("Q", vec![]));
                        }
                    }
                }
                if let Some(stroke) = shape.stroke {
                    if !stroke.is_transparent() && shape.stroke_width > 0.0 {
                        let alpha = stroke.a < 255;
                        if alpha {
                            ctx.op(Operation::new("q", vec![]));
                            let name = ctx.alpha_state(stroke.a);
                            ctx.op(Operation::new("gs", vec![Object::Name(name.into_bytes())]));
                        }
                        push_stroke_color(&mut ctx.operations, stroke);
                        let width_pt = (shape.stroke_width * PX_TO_PT).max(0.2);
                        ctx.op(Operation::new("w", vec![width_pt.into()]));
                        push_dash(&mut ctx.operations, width_pt, BorderStyle::Solid);
                        emit_vector_path(&mut ctx.operations, shape, *x, *y, ctx.page_height_pt);
                        ctx.op(Operation::new("S", vec![]));
                        if alpha {
                            ctx.op(Operation::new("Q", vec![]));
                        }
                    }
                }
            }
        }
        DrawItem::Group {
            matrix,
            opacity,
            items,
        } => {
            ctx.op(Operation::new("q", vec![]));
            if *opacity < 0.999 {
                let alpha = ((*opacity).clamp(0.0, 1.0) * 255.0).round() as u8;
                let name = ctx.alpha_state(alpha);
                ctx.op(Operation::new("gs", vec![Object::Name(name.into_bytes())]));
            }
            if let Some(matrix) = matrix {
                let h = ctx.page_height_pt;
                let s = PX_TO_PT;
                let [a, b, c, d, e, f] = *matrix;
                let pdf = [a, b, -c, d, s * e + c * h, h * (1.0 - d) - s * f];
                ctx.op(Operation::new(
                    "cm",
                    vec![
                        pdf[0].into(),
                        pdf[1].into(),
                        pdf[2].into(),
                        pdf[3].into(),
                        pdf[4].into(),
                        pdf[5].into(),
                    ],
                ));
            }
            for child in items {
                emit_item(ctx, child);
            }
            ctx.op(Operation::new("Q", vec![]));
        }
        DrawItem::Text(text) => emit_text(ctx, text),
    }
}

fn emit_text(ctx: &mut EmitContext<'_>, text: &TextDraw) {
    if text.pieces.is_empty() {
        return;
    }
    for shadow in &text.shadows {
        if shadow.color.is_transparent() {
            continue;
        }
        emit_text_pass(ctx, text, shadow.color, shadow.offset_x, shadow.offset_y);
        if shadow.blur > 0.5 {
            let spread = shadow.blur * 0.45;
            let soft_alpha = ((f32::from(shadow.color.a) * 0.35).round().clamp(1.0, 255.0)) as u8;
            let soft = Color::rgba(shadow.color.r, shadow.color.g, shadow.color.b, soft_alpha);
            for (dx, dy) in [(spread, 0.0), (-spread, 0.0), (0.0, spread), (0.0, -spread)] {
                emit_text_pass(
                    ctx,
                    text,
                    soft,
                    shadow.offset_x + dx,
                    shadow.offset_y + dy,
                );
            }
        }
    }
    emit_text_pass(ctx, text, text.color, 0.0, 0.0);
}

fn emit_text_pass(ctx: &mut EmitContext<'_>, text: &TextDraw, color: Color, dx: f32, dy: f32) {
    if text.pieces.is_empty() || color.is_transparent() {
        return;
    }
    let alpha = color.a < 255;
    if alpha {
        ctx.op(Operation::new("q", vec![]));
        let name = ctx.alpha_state(color.a);
        ctx.op(Operation::new("gs", vec![Object::Name(name.into_bytes())]));
    }
    ctx.op(Operation::new("BT", vec![]));
    push_fill_color(&mut ctx.operations, color);

    let size_pt = (text.size_px * PX_TO_PT).max(0.1);
    let baseline_pt = ctx.page_height_pt - (text.baseline + dy) * PX_TO_PT;
    let mut cursor_x_pt = (text.x + dx) * PX_TO_PT;
    let mut current_font: Option<usize> = None;

    for piece in &text.pieces {
        let Some(embedded) = ctx.fonts.get(&piece.font_id) else {
            cursor_x_pt += piece.width_px * PX_TO_PT;
            continue;
        };
        let mut bytes = Vec::with_capacity(piece.glyphs.len() * 2);
        for glyph in &piece.glyphs {
            let gid = embedded
                .old_to_new
                .get(&glyph.gid)
                .copied()
                .unwrap_or(glyph.gid);
            bytes.extend_from_slice(&gid.to_be_bytes());
        }
        if bytes.is_empty() {
            cursor_x_pt += piece.width_px * PX_TO_PT;
            continue;
        }
        if current_font != Some(piece.font_id) {
            ctx.op(Operation::new(
                "Tf",
                vec![
                    Object::Name(embedded.resource_name.as_bytes().to_vec()),
                    size_pt.into(),
                ],
            ));
            current_font = Some(piece.font_id);
        }
        ctx.op(Operation::new(
            "Tm",
            vec![
                1.into(),
                0.into(),
                0.into(),
                1.into(),
                cursor_x_pt.into(),
                baseline_pt.into(),
            ],
        ));
        ctx.op(Operation::new(
            "Tj",
            vec![Object::String(bytes, StringFormat::Hexadecimal)],
        ));
        cursor_x_pt += piece.width_px * PX_TO_PT;
    }

    ctx.op(Operation::new("ET", vec![]));
    if alpha {
        ctx.op(Operation::new("Q", vec![]));
    }
}

fn push_fill_color(operations: &mut Vec<Operation>, color: Color) {
    let (r, g, b) = color.to_f32();
    operations.push(Operation::new("rg", vec![r.into(), g.into(), b.into()]));
}

fn push_stroke_color(operations: &mut Vec<Operation>, color: Color) {
    let (r, g, b) = color.to_f32();
    operations.push(Operation::new("RG", vec![r.into(), g.into(), b.into()]));
}

fn add_link_annotations(
    doc: &mut Document,
    page_ids: &[ObjectId],
    layout: &LayoutOutput,
    page_height_pt: f32,
) {
    use crate::html::layout::LinkTarget;

    for link in &layout.links {
        let Some(&page_ref) = page_ids.get(link.page_index) else {
            continue;
        };
        let x1 = link.x * PX_TO_PT;
        let x2 = (link.x + link.width) * PX_TO_PT;
        let top = page_height_pt - link.y * PX_TO_PT;
        let bottom = page_height_pt - (link.y + link.height) * PX_TO_PT;
        let rect = [
            Object::Real(x1.min(x2)),
            Object::Real(bottom.min(top)),
            Object::Real(x1.max(x2)),
            Object::Real(top.max(bottom)),
        ];

        let mut annot = dictionary! {
            "Type" => "Annot",
            "Subtype" => "Link",
            "Rect" => Object::Array(rect.to_vec()),
            "Border" => Object::Array(vec![0.into(), 0.into(), 0.into()]),
            "F" => 4,
        };
        match &link.target {
            LinkTarget::Uri(uri) => {
                annot.set(
                    "A",
                    Object::Dictionary(dictionary! {
                        "Type" => "Action",
                        "S" => "URI",
                        "URI" => Object::string_literal(uri.clone()),
                    }),
                );
            }
            LinkTarget::Destination(id) => {
                let Some((page_index, y_px)) = layout.anchors.get(id) else {
                    continue;
                };
                let Some(&dest_page) = page_ids.get(*page_index) else {
                    continue;
                };
                let dest_top = page_height_pt - *y_px * PX_TO_PT;
                annot.set(
                    "Dest",
                    Object::Array(vec![
                        Object::Reference(dest_page),
                        Object::Name(b"XYZ".to_vec()),
                        0.into(),
                        Object::Real(dest_top),
                        Object::Null,
                    ]),
                );
            }
        }
        let annot_id = doc.add_object(annot);
        add_annot_to_page(doc, page_ref, annot_id);
    }
}

fn add_annot_to_page(doc: &mut Document, page_ref: ObjectId, annot_id: ObjectId) {
    let Some(page) = doc
        .objects
        .get_mut(&page_ref)
        .and_then(|object| object.as_dict_mut().ok())
    else {
        return;
    };
    match page.get_mut(b"Annots") {
        Ok(Object::Array(annots)) => annots.push(Object::Reference(annot_id)),
        _ => page.set("Annots", Object::Array(vec![Object::Reference(annot_id)])),
    }
}

fn pdf_title_string(title: &str) -> Object {
    if title.is_ascii() {
        return Object::string_literal(title.to_string());
    }
    let mut bytes = vec![0xFEu8, 0xFFu8];
    for unit in title.encode_utf16() {
        bytes.extend_from_slice(&unit.to_be_bytes());
    }
    Object::String(bytes, StringFormat::Hexadecimal)
}

fn add_outlines(
    doc: &mut Document,
    page_ids: &[ObjectId],
    layout: &LayoutOutput,
    page_height_pt: f32,
) {
    if layout.outlines.is_empty() {
        return;
    }
    struct TempNode {
        title: String,
        page_index: usize,
        y: f32,
        parent: Option<usize>,
        children: Vec<usize>,
    }
    let mut nodes: Vec<TempNode> = Vec::new();
    let mut last_at_level: [Option<usize>; 7] = [None; 7];
    for entry in &layout.outlines {
        let level = entry.level.clamp(1, 6) as usize;
        let parent = (1..level).rev().find_map(|slot| last_at_level[slot]);
        let index = nodes.len();
        nodes.push(TempNode {
            title: entry.title.clone(),
            page_index: entry.page_index,
            y: entry.y,
            parent,
            children: Vec::new(),
        });
        if let Some(parent_index) = parent {
            nodes[parent_index].children.push(index);
        }
        last_at_level[level] = Some(index);
        for slot in &mut last_at_level[(level + 1)..] {
            *slot = None;
        }
    }
    let root_children: Vec<usize> = (0..nodes.len())
        .filter(|&index| nodes[index].parent.is_none())
        .collect();
    if root_children.is_empty() {
        return;
    }

    let outline_ids: Vec<ObjectId> = nodes.iter().map(|_| doc.new_object_id()).collect();
    let root_id = doc.new_object_id();

    fn descendant_count(nodes: &[TempNode], index: usize) -> usize {
        nodes[index]
            .children
            .iter()
            .map(|&child| 1 + descendant_count(nodes, child))
            .sum()
    }

    for (index, node) in nodes.iter().enumerate() {
        let siblings: &[usize] = match node.parent {
            Some(parent) => &nodes[parent].children,
            None => &root_children,
        };
        let position = siblings.iter().position(|&sibling| sibling == index).unwrap_or(0);
        let prev = position.checked_sub(1).and_then(|p| siblings.get(p)).copied();
        let next = siblings.get(position + 1).copied();

        let mut dict = Dictionary::new();
        dict.set("Title", pdf_title_string(&node.title));
        dict.set(
            "Parent",
            Object::Reference(
                node.parent
                    .map(|parent| outline_ids[parent])
                    .unwrap_or(root_id),
            ),
        );
        if let Some(prev) = prev {
            dict.set("Prev", Object::Reference(outline_ids[prev]));
        }
        if let Some(next) = next {
            dict.set("Next", Object::Reference(outline_ids[next]));
        }
        if let (Some(&first), Some(&last)) = (node.children.first(), node.children.last()) {
            dict.set("First", Object::Reference(outline_ids[first]));
            dict.set("Last", Object::Reference(outline_ids[last]));
            dict.set("Count", descendant_count(&nodes, index) as i64);
        }
        if let Some(&page_ref) = page_ids.get(node.page_index) {
            let top = page_height_pt - node.y * PX_TO_PT;
            dict.set(
                "Dest",
                Object::Array(vec![
                    Object::Reference(page_ref),
                    Object::Name(b"XYZ".to_vec()),
                    0.into(),
                    Object::Real(top),
                    Object::Null,
                ]),
            );
        }
        doc.objects
            .insert(outline_ids[index], Object::Dictionary(dict));
    }

    let mut root = Dictionary::new();
    root.set("Type", Object::Name(b"Outlines".to_vec()));
    root.set("First", Object::Reference(outline_ids[root_children[0]]));
    root.set(
        "Last",
        Object::Reference(outline_ids[*root_children.last().unwrap()]),
    );
    root.set("Count", nodes.len() as i64);
    doc.objects.insert(root_id, Object::Dictionary(root));

    if let Ok(root_ref) = doc.trailer.get(b"Root").and_then(|object| object.as_reference()) {
        if let Some(catalog) = doc
            .objects
            .get_mut(&root_ref)
            .and_then(|object| object.as_dict_mut().ok())
        {
            catalog.set("Outlines", Object::Reference(root_id));
            catalog.set("PageMode", Object::Name(b"UseOutlines".to_vec()));
        }
    }
}

/// A single embedded font resource created for an arbitrary text (used by form appearances).
#[cfg(feature = "html")]
pub(crate) struct EmbeddedTextFont {
    pub resource_name: String,
    pub object_id: ObjectId,
    /// Mapping from characters to glyph ids in the embedded subset font.
    pub char_to_gid: HashMap<char, u16>,
}

/// Build an embedded Type0 subset font for `text` and return its resource metadata.
#[cfg(feature = "html")]
pub(crate) fn embed_text_font(
    doc: &mut Document,
    options: &crate::html::HtmlToPdfOptions,
    text: &str,
    resource_name: &str,
) -> PdfResult<EmbeddedTextFont> {
    let mut font_store = crate::html::fonts::FontStore::new(options);
    let primary = font_store.default_primary()?;
    let pieces = font_store.shape_text(primary, text, 1000.0);
    let mut used = UsedFont::default();
    for piece in &pieces {
        for glyph in &piece.glyphs {
            if glyph.gid == 0 {
                continue;
            }
            used.used_glyphs.insert(glyph.gid);
            used.gid_to_text
                .entry(glyph.gid)
                .or_insert_with(|| glyph.text.clone());
            for ch in glyph.text.chars() {
                used.char_to_gid.entry(ch).or_insert(glyph.gid);
            }
        }
    }
    if used.used_glyphs.is_empty() {
        used.used_glyphs.insert(0);
    }
    let Some(font) = font_store.font(primary) else {
        return Err(PdfError::font("no font resolved for form text"));
    };
    let (object_id, old_to_new) = embed_font(doc, &font_store, primary, font, &used, 1)?;
    let mut char_to_gid = HashMap::new();
    for (ch, old_gid) in &used.char_to_gid {
        if let Some(new_gid) = old_to_new.get(old_gid) {
            char_to_gid.insert(*ch, *new_gid);
        }
    }
    Ok(EmbeddedTextFont {
        resource_name: resource_name.to_string(),
        object_id,
        char_to_gid,
    })
}

/// Helper to make sure an empty layout still validates.
#[allow(dead_code)]
fn _assert_error_convert(error: lopdf::Error) -> PdfError {
    PdfError::from(error)
}
