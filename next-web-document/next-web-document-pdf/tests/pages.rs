use lopdf::content::{Content, Operation};
use lopdf::{Document, Object, Stream, dictionary};
use next_web_document_pdf::PdfProcessor;
use next_web_document_pdf::operations::pages::{PageBoxKind, PdfRect};

fn text_pdf(lines: &[&str]) -> Document {
    let mut doc = Document::with_version("1.5");
    let pages_id = doc.new_object_id();
    let font_id = doc.add_object(dictionary! {
        "Type" => "Font",
        "Subtype" => "Type1",
        "BaseFont" => "Helvetica",
    });
    let resources_id = doc.add_object(dictionary! {
        "Font" => dictionary! { "F1" => font_id },
    });
    let mut operation_list = Vec::new();
    for (index, line) in lines.iter().enumerate() {
        let y = 720.0 - index as f32 * 40.0;
        operation_list.push(Operation::new("BT", vec![]));
        operation_list.push(Operation::new(
            "Tf",
            vec![Object::Name(b"F1".to_vec()), 12.into()],
        ));
        operation_list.push(Operation::new(
            "Tm",
            vec![1.into(), 0.into(), 0.into(), 1.into(), 100.into(), y.into()],
        ));
        operation_list.push(Operation::new(
            "Tj",
            vec![Object::string_literal(*line)],
        ));
        operation_list.push(Operation::new("ET", vec![]));
    }
    let content = Content {
        operations: operation_list,
    };
    let content_id = doc.add_object(Stream::new(dictionary! {}, content.encode().unwrap()));
    let page_id = doc.add_object(dictionary! {
        "Type" => "Page",
        "Parent" => pages_id,
        "Contents" => content_id,
        "Resources" => resources_id,
        "MediaBox" => vec![0.into(), 0.into(), 595.into(), 842.into()],
    });
    doc.objects.insert(
        pages_id,
        Object::Dictionary(dictionary! {
            "Type" => "Pages",
            "Kids" => vec![Object::Reference(page_id)],
            "Count" => 1,
        }),
    );
    let catalog_id = doc.add_object(dictionary! { "Type" => "Catalog", "Pages" => pages_id });
    doc.trailer.set("Root", catalog_id);
    doc
}

fn multi_page_pdf(count: usize) -> Document {
    let mut doc = Document::with_version("1.5");
    let pages_id = doc.new_object_id();
    let font_id = doc.add_object(dictionary! {
        "Type" => "Font",
        "Subtype" => "Type1",
        "BaseFont" => "Helvetica",
    });
    let mut kids = Vec::new();
    for index in 0..count {
        let label = format!("Page{}", index + 1);
        let content = Content {
            operations: vec![
                Operation::new("BT", vec![]),
                Operation::new("Tf", vec![Object::Name(b"F1".to_vec()), 14.into()]),
                Operation::new(
                    "Tm",
                    vec![1.into(), 0.into(), 0.into(), 1.into(), 100.into(), 700.into()],
                ),
                Operation::new("Tj", vec![Object::string_literal(label)]),
                Operation::new("ET", vec![]),
            ],
        };
        let content_id = doc.add_object(Stream::new(dictionary! {}, content.encode().unwrap()));
        let page_id = doc.add_object(dictionary! {
            "Type" => "Page",
            "Parent" => pages_id,
            "Contents" => content_id,
            "Resources" => dictionary! { "Font" => dictionary! { "F1" => font_id } },
            "MediaBox" => vec![0.into(), 0.into(), 595.into(), 842.into()],
        });
        kids.push(Object::Reference(page_id));
    }
    doc.objects.insert(
        pages_id,
        Object::Dictionary(dictionary! {
            "Type" => "Pages",
            "Kids" => kids,
            "Count" => count as i64,
        }),
    );
    let catalog_id = doc.add_object(dictionary! { "Type" => "Catalog", "Pages" => pages_id });
    doc.trailer.set("Root", catalog_id);
    doc
}

fn decoded_page_operations(processor: &PdfProcessor, page: u32) -> Vec<Operation> {
    let doc = processor.document();
    let page_id = doc.get_pages()[&page];
    let bytes = next_web_document_pdf::core::page::page_content_bytes(doc, page_id).unwrap();
    Content::decode(&bytes).unwrap().operations
}

#[test]
fn page_boxes_default_to_media_and_round_trip() {
    let processor = PdfProcessor::load(
        std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("assets/example.pdf"),
    )
    .unwrap();
    let media = processor.page_box(1, PageBoxKind::Media).unwrap();
    let original_pages = processor.page_count();
    let trim_default = processor.page_box(1, PageBoxKind::Trim).unwrap();
    assert_eq!(trim_default, media);

    let bytes = processor
        .set_page_box(1, PageBoxKind::Crop, PdfRect::new(10.0, 20.0, 300.0, 400.0))
        .unwrap()
        .set_page_box(1, PageBoxKind::Bleed, PdfRect::new(0.0, 0.0, 320.0, 420.0))
        .unwrap()
        .set_page_box(1, PageBoxKind::Trim, PdfRect::new(10.0, 20.0, 300.0, 400.0))
        .unwrap()
        .set_page_box(1, PageBoxKind::Art, PdfRect::new(20.0, 30.0, 200.0, 300.0))
        .unwrap()
        .into_bytes()
        .unwrap();

    let reloaded = PdfProcessor::from_bytes(&bytes).unwrap();
    assert_eq!(
        reloaded.page_box(1, PageBoxKind::Crop).unwrap(),
        PdfRect::new(10.0, 20.0, 300.0, 400.0)
    );
    let art = reloaded.page_box(1, PageBoxKind::Art).unwrap();
    assert!((art.width - 200.0).abs() < 0.01);
    assert_eq!(reloaded.page_count(), original_pages);
}

#[test]
fn reorder_pages_changes_page_order() {
    let doc = multi_page_pdf(3);
    let processor = PdfProcessor::from_document(doc)
        .reorder_pages(&[3, 1, 2])
        .unwrap();
    let bytes = processor.into_bytes().unwrap();
    let reloaded = PdfProcessor::from_bytes(&bytes).unwrap();
    let text = reloaded.extract_text().unwrap();
    let p3 = text.find("Page3").unwrap();
    let p1 = text.find("Page1").unwrap();
    let p2 = text.find("Page2").unwrap();
    assert!(p3 < p1 && p1 < p2, "unexpected order: {text}");

    // Duplicate / missing pages are rejected.
    let bad = PdfProcessor::from_document(multi_page_pdf(3))
        .reorder_pages(&[1, 1, 2]);
    assert!(bad.is_err());
}

#[test]
fn n_up_places_multiple_pages_on_one_sheet() {
    let doc = multi_page_pdf(4);
    let processor = PdfProcessor::from_document(doc);
    let folded = processor.n_up(2, 2).unwrap();
    assert_eq!(folded.page_count(), 1);
    let ops = decoded_page_operations(&folded, 1);
    let do_count = ops.iter().filter(|op| op.operator == "Do").count();
    assert_eq!(do_count, 4, "expected 4 placed pages, got {do_count}");
    let media = folded.page_box(1, PageBoxKind::Media).unwrap();
    assert!((media.width - 595.0).abs() < 0.01);
    assert!((media.height - 842.0).abs() < 0.01);
}

#[test]
fn overlay_embeds_form_xobject_on_target_page() {
    let target = PdfProcessor::from_document(text_pdf(&["TARGET PAGE"]));
    let overlay = PdfProcessor::from_document(text_pdf(&["STAMP OVERLAY"]));
    let result = target.overlay_page(&overlay, 1, 1).unwrap();
    let ops = decoded_page_operations(&result, 1);
    assert!(ops.iter().any(|op| op.operator == "Do"), "overlay Do expected");

    let doc = result.document();
    let page_id = doc.get_pages()[&1];
    let resources = next_web_document_pdf::core::page::page_resources(doc, page_id).unwrap();
    let xobjects = resources.get(b"XObject").unwrap().as_dict().unwrap();
    assert_eq!(xobjects.len(), 1);
    let name = xobjects.iter().next().unwrap().0;
    let entry = xobjects.get(name).unwrap();
    let form_id = entry.as_reference().unwrap();
    let form = doc.get_object(form_id).unwrap().as_stream().unwrap();
    let subtype = format!("{:?}", form.dict.get(b"Subtype").unwrap());
    assert!(subtype.contains("Form"), "subtype: {subtype}");
    let content = form
        .decompressed_content()
        .unwrap_or_else(|_| form.content.clone());
    assert!(
        String::from_utf8_lossy(&content).contains("STAMP OVERLAY"),
        "overlay content missing"
    );
    let reloaded = PdfProcessor::from_bytes(&result.into_bytes().unwrap()).unwrap();
    assert!(reloaded.extract_text().unwrap().contains("TARGET PAGE"));
}

#[test]
fn redaction_removes_text_and_vector_content() {
    let mut doc = text_pdf(&["SECRET DATA", "PUBLIC DATA"]);
    let page_id = doc.get_pages()[&1];
    let stream_bytes =
        next_web_document_pdf::core::page::page_content_bytes(&doc, page_id).unwrap();
    let mut content = Content::decode(&stream_bytes).unwrap();
    content.operations.extend([
        Operation::new("q", vec![]),
        Operation::new("rg", vec![0.2.into(), 0.4.into(), 0.8.into()]),
        Operation::new("re", vec![100.into(), 500.into(), 60.into(), 30.into()]),
        Operation::new("f", vec![]),
        Operation::new("Q", vec![]),
    ]);
    let new_stream_id = doc.add_object(Stream::new(
        dictionary! {},
        content.encode().unwrap(),
    ));
    next_web_document_pdf::core::page::page_dict_mut(&mut doc, page_id)
        .unwrap()
        .set("Contents", Object::Reference(new_stream_id));

    let processor = PdfProcessor::from_document(doc);
    // Redact SECRET DATA (baseline 720) and part of the rectangle at (100,500,60,30).
    let redacted = processor
        .redact_regions(
            1,
            &[
                PdfRect::new(90.0, 708.0, 140.0, 28.0),
                PdfRect::new(110.0, 510.0, 10.0, 10.0),
            ],
        )
        .unwrap();
    let text = redacted.extract_text().unwrap();
    assert!(!text.contains("SECRET"), "redacted text leaked: {text}");
    assert!(text.contains("PUBLIC DATA"), "unrelated text removed: {text}");

    let ops = decoded_page_operations(&redacted, 1);
    // The original 60x30 rectangle must be gone; only the two mask rectangles remain.
    let rect_ops: Vec<&Operation> = ops.iter().filter(|op| op.operator == "re").collect();
    assert_eq!(
        rect_ops.len(),
        2,
        "expected only mask rects, got {}",
        rect_ops.len()
    );
    let reloaded = PdfProcessor::from_bytes(&redacted.into_bytes().unwrap()).unwrap();
    assert!(!reloaded.extract_text().unwrap().contains("SECRET"));
}
