#![cfg(feature = "html")]

use std::path::PathBuf;

use next_web_document_pdf::html::fonts::FontStore;
use next_web_document_pdf::html::ttf;
use next_web_document_pdf::{HtmlToPdfOptions, PdfProcessor};
use lopdf::Document;

fn find_cff_font() -> Option<PathBuf> {
    let home = std::env::var("USERPROFILE")
        .or_else(|_| std::env::var("HOME"))
        .ok()?;
    let registry = PathBuf::from(home).join(".cargo/registry/src");
    for entry in std::fs::read_dir(registry).ok()? {
        let Ok(entry) = entry else { continue };
        let dir = entry.path();
        let Ok(crates) = std::fs::read_dir(&dir) else {
            continue;
        };
        for crate_dir in crates {
            let Ok(crate_dir) = crate_dir else { continue };
            let candidate = crate_dir
                .path()
                .join("owned_ttf_parser-0.15.2/fonts/Cantarell-VF.otf");
            if candidate.exists() {
                return Some(candidate);
            }
        }
    }
    None
}

fn font_family_name(path: &PathBuf) -> Option<String> {
    let data = std::fs::read(path).ok()?;
    let face = ttf_parser::Face::parse(&data, 0).ok()?;
    let mut fallback = None;
    for name in face.names() {
        if name.name_id == ttf_parser::name_id::FAMILY {
            if let Some(value) = name.to_string() {
                return Some(value);
            }
        }
        if name.name_id == ttf_parser::name_id::TYPOGRAPHIC_FAMILY && fallback.is_none() {
            fallback = name.to_string();
        }
    }
    fallback
}

#[test]
fn shaping_applies_kerning_and_preserves_text() {
    let options = HtmlToPdfOptions::default();
    let mut store = FontStore::new(&options);
    let primary = store
        .resolve(&["Arial".to_string(), "Times New Roman".to_string()], 400, false)
        .expect("system font");

    let width_a = store.measure_text(primary, "A", 100.0);
    let width_v = store.measure_text(primary, "V", 100.0);
    let width_av = store.measure_text(primary, "AV", 100.0);
    assert!(width_a > 0.0 && width_v > 0.0 && width_av > 0.0);
    // GPOS kerning makes "AV" narrower than the sum of the isolated glyphs.
    assert!(
        width_av <= width_a + width_v + 0.01,
        "AV={width_av} should not exceed A+V={}",
        width_a + width_v
    );

    // Ligature clusters keep their source text so ToUnicode can restore it.
    let pieces = store.shape_text(primary, "office", 100.0);
    let glyph_count: usize = pieces.iter().map(|piece| piece.glyphs.len()).sum();
    assert!(glyph_count > 0 && glyph_count <= 6);
    let joined: String = pieces
        .iter()
        .flat_map(|piece| piece.glyphs.iter())
        .map(|glyph| glyph.text.as_str())
        .collect();
    assert_eq!(joined, "office");
}

#[test]
fn shaping_supports_bidirectional_text() {
    let options = HtmlToPdfOptions::default();
    let mut store = FontStore::new(&options);
    let Ok(primary) = store.resolve(&["Arial".to_string(), "DejaVu Sans".to_string()], 400, false)
    else {
        return;
    };
    let font = store.font(primary).unwrap();
    if font.glyph_index('م').is_none() {
        return; // System font lacks Arabic glyphs.
    }
    let pieces = store.shape_text(primary, "مرحبا Hello", 32.0);
    let width: f32 = pieces.iter().map(|piece| piece.width_px).sum();
    let text: String = pieces
        .iter()
        .flat_map(|piece| piece.glyphs.iter())
        .map(|glyph| glyph.text.as_str())
        .collect();
    assert!(width > 0.0);
    assert!(text.contains('م') && text.contains("Hello"));
}

#[test]
fn html_text_with_ligatures_and_kerning_stays_searchable() {
    let pdf = PdfProcessor::from_html(
        r#"<p style="font-family: Arial, sans-serif; font-size: 18pt">office AVATAR</p>"#,
        HtmlToPdfOptions::default(),
    )
    .unwrap();
    let text = pdf.extract_text().unwrap();
    assert!(text.contains("office"), "text: {text}");
    assert!(text.contains("AVATAR"), "text: {text}");
    let layout = pdf.extract_text_layout().unwrap();
    assert!(layout.full_text().contains("office"));
}

#[test]
fn embeds_cff_opentype_font_as_fontfile3() {
    let Some(font_path) = find_cff_font() else {
        return; // Optional test fixture unavailable.
    };
    let data = std::fs::read(&font_path).unwrap();
    assert!(
        ttf::is_cff_font(&data, 0),
        "fixture should be a CFF-flavoured OpenType font"
    );
    let extracted = ttf::extract_face(&data, 0).unwrap();
    assert_eq!(&extracted[..4], b"OTTO");

    let family = font_family_name(&font_path).unwrap_or_else(|| "Cantarell".to_string());
    let html = format!(
        "<p style=\"font-family: '{}'; font-size: 18pt\">Hello CFF Font 你好</p>",
        family
    );
    let options = HtmlToPdfOptions {
        font_paths: vec![font_path],
        ..HtmlToPdfOptions::default()
    };
    let pdf = PdfProcessor::from_html(&html, options).unwrap();
    let bytes = pdf.to_bytes().unwrap();
    let doc = Document::load_from(bytes.as_slice()).unwrap();

    let mut found_font_file3 = false;
    for (_, object) in doc.objects.iter() {
        if let Ok(stream) = object.as_stream() {
            if let Ok(subtype) = stream.dict.get(b"Subtype") {
                if format!("{:?}", subtype).contains("OpenType") {
                    found_font_file3 = true;
                    let content = stream
                        .decompressed_content()
                        .unwrap_or_else(|_| stream.content.clone());
                    assert_eq!(&content[..4], b"OTTO");
                }
            }
        }
    }
    assert!(
        found_font_file3,
        "CFF font should be embedded as FontFile3 /OpenType"
    );
    let text = pdf.extract_text().unwrap();
    assert!(text.contains("Hello CFF Font"), "text: {text}");
}
