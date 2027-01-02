#![cfg(all(feature = "word-convert", feature = "html"))]

//! Tests for the DOCX -> HTML -> PDF pipeline (`word_to_pdf` with the `html`
//! feature enabled). Verifies that text stays searchable, headings become
//! bookmarks, hyperlinks become link annotations, tables stay vector graphics
//! and inline images are embedded as XObjects.

use std::io::{Cursor, Write};

use base64::Engine as _;
use lopdf::Object;
use next_web_document_pdf::{PdfProcessor, WordToPdfOptions};
use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipWriter};

const PNG_1X1: &str = "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mP8z8BQDwAEhQGAhKmMIQAAAABJRU5ErkJggg==";

fn build_docx() -> Vec<u8> {
    let document = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"
 xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships"
 xmlns:wp="http://schemas.openxmlformats.org/drawingml/2006/wordprocessingDrawing"
 xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main">
 <w:body>
  <w:p><w:pPr><w:pStyle w:val="Heading1"/></w:pPr><w:r><w:t>季度报告</w:t></w:r></w:p>
  <w:p><w:r><w:t xml:space="preserve">普通段落：</w:t></w:r><w:r><w:rPr><w:b/><w:color w:val="C00000"/></w:rPr><w:t>加粗重要内容</w:t></w:r></w:p>
  <w:p><w:pPr><w:numPr><w:ilvl w:val="0"/><w:numId w:val="1"/></w:numPr></w:pPr><w:r><w:t>第一项</w:t></w:r></w:p>
  <w:p><w:pPr><w:numPr><w:ilvl w:val="0"/><w:numId w:val="1"/></w:numPr></w:pPr><w:r><w:t>第二项</w:t></w:r></w:p>
  <w:tbl>
   <w:tblPr><w:tblW w:w="9000" w:type="dxa"/><w:tblBorders><w:top w:val="single" w:sz="4"/><w:left w:val="single" w:sz="4"/><w:bottom w:val="single" w:sz="4"/><w:right w:val="single" w:sz="4"/><w:insideH w:val="single" w:sz="4"/><w:insideV w:val="single" w:sz="4"/></w:tblBorders></w:tblPr>
   <w:tblGrid><w:gridCol w:w="4500"/><w:gridCol w:w="4500"/></w:tblGrid>
   <w:tr><w:trPr><w:tblHeader/></w:trPr><w:tc><w:p><w:r><w:t>项目</w:t></w:r></w:p></w:tc><w:tc><w:p><w:r><w:t>金额</w:t></w:r></w:p></w:tc></w:tr>
   <w:tr><w:tc><w:p><w:r><w:t>收入</w:t></w:r></w:p></w:tc><w:tc><w:p><w:r><w:t>120,000</w:t></w:r></w:p></w:tc></w:tr>
  </w:tbl>
  <w:p><w:r><w:t>访问 </w:t></w:r><w:hyperlink r:id="rId9"><w:r><w:t>官网</w:t></w:r></w:hyperlink></w:p>
  <w:p><w:r><w:br w:type="page"/></w:r></w:p>
  <w:p><w:r><w:t>第二页内容</w:t></w:r><w:r><w:drawing><wp:inline><wp:extent cx="914400" cy="914400"/><a:graphic><a:graphicData><a:blip r:embed="rId8"/></a:graphicData></a:graphic></wp:inline></w:drawing></w:r></w:p>
  <w:sectPr><w:pgSz w:w="11906" w:h="16838"/><w:pgMar w:top="1440" w:right="1800" w:bottom="1440" w:left="1800"/><w:footerReference w:type="default" r:id="rId7"/></w:sectPr>
 </w:body>
</w:document>"#;

    let styles = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<w:styles xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">
 <w:docDefaults><w:rPrDefault><w:rPr><w:sz w:val="21"/></w:rPr></w:rPrDefault></w:docDefaults>
 <w:style w:type="paragraph" w:default="1" w:styleId="Normal"><w:name w:val="Normal"/></w:style>
 <w:style w:type="paragraph" w:styleId="Heading1"><w:name w:val="heading 1"/><w:basedOn w:val="Normal"/><w:pPr><w:spacing w:before="240" w:after="120"/></w:pPr><w:rPr><w:b/><w:sz w:val="32"/></w:rPr></w:style>
</w:styles>"#;

    let numbering = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<w:numbering xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">
 <w:abstractNum w:abstractNumId="0"><w:lvl w:ilvl="0"><w:start w:val="1"/><w:numFmt w:val="bullet"/><w:lvlText w:val="•"/></w:lvl></w:abstractNum>
 <w:num w:numId="1"><w:abstractNumId w:val="0"/></w:num>
</w:numbering>"#;

    let footer = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<w:ftr xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">
 <w:p>
  <w:r><w:t xml:space="preserve">第 </w:t></w:r>
  <w:r><w:fldChar w:fldCharType="begin"/></w:r>
  <w:r><w:instrText xml:space="preserve"> PAGE </w:instrText></w:r>
  <w:r><w:fldChar w:fldCharType="separate"/></w:r>
  <w:r><w:t>1</w:t></w:r>
  <w:r><w:fldChar w:fldCharType="end"/></w:r>
  <w:r><w:t xml:space="preserve"> 页</w:t></w:r>
 </w:p>
</w:ftr>"#;

    let rels = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
 <Relationship Id="rId9" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/hyperlink" Target="https://example.com/" TargetMode="External"/>
 <Relationship Id="rId8" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/image" Target="media/image1.png"/>
 <Relationship Id="rId7" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/footer" Target="footer1.xml"/>
</Relationships>"#;

    let image = base64::engine::general_purpose::STANDARD
        .decode(PNG_1X1)
        .unwrap();

    let mut zip = ZipWriter::new(Cursor::new(Vec::new()));
    let options = SimpleFileOptions::default().compression_method(CompressionMethod::Stored);
    let mut write = |name: &str, data: &[u8]| {
        zip.start_file(name, options).unwrap();
        zip.write_all(data).unwrap();
    };
    write("word/document.xml", document.as_bytes());
    write("word/styles.xml", styles.as_bytes());
    write("word/numbering.xml", numbering.as_bytes());
    write("word/footer1.xml", footer.as_bytes());
    write("word/_rels/document.xml.rels", rels.as_bytes());
    write("word/media/image1.png", &image);
    drop(write);
    zip.finish().unwrap().into_inner()
}

fn render_docx() -> PdfProcessor {
    let docx = build_docx();
    PdfProcessor::from_word_bytes(&docx, WordToPdfOptions::default()).unwrap()
}

fn has_image_xobject(doc: &lopdf::Document) -> bool {
    doc.objects.values().any(|object| {
        object
            .as_stream()
            .map(|stream| {
                stream.dict.get(b"Subtype").ok()
                    == Some(&Object::Name(b"Image".to_vec()))
            })
            .unwrap_or(false)
    })
}

fn hyperlink_uris(doc: &lopdf::Document) -> Vec<String> {
    let mut uris = Vec::new();
    for page_id in doc.get_pages().values() {
        let Ok(page) = doc.get_object(*page_id).and_then(|object| object.as_dict()) else {
            continue;
        };
        let Ok(annots) = page.get(b"Annots").and_then(|object| object.as_array()) else {
            continue;
        };
        for annot in annots {
            let Ok(annot_id) = annot.as_reference() else {
                continue;
            };
            let Ok(annot) = doc.get_object(annot_id).and_then(|object| object.as_dict()) else {
                continue;
            };
            let Ok(action) = annot.get(b"A") else {
                continue;
            };
            let resolved: Option<&lopdf::Dictionary> = if let Ok(dict) = action.as_dict() {
                Some(dict)
            } else if let Ok(id) = action.as_reference() {
                doc.get_object(id).ok().and_then(|object| object.as_dict().ok())
            } else {
                None
            };
            if let Some(action) = resolved {
                if let Ok(Object::String(uri, _)) = action.get(b"URI") {
                    uris.push(String::from_utf8_lossy(uri).into_owned());
                }
            }
        }
    }
    uris
}

fn page_content(doc: &lopdf::Document, page_number: u32) -> String {
    let page_id = doc.get_pages()[&page_number];
    let bytes = next_web_document_pdf::core::page::page_content_bytes(doc, page_id).unwrap();
    String::from_utf8_lossy(&bytes).into_owned()
}

#[test]
fn docx_to_pdf_via_html_keeps_text_searchable() {
    let pdf = render_docx();
    assert!(
        pdf.page_count() >= 2,
        "page break should yield at least two pages, got {}",
        pdf.page_count()
    );

    let text = pdf.extract_text().unwrap();
    assert!(text.contains("季度报告"), "heading text missing: {text}");
    assert!(text.contains("加粗重要内容"), "bold run text missing: {text}");
    assert!(text.contains("第一项"), "list item missing: {text}");
    assert!(text.contains("第二项"), "second list item missing: {text}");
    assert!(text.contains("•"), "bullet marker missing: {text}");
    assert!(text.contains("收入"), "table body missing: {text}");
    assert!(text.contains("120,000"), "table cell missing: {text}");
    assert!(text.contains("第二页内容"), "page two content missing: {text}");
    assert!(
        text.contains("第 1 页") && text.contains("第 2 页"),
        "footer PAGE field should expand per page: {text}"
    );
}

#[test]
fn docx_heading_becomes_pdf_bookmark() {
    let pdf = render_docx();
    let doc = pdf.document();
    let catalog = doc.catalog().unwrap();
    assert!(
        catalog.get(b"Outlines").is_ok(),
        "Heading1 should create an outline tree"
    );
    let outlines_id = catalog.get(b"Outlines").unwrap().as_reference().unwrap();
    let root = doc.get_object(outlines_id).unwrap().as_dict().unwrap();
    assert_eq!(root.get(b"Count").unwrap().as_i64().unwrap(), 1);
    let first_id = root.get(b"First").unwrap().as_reference().unwrap();
    let first = doc.get_object(first_id).unwrap().as_dict().unwrap();
    let Object::String(bytes, _) = first.get(b"Title").unwrap() else {
        panic!("outline title must be a PDF string");
    };
    assert_eq!(&bytes[..2], &[0xFE, 0xFF], "CJK outline titles use UTF-16BE BOM");
    let units: Vec<u16> = bytes[2..]
        .chunks_exact(2)
        .map(|pair| u16::from_be_bytes([pair[0], pair[1]]))
        .collect();
    assert_eq!(String::from_utf16(&units).unwrap(), "季度报告");
}

#[test]
fn docx_hyperlink_becomes_link_annotation() {
    let pdf = render_docx();
    let uris = hyperlink_uris(pdf.document());
    assert!(
        uris.iter().any(|uri| uri == "https://example.com/"),
        "expected external URI annotation, got {uris:?}"
    );
    assert!(pdf.extract_text().unwrap().contains("官网"), "link text missing");
}

#[test]
fn docx_table_stays_vector_and_image_is_embedded() {
    let pdf = render_docx();
    let doc = pdf.document();

    // Table cell borders are stroked as vector paths (m/l/S), not rasterized.
    let content = page_content(doc, 1);
    let stroke_lines = content.matches(" l\n").count();
    assert!(
        stroke_lines >= 8,
        "table borders should emit vector line segments, found {stroke_lines} line ops"
    );
    assert!(
        content.contains("S\n"),
        "vector strokes should be painted, not only filled bitmaps"
    );

    assert!(
        has_image_xobject(doc),
        "inline drawing should embed an image XObject"
    );
}

#[test]
fn header_footer_and_page_setup_follow_sect_pr() {
    let pdf = render_docx();
    let doc = pdf.document();
    let page_id = doc.get_pages()[&1];
    let page = doc.get_object(page_id).unwrap().as_dict().unwrap();
    let media_box = page.get(b"MediaBox").unwrap().as_array().unwrap();
    let width: f32 = media_box[2].as_float().unwrap_or_else(|_| media_box[2].as_i64().unwrap() as f32);
    let height: f32 = media_box[3].as_float().unwrap_or_else(|_| media_box[3].as_i64().unwrap() as f32);
    // A4 from w:pgSz 11906 x 16838 twips => ~595.3 x ~841.9 pt
    assert!((width - 595.3).abs() < 1.0, "unexpected page width {width}");
    assert!((height - 841.9).abs() < 1.0, "unexpected page height {height}");

    // Footer text is rendered outside the content flow at the bottom margin.
    let content = page_content(doc, 1);
    assert!(
        content.contains("第") || pdf.extract_text().unwrap().contains("第 1 页"),
        "footer text should be rendered"
    );
}
