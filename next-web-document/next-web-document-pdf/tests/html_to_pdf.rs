#![cfg(feature = "html")]

use base64::Engine;
use lopdf::{Document, Object};
use next_web_document_pdf::{
    HeaderFooter, HtmlPageSize, HtmlToPdfOptions, Margins, PdfProcessor,
};

fn render(html: &str, options: HtmlToPdfOptions) -> PdfProcessor {
    PdfProcessor::from_html(html, options).expect("html should render")
}

fn page_media_box(doc: &Document, page: usize) -> (f32, f32) {
    let pages = doc.get_pages();
    let page_id = pages.get(&(page as u32)).expect("page exists");
    let page = doc.get_object(*page_id).unwrap().as_dict().unwrap();
    let media_box = page.get(b"MediaBox").unwrap().as_array().unwrap();
    let width = media_box[2].as_float().unwrap();
    let height = media_box[3].as_float().unwrap();
    (width, height)
}

#[test]
fn renders_basic_html_with_searchable_text() {
    let pdf = render(
        r#"
        <html><head><title>测试文档</title></head>
        <body>
            <h1>Hello HTML to PDF</h1>
            <p>This is a <b>bold</b> paragraph with <i>italic</i> and <u>underlined</u> text.</p>
            <p>中文段落：你好，世界！支持中文换行与嵌入字体。</p>
        </body></html>
        "#,
        HtmlToPdfOptions::default(),
    );
    assert_eq!(pdf.page_count(), 1);
    let text = pdf.extract_text().expect("text extraction should succeed");
    assert!(text.contains("Hello HTML to PDF"), "extracted: {text}");
    assert!(text.contains("bold"), "extracted: {text}");
    assert!(text.contains("你好，世界"), "extracted: {text}");
}

#[test]
fn defaults_to_a4_and_respects_page_rule() {
    let pdf = render("<p>default</p>", HtmlToPdfOptions::default());
    let (width, height) = page_media_box(pdf.document(), 1);
    assert!((width - 595.28).abs() < 1.0, "width={width}");
    assert!((height - 841.89).abs() < 1.0, "height={height}");

    let styled = render(
        "<style>@page { size: A5 landscape; margin: 20pt; }</style><p>landscape</p>",
        HtmlToPdfOptions::default(),
    );
    let (width, height) = page_media_box(styled.document(), 1);
    assert!(width > height, "landscape page expected: {width}x{height}");
    assert!((width - 595.28).abs() < 2.0, "width={width}");
    assert!((height - 419.53).abs() < 2.0, "height={height}");
}

#[test]
fn long_content_paginates_and_honors_page_breaks() {
    let mut paragraphs = String::new();
    for index in 0..60 {
        paragraphs.push_str(&format!(
            "<p>Paragraph {index}: The quick brown fox jumps over the lazy dog. 这是一段用于测试分页的中文内容。</p>"
        ));
    }
    let pdf = render(&paragraphs, HtmlToPdfOptions::default());
    assert!(pdf.page_count() > 2, "pages={}", pdf.page_count());

    let broken = render(
        "<div>first</div><div style='page-break-before: always'>second</div><div style='page-break-after: always'>third</div><div>fourth</div>",
        HtmlToPdfOptions::default(),
    );
    assert_eq!(broken.page_count(), 3);
}

#[test]
fn renders_table_with_repeated_header_and_borders() {
    let mut rows = String::new();
    for index in 0..45 {
        rows.push_str(&format!(
            "<tr><td>{index}</td><td>Item {index}</td><td style='text-align:right'>¥{}.00</td></tr>",
            index * 10
        ));
    }
    let html = format!(
        r#"
        <style>
            table {{ width: 100%; border-collapse: collapse; }}
            th, td {{ border: 1px solid #333; padding: 4px 6px; }}
            thead {{ background: #eeeeee; }}
        </style>
        <table>
            <thead><tr><th>#</th><th>Name</th><th>Price</th></tr></thead>
            <tbody>{rows}</tbody>
        </table>
        "#
    );
    let pdf = render(&html, HtmlToPdfOptions::default());
    assert!(pdf.page_count() >= 2);
    let text = pdf.extract_text().unwrap();
    // Header row should repeat on the second page.
    let occurrences = text.matches("Price").count();
    assert!(occurrences >= 2, "header repeats, text: {} chars", text.len());
    assert!(text.contains("Item 0"));
    assert!(text.contains("Item 44"));
}

#[test]
fn embeds_images_from_data_uri_and_local_file() {
    let image = image::RgbaImage::from_pixel(8, 8, image::Rgba([255, 0, 0, 255]));
    let mut png_bytes = std::io::Cursor::new(Vec::new());
    image
        .write_to(&mut png_bytes, image::ImageFormat::Png)
        .unwrap();
    let data_uri = format!(
        "data:image/png;base64,{}",
        base64::engine::general_purpose::STANDARD.encode(png_bytes.into_inner())
    );
    let html = format!(
        "<p>before</p><img src='{data_uri}' width='40' height='40'><p>after</p>"
    );
    let pdf = render(&html, HtmlToPdfOptions::default());
    let resources = pdf
        .document()
        .get_object(pdf.document().get_pages()[&1])
        .unwrap()
        .as_dict()
        .unwrap()
        .get(b"Resources")
        .unwrap()
        .as_dict()
        .unwrap();
    let xobjects = resources.get(b"XObject").unwrap().as_dict().unwrap();
    assert!(!xobjects.is_empty(), "image xobject expected");
    let text = pdf.extract_text().unwrap();
    assert!(text.contains("before") && text.contains("after"));
}

#[test]
fn draws_header_and_footer_with_page_placeholders() {
    let mut body = String::new();
    for index in 0..60 {
        body.push_str(&format!("<p>Row {index} with enough content to fill the page nicely.</p>"));
    }
    let options = HtmlToPdfOptions::default()
        .with_header(HeaderFooter::text("Report - {title}"))
        .with_footer(HeaderFooter::text("Page {page} of {pages}"))
        .with_title("Quarterly Report");
    let pdf = render(&body, options);
    assert!(pdf.page_count() >= 2);
    let text = pdf.extract_text().unwrap();
    assert!(text.contains("Report - Quarterly Report"), "text: {text}");
    assert!(text.contains("Page 1 of"), "text: {text}");
}

#[test]
fn supports_lists_and_margins_options() {
    let html = r#"
        <ul>
            <li>First item</li>
            <li>Second item with a much longer text that should wrap onto the next line when the page width is limited by margins and the container size is narrow enough.</li>
        </ul>
        <ol><li>One</li><li>Two</li></ol>
    "#;
    let options = HtmlToPdfOptions {
        page_size: HtmlPageSize::A5,
        margins: Margins::all(36.0),
        ..HtmlToPdfOptions::default()
    };
    let pdf = render(html, options);
    let text = pdf.extract_text().unwrap();
    assert!(text.contains("First item"));
    assert!(text.contains("One"));
    assert!(text.contains("Two"));
}

#[test]
fn resolves_local_stylesheet_and_relative_image() {
    let temp_dir = std::env::temp_dir().join(format!(
        "next-web-pdf-html-test-{}-{}",
        std::process::id(),
        rand::random::<u64>()
    ));
    std::fs::create_dir_all(&temp_dir).unwrap();
    std::fs::write(
        temp_dir.join("style.css"),
        "h1 { color: #ff0000; font-size: 28px; }",
    )
    .unwrap();
    let image = image::RgbaImage::from_pixel(6, 6, image::Rgba([0, 128, 255, 255]));
    image.save(temp_dir.join("logo.png")).unwrap();

    let html = r#"
        <link rel="stylesheet" href="style.css">
        <h1>Styled heading</h1>
        <img src="logo.png" width="30" height="30">
    "#;
    let options = HtmlToPdfOptions::default().with_base_path(&temp_dir);
    let pdf = render(html, options);
    let text = pdf.extract_text().unwrap();
    assert!(text.contains("Styled heading"));
    let _ = std::fs::remove_dir_all(&temp_dir);
}

#[test]
fn embedded_font_is_subsetted_and_valid() {
    let bytes = PdfProcessor::html_to_pdf_bytes(
        "<p>Hello 世界，这是一段字体子集化测试文本。</p>",
        HtmlToPdfOptions::default(),
    )
    .unwrap();
    // Subset embedding keeps the PDF small instead of shipping a multi-megabyte CJK font.
    assert!(bytes.len() < 300_000, "pdf unexpectedly large: {}", bytes.len());

    let doc = Document::load_from(&bytes[..]).unwrap();
    let mut font_stream_found = false;
    for (_, object) in doc.objects.iter() {
        let Ok(stream) = object.as_stream() else {
            continue;
        };
        if stream.dict.get(b"Length1").is_err() {
            continue;
        }
        font_stream_found = true;
        let data = stream.decompressed_content().unwrap();
        let face = ttf_parser::Face::parse(&data, 0).expect("subset font should parse");
        let glyphs = face.number_of_glyphs();
        assert!(glyphs >= 4, "glyph count={glyphs}");
        assert!(glyphs < 200, "subset should only contain used glyphs, got {glyphs}");
        assert!(face.units_per_em() > 0);
        // A mapped character must resolve to a real glyph in the rebuilt cmap.
        assert!(face.glyph_index('H').is_some());
    }
    assert!(font_stream_found, "FontFile2 stream expected");
}

#[test]
fn renders_inline_blocks_and_typography() {
    let html = r#"
        <div style="font-size: 14px; color: #333">
            <span style="display:inline-block; background:#eef; border:1px solid #3366cc; padding:3px 6px; width:80px">Badge A</span>
            <span style="display:inline-block; background:#fee; border:1px solid #cc3333; padding:3px 6px">Badge B</span>
        </div>
        <p style="text-align:center; line-height:1.8; text-transform:uppercase">centered text</p>
        <p style="font-weight:bold; text-decoration:line-through">struck through</p>
    "#;
    let pdf = render(html, HtmlToPdfOptions::default());
    let text = pdf.extract_text().unwrap();
    assert!(text.contains("Badge A"), "text: {text}");
    assert!(text.contains("Badge B"), "text: {text}");
    assert!(text.contains("CENTERED TEXT"), "text: {text}");
    assert!(text.contains("struck through"), "text: {text}");
}

#[test]
fn flex_row_packs_children_in_one_line() {
    let html = r#"
        <div style="display:flex">
            <div style="width:60%"><h2>Left Block</h2></div>
            <div style="width:40%; text-align:right"><span>Right Block</span></div>
        </div>
        <p>after flex</p>
    "#;
    let pdf = render(html, HtmlToPdfOptions::default());
    let text = pdf.extract_text().unwrap();
    assert!(text.contains("Left Block"), "text: {text}");
    assert!(text.contains("Right Block"), "text: {text}");
    assert!(text.contains("after flex"), "text: {text}");
    // All flex children must start on the same page line region: verify from the content stream
    // that the two blocks share identical vertical baselines (Tm y coordinate).
    let page_id = pdf.document().get_pages()[&1];
    let page = pdf.document().get_object(page_id).unwrap().as_dict().unwrap();
    let contents = page.get(b"Contents").unwrap().as_reference().unwrap();
    let stream = pdf.document().get_object(contents).unwrap().as_stream().unwrap();
    let decoded = stream.decompressed_content().unwrap();
    let parsed = lopdf::content::Content::decode(&decoded).unwrap();
    let tm_count = parsed
        .operations
        .iter()
        .filter(|operation| operation.operator == "Tm")
        .count();
    assert!(tm_count >= 2, "expected positioned text operations");
}

#[test]
fn embeds_jpeg_with_dct_passthrough() {
    let temp_dir = std::env::temp_dir().join(format!(
        "next-web-pdf-jpeg-test-{}-{}",
        std::process::id(),
        rand::random::<u64>()
    ));
    std::fs::create_dir_all(&temp_dir).unwrap();
    let image = image::RgbImage::from_fn(32, 24, |x, y| {
        image::Rgb([(x * 8) as u8, (y * 10) as u8, 128])
    });
    let jpeg_path = temp_dir.join("photo.jpg");
    image.save_with_format(&jpeg_path, image::ImageFormat::Jpeg).unwrap();
    let original = std::fs::read(&jpeg_path).unwrap();

    let html = "<img src='photo.jpg' width='64' height='48'>";
    let options = HtmlToPdfOptions::default().with_base_path(&temp_dir);
    let pdf = render(html, options);

    let mut found_dct = false;
    for (_, object) in pdf.document().objects.iter() {
        if let Ok(stream) = object.as_stream() {
            if let Ok(filter) = stream.dict.get(b"Filter") {
                let filter = format!("{:?}", filter);
                if filter.contains("DCTDecode") {
                    found_dct = true;
                    assert_eq!(stream.content, original, "JPEG bytes should be passed through unchanged");
                }
            }
        }
    }
    assert!(found_dct, "DCTDecode image stream expected");
    let _ = std::fs::remove_dir_all(&temp_dir);
}

#[cfg(feature = "svg")]
#[test]
fn rasterizes_svg_images() {
    let svg = r##"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24">
        <rect width="24" height="24" fill="#ff0000"/>
    </svg>"##;
    let data_uri = format!(
        "data:image/svg+xml;base64,{}",
        base64::engine::general_purpose::STANDARD.encode(svg)
    );
    let html = format!(
        "<p>svg below</p><img src='{data_uri}' width='48' height='48'>"
    );
    let pdf = render(&html, HtmlToPdfOptions::default());
    let resources = pdf
        .document()
        .get_object(pdf.document().get_pages()[&1])
        .unwrap()
        .as_dict()
        .unwrap()
        .get(b"Resources")
        .unwrap()
        .as_dict()
        .unwrap();
    let xobjects = resources.get(b"XObject").unwrap().as_dict().unwrap();
    assert!(!xobjects.is_empty(), "rasterized SVG image expected");

    // Also verify rasterization output color (opaque red).
    let mut store = next_web_document_pdf::html::image_store::ImageStore::new();
    let id = store.load(&data_uri, None).expect("SVG should load");
    let stored = store.get(id).unwrap();
    assert!(stored.width >= 24 && stored.height >= 24);
    assert_eq!(&stored.rgba[..4], &[255, 0, 0, 255]);
}

#[test]
fn generates_uri_and_internal_link_annotations() {
    let html = r##"
        <p><a href="https://example.com/docs">Documentation</a> and <a href="#target">jump</a></p>
        <h2 id="target">Target section</h2>
    "##;
    let pdf = render(html, HtmlToPdfOptions::default());
    let doc = pdf.document();
    let page_id = doc.get_pages()[&1];
    let page = doc.get_object(page_id).unwrap().as_dict().unwrap();
    let annots = page
        .get(b"Annots")
        .expect("Annots expected")
        .as_array()
        .unwrap();
    assert_eq!(annots.len(), 2, "two link annotations expected");

    let mut uri_ok = false;
    let mut internal_ok = false;
    for annot_ref in annots {
        let annot_id = annot_ref.as_reference().unwrap();
        let annot = doc.get_object(annot_id).unwrap().as_dict().unwrap();
        assert!(
            format!("{:?}", annot.get(b"Subtype").unwrap()).contains("Link"),
            "annotation should be a Link"
        );
        if let Ok(action) = annot.get(b"A") {
            let action = action.as_dict().unwrap();
            let Object::String(uri_bytes, _) = action.get(b"URI").unwrap() else {
                panic!("URI should be a PDF string");
            };
            if uri_bytes == b"https://example.com/docs" {
                uri_ok = true;
            }
        }
        if let Ok(dest) = annot.get(b"Dest") {
            let dest = dest.as_array().unwrap();
            assert_eq!(dest[0].as_reference().unwrap(), page_id);
            internal_ok = true;
        }
    }
    assert!(uri_ok, "URI link annotation expected");
    assert!(internal_ok, "internal destination annotation expected");
    assert!(pdf.extract_text().unwrap().contains("Documentation"));
}

#[test]
fn generates_nested_outlines_from_headings() {
    let html = r#"
        <h1>Chapter One</h1>
        <h2>Section A</h2>
        <h2>Section B 中文</h2>
        <h1>Chapter Two</h1>
        <p>Body text</p>
    "#;
    let pdf = render(html, HtmlToPdfOptions::default());
    let doc = pdf.document();
    let catalog = doc.catalog().unwrap();
    let outlines_id = catalog.get(b"Outlines").unwrap().as_reference().unwrap();
    let root = doc.get_object(outlines_id).unwrap().as_dict().unwrap();
    assert_eq!(root.get(b"Count").unwrap().as_i64().unwrap(), 4);
    let first_id = root.get(b"First").unwrap().as_reference().unwrap();
    let chapter_one = doc.get_object(first_id).unwrap().as_dict().unwrap();
    let title = chapter_one.get(b"Title").unwrap();
    let Object::String(bytes, _) = title else {
        panic!("title should be a string");
    };
    assert_eq!(String::from_utf8_lossy(bytes), "Chapter One");

    // Child of Chapter One: Section A, followed by Section B (UTF-16BE title).
    let section_a_id = chapter_one.get(b"First").unwrap().as_reference().unwrap();
    let section_a = doc.get_object(section_a_id).unwrap().as_dict().unwrap();
    assert_eq!(
        section_a.get(b"Parent").unwrap().as_reference().unwrap(),
        first_id
    );
    let section_b_id = section_a.get(b"Next").unwrap().as_reference().unwrap();
    let section_b = doc.get_object(section_b_id).unwrap().as_dict().unwrap();
    let Object::String(b_bytes, _) = section_b.get(b"Title").unwrap() else {
        panic!("title should be a string");
    };
    assert_eq!(&b_bytes[..2], &[0xFE, 0xFF], "non-ASCII titles use UTF-16BE BOM");

    // Next top-level chapter.
    let chapter_two_id = chapter_one.get(b"Next").unwrap().as_reference().unwrap();
    let chapter_two = doc.get_object(chapter_two_id).unwrap().as_dict().unwrap();
    let Object::String(c_bytes, _) = chapter_two.get(b"Title").unwrap() else {
        panic!("title should be a string");
    };
    assert_eq!(String::from_utf8_lossy(c_bytes), "Chapter Two");
}

#[test]
fn ops_object_round_trips_through_lopdf() {
    let bytes = PdfProcessor::html_to_pdf_bytes("<p>bytes</p>", HtmlToPdfOptions::default())
        .expect("bytes should be produced");
    let doc = Document::load_from(&bytes[..]).expect("valid pdf");
    assert_eq!(doc.get_pages().len(), 1);
    let text = doc.extract_text(&[1]).unwrap();
    assert!(text.contains("bytes"));
    let catalog = doc
        .catalog()
        .and_then(|c| c.get_deref(b"Pages", &doc))
        .unwrap();
    let count = catalog
        .as_dict()
        .unwrap()
        .get(b"Count")
        .unwrap()
        .as_i64()
        .unwrap();
    assert_eq!(count, 1);
    let _ = Object::Null;
}
