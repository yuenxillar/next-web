#![cfg(feature = "html")]

//! Tests for the advanced HTML/CSS layout features:
//! `@page` margin boxes + `counter(page)`/`counter(pages)`, `break-inside: avoid`,
//! `background-image` (cover / repeat / size / position), flex-wrap + gap +
//! justify-content, table `colgroup`/`rowspan`, and `@font-face`.

use next_web_document_pdf::{HtmlToPdfOptions, PdfProcessor};

fn render(html: &str) -> PdfProcessor {
    PdfProcessor::from_html(html, HtmlToPdfOptions::default()).expect("html should render")
}

fn page_text(pdf: &PdfProcessor, page: u32) -> String {
    pdf.extract_text_from_pages([page]).unwrap_or_default()
}

fn page_content(pdf: &PdfProcessor, page: u32) -> String {
    let doc = pdf.document();
    let page_id = doc.get_pages()[&page];
    let bytes = next_web_document_pdf::core::page::page_content_bytes(doc, page_id).unwrap();
    String::from_utf8_lossy(&bytes).into_owned()
}

/// Find the first extracted span whose text contains `needle` on `page`.
fn span_on_page(
    pdf: &PdfProcessor,
    page: usize,
    needle: &str,
) -> next_web_document_pdf::operations::text_layout::ExtractedTextSpan {
    let layout = pdf.extract_text_layout().unwrap();
    layout
        .pages
        .get(page)
        .and_then(|page| page.spans.iter().find(|span| span.text.contains(needle)).cloned())
        .unwrap_or_else(|| {
            let dump: Vec<String> = layout
                .pages
                .get(page)
                .map(|page| page.spans.iter().map(|span| format!("{:?}@({:.1},{:.1})", span.text, span.x, span.y)).collect())
                .unwrap_or_default();
            panic!("span containing {needle:?} not found on page {}: {dump:?}", page + 1)
        })
}

fn has_image_xobject(doc: &lopdf::Document) -> bool {
    doc.objects.values().any(|object| {
        object
            .as_stream()
            .map(|stream| {
                stream.dict.get(b"Subtype").ok()
                    == Some(&lopdf::Object::Name(b"Image".to_vec()))
            })
            .unwrap_or(false)
    })
}

// ---------------------------------------------------------------------------
// @page margin boxes and page counters
// ---------------------------------------------------------------------------

#[test]
fn margin_boxes_render_counters_and_support_first_page_override() {
    let html = r#"
        <style>
            @page {
                size: A5;
                margin: 45pt 30pt;
                @top-right { content: "Confidential"; font-size: 8pt; }
                @bottom-center { content: "Page " counter(page) " of " counter(pages); }
            }
            @page :first {
                @bottom-center { content: "Cover Page"; }
            }
            p { page-break-after: always; }
        </style>
        <p>first page body</p>
        <p style="page-break-after: auto">second page body</p>
    "#;
    let pdf = render(html);
    assert_eq!(pdf.page_count(), 2, "expected 2 pages");

    let first = page_text(&pdf, 1);
    let second = page_text(&pdf, 2);
    assert!(first.contains("Cover Page"), "first page margin box: {first}");
    assert!(!first.contains("Page 1 of 2"), "default bottom-center should be overridden: {first}");
    assert!(first.contains("Confidential"), "top-right box missing: {first}");
    assert!(first.contains("first page body"));

    assert!(second.contains("Page 2 of 2"), "second page counter missing: {second}");
    assert!(second.contains("Confidential"), "top-right box missing on page 2: {second}");
    assert!(!second.contains("Cover Page"), ":first rule must not leak to page 2: {second}");
    assert!(second.contains("second page body"));
}

// ---------------------------------------------------------------------------
// break-inside: avoid
// ---------------------------------------------------------------------------

#[test]
fn break_inside_avoid_moves_block_to_next_page() {
    // A4 content height = (841.89 - 2*48)pt = 745.89pt = 994.5px.
    // 780px filler + 260px block = 1040px > 994.5px, so the block must move.
    let html = r#"
        <div style="height: 780px; background: #eeeeee;">FILLER</div>
        <div style="break-inside: avoid; height: 260px; border: 1px solid #000;">
            KEEP TOGETHER
        </div>
    "#;
    let pdf = render(html);
    assert_eq!(pdf.page_count(), 2, "unbreakable block should start a new page");
    assert!(page_text(&pdf, 1).contains("FILLER"));
    assert!(
        !page_text(&pdf, 1).contains("KEEP TOGETHER"),
        "avoid block content must not remain on page 1"
    );
    assert!(
        page_text(&pdf, 2).contains("KEEP TOGETHER"),
        "avoid block should be on page 2"
    );

    // Control: without break-inside: avoid the block starts on page 1.
    let control = r#"
        <div style="height: 780px; background: #eeeeee;">FILLER</div>
        <div style="height: 260px; border: 1px solid #000;">FLOW THROUGH</div>
    "#;
    let control_pdf = render(control);
    assert!(
        page_text(&control_pdf, 1).contains("FLOW THROUGH"),
        "control block should start on page 1"
    );
}

// ---------------------------------------------------------------------------
// background-image
// ---------------------------------------------------------------------------

#[test]
fn background_image_cover_no_repeat_and_repeat_x_tile() {
    let png = "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mP8z8BQDwAEhQGAhKmMIQAAAABJRU5ErkJggg==";
    let data_uri = format!("data:image/png;base64,{png}");
    let html = format!(
        r#"
        <style>
            @page {{ size: A5; margin: 20pt; }}
            .hero {{
                width: 200px; height: 80px;
                background-image: url("{uri}");
                background-size: cover;
                background-repeat: no-repeat;
                background-position: center;
            }}
            .tile {{
                width: 100px; height: 40px;
                background-image: url("{uri}");
                background-repeat: repeat-x;
                background-size: 30px 20px;
                background-position: left top;
            }}
        </style>
        <div class="hero">HERO TEXT</div>
        <div class="tile">TILED TEXT</div>
        "#,
        uri = data_uri
    );
    let pdf = render(&html);
    assert!(has_image_xobject(pdf.document()), "background image XObject missing");
    let text = pdf.extract_text().unwrap();
    assert!(text.contains("HERO TEXT"), "content text missing: {text}");
    assert!(text.contains("TILED TEXT"), "content text missing: {text}");

    let content = page_content(&pdf, 1);
    let clip_ops = content.lines().filter(|line| line.trim() == "W").count();
    let tile_do = content
        .lines()
        .filter(|line| line.trim_end().ends_with(" Do"))
        .count();
    assert!(
        clip_ops >= 3,
        "expected clipped background paints (`W n`), found {clip_ops}"
    );
    assert!(
        tile_do >= 4,
        "expected repeated tiles + cover image (>=4 image draws), found {tile_do}"
    );
}

// ---------------------------------------------------------------------------
// flex: justify-content / wrap / gap
// ---------------------------------------------------------------------------

#[test]
fn flex_justify_content_space_between_places_items_at_edges() {
    let html = r#"
        <style>
            @page { size: A5; margin: 20pt; }
            .row { display: flex; justify-content: space-between; }
            .row > div { width: 80px; }
        </style>
        <div class="row"><div>LEFT</div><div>RIGHT</div></div>
    "#;
    let pdf = render(html);
    // A5 width = 419.53pt, margin 20pt -> content spans [20, 399.53].
    let left = span_on_page(&pdf, 0, "LEFT");
    let right = span_on_page(&pdf, 0, "RIGHT");
    assert!(
        (left.x - 20.0).abs() < 2.0,
        "LEFT should sit at the content left edge, x={}",
        left.x
    );
    // RIGHT div starts at content_right - 80px(CSS) = 399.53 - 60pt = 339.53pt.
    assert!(
        (right.x - 339.53).abs() < 3.0,
        "RIGHT should be pushed to the right edge, x={}",
        right.x
    );
}

#[test]
fn flex_wrap_and_gap_wrap_items_to_second_row() {
    let html = r#"
        <style>
            @page { size: A5; margin: 20pt; }
            .wrap { display: flex; flex-wrap: wrap; gap: 10px; width: 200px; }
            .wrap > div { width: 90px; }
        </style>
        <div class="wrap">
            <div>A1</div>
            <div>A2</div>
            <div>A3</div>
        </div>
    "#;
    let pdf = render(html);
    let a1 = span_on_page(&pdf, 0, "A1");
    let a2 = span_on_page(&pdf, 0, "A2");
    let a3 = span_on_page(&pdf, 0, "A3");
    assert!(
        (a1.y - a2.y).abs() < 1.5,
        "A1 and A2 should share the first row: {} vs {}",
        a1.y,
        a2.y
    );
    assert!(
        a3.y < a1.y - 5.0,
        "A3 should wrap onto a second row below: a3.y={} a1.y={}",
        a3.y,
        a1.y
    );
    // Row 2 starts after row 1 height + row-gap (10px = 7.5pt).
    let row_height = a1.y - a3.y;
    assert!(
        row_height > 10.0,
        "second row should be offset by row height + gap, got {row_height}"
    );
    // Column gap: A2 starts at 20pt + 90px(CSS -> 67.5pt) + 10px gap (7.5pt) = 95pt.
    assert!(
        (a2.x - 95.0).abs() < 3.0,
        "A2 should be offset by item width + column gap, x={}",
        a2.x
    );
}

// ---------------------------------------------------------------------------
// table: colgroup + rowspan
// ---------------------------------------------------------------------------

#[test]
fn table_colgroup_widths_and_rowspan_layout() {
    let html = r#"
        <style>
            @page { size: A5; margin: 20pt; }
            table { border-collapse: collapse; }
            td { padding: 0; border: 1px solid #000; height: 24px; }
        </style>
        <table style="width: 400px;">
            <colgroup>
                <col style="width: 150px;">
                <col style="width: 250px;">
            </colgroup>
            <tr>
                <td rowspan="2">SPAN</td>
                <td>TOP</td>
            </tr>
            <tr>
                <td>BOTTOM</td>
            </tr>
        </table>
    "#;
    let pdf = render(html);
    let text = pdf.extract_text().unwrap();
    assert!(text.contains("SPAN") && text.contains("TOP") && text.contains("BOTTOM"), "{text}");

    let span = span_on_page(&pdf, 0, "SPAN");
    let top = span_on_page(&pdf, 0, "TOP");
    let bottom = span_on_page(&pdf, 0, "BOTTOM");

    // Column 1 = 150px (112.5pt); content starts at margin 20pt.
    assert!(
        (span.x - 20.0).abs() < 2.0,
        "SPAN should sit in column 1, x={}",
        span.x
    );
    assert!(
        (top.x - 132.5).abs() < 3.0,
        "TOP should sit in column 2 (20 + 112.5), x={}",
        top.x
    );
    assert!(
        (bottom.x - 132.5).abs() < 3.0,
        "BOTTOM should sit in column 2 (rowspan cell occupies column 1 of row 2), x={}",
        bottom.x
    );
    assert!(
        span.y < top.y && span.y > bottom.y,
        "SPAN cell text should be vertically centered across both rows: span.y={} top.y={} bottom.y={}",
        span.y,
        top.y,
        bottom.y
    );
}

// ---------------------------------------------------------------------------
// @font-face
// ---------------------------------------------------------------------------

#[test]
fn font_face_registers_local_font_file() {
    let candidates = [
        r"C:\Windows\Fonts\arial.ttf",
        r"C:\Windows\Fonts\calibri.ttf",
        "/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf",
        "/Library/Fonts/Arial.ttf",
    ];
    let Some(font_path) = candidates.iter().find(|path| std::path::Path::new(path).exists())
    else {
        return;
    };
    let html = format!(
        r#"
        <style>
            @font-face {{ font-family: "ReportFont"; src: url("{font}"); }}
            p {{ font-family: "ReportFont"; font-size: 18pt; }}
        </style>
        <p>FontFace Test 123</p>
        "#,
        font = font_path
    );
    let pdf = render(&html);
    let text = pdf.extract_text().unwrap();
    assert!(text.contains("FontFace Test 123"), "text missing: {text}");

    // The embedded font should carry the source family name (e.g. Arial) in BaseFont/FontName.
    let doc = pdf.document();
    let mut names: Vec<String> = Vec::new();
    for object in doc.objects.values() {
        if let Ok(dict) = object.as_dict() {
            for key in [b"BaseFont".as_slice(), b"FontName".as_slice()] {
                if let Ok(lopdf::Object::Name(bytes)) = dict.get(key) {
                    names.push(String::from_utf8_lossy(bytes).into_owned());
                }
            }
        }
    }
    // Subset fonts are named after the CSS family from `@font-face` ("ReportFont").
    assert!(
        names.iter().any(|name| name.to_ascii_lowercase().contains("reportfont")),
        "expected the @font-face family to be embedded, got {names:?}"
    );
    let _ = font_path;
}
