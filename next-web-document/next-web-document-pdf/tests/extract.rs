#![cfg(feature = "html")]

use base64::Engine;
use next_web_document_pdf::operations::pages::PdfRect;
use next_web_document_pdf::{HtmlToPdfOptions, PdfProcessor};

fn render(html: &str) -> PdfProcessor {
    PdfProcessor::from_html(html, HtmlToPdfOptions::default()).unwrap()
}

#[test]
fn layout_extraction_reports_position_font_and_color() {
    let pdf = render(
        r#"<p style="font-size:16px"><span style="color:#ff0000">RED</span> <span style="color:#0000ff">BLUE</span></p>
           <h1>标题 Title</h1>"#,
    );
    let layout = pdf.extract_text_layout().unwrap();
    assert_eq!(layout.pages.len(), 1);
    let page = &layout.pages[0];
    assert!((page.width - 595.28).abs() < 1.0);
    let red = page
        .spans
        .iter()
        .find(|span| span.text.contains("RED"))
        .expect("RED span");
    let blue = page
        .spans
        .iter()
        .find(|span| span.text.contains("BLUE"))
        .expect("BLUE span");
    assert!((red.color.0 - 1.0).abs() < 0.05 && red.color.2 < 0.05, "red color: {:?}", red.color);
    assert!(blue.color.2 > 0.9 && blue.color.0 < 0.05, "blue color: {:?}", blue.color);
    assert!(red.width > 5.0 && blue.width > 5.0);
    assert!((red.y - blue.y).abs() < 1.0, "same line baseline: {} vs {}", red.y, blue.y);
    assert!(blue.x > red.x, "left to right order");
    assert!((red.font_size - 12.0).abs() < 0.5, "16px = 12pt, got {}", red.font_size);
    assert!(red.x >= 0.0 && red.x < page.width && red.y > 0.0 && red.y < page.height);
    assert!(!red.font_name.is_empty());

    let chinese = page
        .spans
        .iter()
        .find(|span| span.text.contains("标题"))
        .expect("Chinese span via ToUnicode");
    assert!((chinese.font_size - 24.0).abs() < 0.5, "h1 32px = 24pt, got {}", chinese.font_size);
    assert!(layout.full_text().contains("Title"));
}

#[test]
fn layout_extraction_follows_form_xobjects() {
    let pdf = render("<p>First source page</p><div style='page-break-before:always'>Second source page</div>");
    assert_eq!(pdf.page_count(), 2);
    let folded = pdf.n_up(1, 2).unwrap();
    assert_eq!(folded.page_count(), 1);
    let layout = folded.extract_text_layout().unwrap();
    let text = layout.full_text();
    assert!(text.contains("First source page"), "form text: {text}");
    assert!(text.contains("Second source page"), "form text: {text}");
}

#[test]
fn extracts_embedded_fonts_and_images() {
    let png = {
        let image = image::RgbaImage::from_pixel(4, 6, image::Rgba([255, 0, 0, 255]));
        let mut cursor = std::io::Cursor::new(Vec::new());
        image
            .write_to(&mut cursor, image::ImageFormat::Png)
            .unwrap();
        cursor.into_inner()
    };
    let data_uri = format!(
        "data:image/png;base64,{}",
        base64::engine::general_purpose::STANDARD.encode(png)
    );
    let pdf = render(&format!(
        "<h1>Resource Page</h1><img src='{data_uri}' width='40' height='60'>"
    ));
    let resources = pdf.extract_resources().unwrap();

    assert!(!resources.fonts.is_empty());
    let embedded = resources
        .fonts
        .iter()
        .find(|font| font.embedded && font.base_font.contains('+'))
        .expect("subset embedded font expected");
    assert_eq!(embedded.subtype, "Type0");
    assert_eq!(embedded.page_number, 1);

    let image = resources
        .images
        .iter()
        .find(|image| image.width == 4 && image.height == 6)
        .expect("embedded image expected");
    assert!(image.color_space.contains("DeviceRGB"));
    let decoded = image.to_image().expect("raw RGB image decodes");
    let rgb = decoded.to_rgb8();
    let pixel = rgb.get_pixel(0, 0);
    assert_eq!(pixel.0, [255, 0, 0]);
}

#[test]
fn extracts_jpeg_image_from_html_document() {
    let pdf = render("<p>jpeg</p>");
    // Build a JPEG via a temporary file and attach it into an HTML document with base path.
    let temp_dir = std::env::temp_dir().join(format!(
        "next-web-pdf-extract-{}-{}",
        std::process::id(),
        rand::random::<u64>()
    ));
    std::fs::create_dir_all(&temp_dir).unwrap();
    let image = image::RgbImage::from_pixel(16, 16, image::Rgb([0, 200, 0]));
    image
        .save_with_format(temp_dir.join("pic.jpg"), image::ImageFormat::Jpeg)
        .unwrap();
    let with_jpeg = PdfProcessor::from_html(
        "<img src='pic.jpg' width='32' height='32'>",
        HtmlToPdfOptions::default().with_base_path(&temp_dir),
    )
    .unwrap();
    let _ = pdf;
    let resources = with_jpeg.extract_resources().unwrap();
    let jpeg = resources
        .images
        .iter()
        .find(|image| image.is_jpeg())
        .expect("JPEG passthrough image expected");
    assert_eq!(jpeg.filter, "DCTDecode");
    assert_eq!(jpeg.width, 16);
    assert_eq!(jpeg.height, 16);
    let decoded = jpeg.to_image().expect("JPEG decodes");
    let rgb = decoded.to_rgb8();
    assert_eq!(rgb.get_pixel(3, 3).0, [0, 200, 0]);
    let _ = std::fs::remove_dir_all(&temp_dir);
}

#[test]
fn attachments_round_trip_through_catalog_name_tree() {
    let pdf = PdfProcessor::load(
        std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("assets/example.pdf"),
    )
    .unwrap()
    .add_attachment("report.txt", "report.txt", b"hello attachment", Some("Monthly report"))
    .unwrap()
    .add_attachment("数据.txt", "数据.txt", "中文内容".as_bytes(), None)
    .unwrap();

    let bytes = pdf.into_bytes().unwrap();
    let reloaded = PdfProcessor::from_bytes(&bytes).unwrap();
    let attachments = reloaded.extract_resources().unwrap().attachments;
    assert_eq!(attachments.len(), 2, "got {attachments:?}");
    let first = attachments
        .iter()
        .find(|item| item.filename == "report.txt")
        .expect("report.txt");
    assert_eq!(first.data, b"hello attachment");
    assert_eq!(first.description.as_deref(), Some("Monthly report"));
    let second = attachments
        .iter()
        .find(|item| item.filename == "数据.txt")
        .expect("数据.txt");
    assert_eq!(second.data, "中文内容".as_bytes());
}

#[test]
fn page_filter_option_limits_extraction() {
    let pdf = render("<p>PAGE ONE</p><div style='page-break-before:always'>PAGE TWO</div>");
    let options = next_web_document_pdf::operations::text_layout::TextLayoutOptions {
        pages: Some(vec![2]),
    };
    let result = pdf.extract_text_layout_with(options).unwrap();
    assert_eq!(result.pages.len(), 1);
    assert_eq!(result.pages[0].page_number, 2);
    assert!(result.full_text().contains("PAGE TWO"));
    assert!(!result.full_text().contains("PAGE ONE"));
    let _ = PdfRect::new(0.0, 0.0, 1.0, 1.0);
}
