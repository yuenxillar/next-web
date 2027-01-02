use std::collections::HashMap;

use lopdf::{Document, Object, Stream, dictionary};
use next_web_document_pdf::operations::forms::FieldValue;
use next_web_document_pdf::{FormFieldType, PdfProcessor};

fn empty_appearance(doc: &mut Document) -> lopdf::ObjectId {
    let dict = dictionary! {
        "Type" => "XObject",
        "Subtype" => "Form",
        "FormType" => 1,
        "BBox" => vec![0.into(), 0.into(), 16.into(), 16.into()],
    };
    doc.add_object(Stream::new(dict, Vec::new()))
}

fn form_fixture() -> Document {
    let mut doc = Document::with_version("1.5");
    let pages_id = doc.new_object_id();
    let page_id = doc.new_object_id();

    let radio_on_m = empty_appearance(&mut doc);
    let radio_on_f = empty_appearance(&mut doc);
    let radio_off = empty_appearance(&mut doc);

    // Text field (merged field + widget).
    let name_field = doc.add_object(dictionary! {
        "Type" => "Annot",
        "Subtype" => "Widget",
        "FT" => "Tx",
        "T" => Object::string_literal("name"),
        "Rect" => vec![50.into(), 700.into(), 250.into(), 724.into()],
        "F" => 4,
        "P" => page_id,
    });
    // Checkbox (no /AP; generated on demand).
    let agree_field = doc.add_object(dictionary! {
        "Type" => "Annot",
        "Subtype" => "Widget",
        "FT" => "Btn",
        "T" => Object::string_literal("agree"),
        "Rect" => vec![50.into(), 660.into(), 66.into(), 676.into()],
        "F" => 4,
        "P" => page_id,
    });
    // Choice (combo).
    let country_field = doc.add_object(dictionary! {
        "Type" => "Annot",
        "Subtype" => "Widget",
        "FT" => "Ch",
        "Ff" => 1 << 17,
        "T" => Object::string_literal("country"),
        "Opt" => vec![
            Object::string_literal("China"),
            Object::string_literal("USA"),
        ],
        "Rect" => vec![50.into(), 620.into(), 200.into(), 644.into()],
        "F" => 4,
        "P" => page_id,
    });
    // Radio group with two widgets.
    let radio_parent_id = doc.new_object_id();
    let male_widget = doc.add_object(dictionary! {
        "Type" => "Annot",
        "Subtype" => "Widget",
        "Rect" => vec![50.into(), 580.into(), 66.into(), 596.into()],
        "AP" => dictionary! { "N" => dictionary! { "Male" => radio_on_m, "Off" => radio_off } },
        "AS" => "Off",
        "F" => 4,
        "P" => page_id,
        "Parent" => radio_parent_id,
    });
    let female_widget = doc.add_object(dictionary! {
        "Type" => "Annot",
        "Subtype" => "Widget",
        "Rect" => vec![90.into(), 580.into(), 106.into(), 596.into()],
        "AP" => dictionary! { "N" => dictionary! { "Female" => radio_on_f, "Off" => radio_off } },
        "AS" => "Off",
        "F" => 4,
        "P" => page_id,
        "Parent" => radio_parent_id,
    });
    doc.objects.insert(
        radio_parent_id,
        Object::Dictionary(dictionary! {
            "FT" => "Btn",
            "Ff" => 1 << 15,
            "T" => Object::string_literal("gender"),
            "Kids" => vec![Object::Reference(male_widget), Object::Reference(female_widget)],
        }),
    );

    let content_id = doc.add_object(Stream::new(dictionary! {}, Vec::new()));
    doc.objects.insert(
        page_id,
        Object::Dictionary(dictionary! {
            "Type" => "Page",
            "Parent" => pages_id,
            "MediaBox" => vec![0.into(), 0.into(), 595.into(), 842.into()],
            "Contents" => content_id,
            "Annots" => vec![
                Object::Reference(name_field),
                Object::Reference(agree_field),
                Object::Reference(country_field),
                Object::Reference(male_widget),
                Object::Reference(female_widget),
            ],
        }),
    );
    doc.objects.insert(
        pages_id,
        Object::Dictionary(dictionary! {
            "Type" => "Pages",
            "Kids" => vec![Object::Reference(page_id)],
            "Count" => 1,
        }),
    );
    let acroform_id = doc.add_object(dictionary! {
        "Fields" => vec![
            Object::Reference(name_field),
            Object::Reference(agree_field),
            Object::Reference(country_field),
            Object::Reference(radio_parent_id),
        ],
        "NeedAppearances" => true,
    });
    let catalog_id = doc.add_object(dictionary! {
        "Type" => "Catalog",
        "Pages" => pages_id,
        "AcroForm" => acroform_id,
    });
    doc.trailer.set("Root", catalog_id);
    doc
}

#[test]
fn lists_form_fields_with_types_and_options() {
    let processor = PdfProcessor::from_document(form_fixture());
    let fields = processor.form_fields().unwrap();
    let names: Vec<&str> = fields.iter().map(|field| field.name.as_str()).collect();
    assert_eq!(names, vec!["name", "agree", "country", "gender"]);
    let by_name: HashMap<&str, _> = fields.iter().map(|field| (field.name.as_str(), field)).collect();
    assert_eq!(by_name["name"].field_type, FormFieldType::Text);
    assert_eq!(by_name["agree"].field_type, FormFieldType::Checkbox);
    assert_eq!(by_name["country"].field_type, FormFieldType::Choice);
    assert_eq!(by_name["country"].options, vec!["China", "USA"]);
    assert_eq!(by_name["gender"].field_type, FormFieldType::Radio);
    assert_eq!(by_name["gender"].options, vec!["Female", "Male"]);
}

#[test]
fn fills_fields_and_exports_fdf_and_xfdf() {
    let processor = PdfProcessor::from_document(form_fixture())
        .fill_form_text(&[
            ("name", "张三"),
            ("agree", "true"),
            ("gender", "Female"),
            ("country", "USA"),
        ])
        .unwrap();

    let fields = processor.form_fields().unwrap();
    let by_name: HashMap<&str, _> = fields.iter().map(|field| (field.name.as_str(), field)).collect();
    assert_eq!(
        by_name["name"].value,
        Some(FieldValue::Text("张三".to_string()))
    );
    assert_eq!(by_name["agree"].value, Some(FieldValue::Checked(true)));
    assert_eq!(
        by_name["gender"].value,
        Some(FieldValue::Selected("Female".to_string()))
    );
    assert_eq!(
        by_name["country"].value,
        Some(FieldValue::Selected("USA".to_string()))
    );

    let xfdf = processor.export_xfdf().unwrap();
    assert!(xfdf.contains("name=\"name\""), "{xfdf}");
    assert!(xfdf.contains("<value>张三</value>"), "{xfdf}");
    assert!(xfdf.contains("<value>USA</value>"), "{xfdf}");
    assert!(xfdf.contains("<value>Yes</value>"), "{xfdf}");

    let fdf = processor.export_fdf().unwrap();
    let fdf_text = String::from_utf8_lossy(&fdf);
    assert!(fdf_text.starts_with("%FDF-1.2"), "{fdf_text}");
    assert!(fdf_text.contains("/T (name)"), "{fdf_text}");
    assert!(fdf_text.contains("/T (country)"), "{fdf_text}");

    // Round-trip through XFDF into a fresh form.
    let via_xfdf = PdfProcessor::from_document(form_fixture())
        .import_xfdf(&xfdf)
        .unwrap();
    let fields = via_xfdf.form_fields().unwrap();
    let name = fields.iter().find(|field| field.name == "name").unwrap();
    assert_eq!(name.value, Some(FieldValue::Text("张三".to_string())));
    let gender = fields.iter().find(|field| field.name == "gender").unwrap();
    assert_eq!(gender.value, Some(FieldValue::Selected("Female".to_string())));
    let agree = fields.iter().find(|field| field.name == "agree").unwrap();
    assert_eq!(agree.value, Some(FieldValue::Checked(true)));

    // Round-trip through FDF into a fresh form.
    let via_fdf = PdfProcessor::from_document(form_fixture())
        .import_fdf(&fdf)
        .unwrap();
    let fields = via_fdf.form_fields().unwrap();
    let name = fields.iter().find(|field| field.name == "name").unwrap();
    assert_eq!(name.value, Some(FieldValue::Text("张三".to_string())));
    let country = fields.iter().find(|field| field.name == "country").unwrap();
    assert_eq!(country.value, Some(FieldValue::Selected("USA".to_string())));
}

#[test]
fn fills_typed_values_directly() {
    let mut values = HashMap::new();
    values.insert("name".to_string(), FieldValue::Text("Alice".to_string()));
    values.insert("agree".to_string(), FieldValue::Checked(false));
    values.insert("gender".to_string(), FieldValue::Selected("Male".to_string()));
    values.insert("country".to_string(), FieldValue::Selected("China".to_string()));
    let processor = PdfProcessor::from_document(form_fixture())
        .fill_form(&values)
        .unwrap();
    let fields = processor.form_fields().unwrap();
    let by_name: HashMap<&str, _> = fields.iter().map(|field| (field.name.as_str(), field)).collect();
    assert_eq!(by_name["name"].value, Some(FieldValue::Text("Alice".to_string())));
    assert_eq!(by_name["agree"].value, Some(FieldValue::Checked(false)));
    assert_eq!(by_name["gender"].value, Some(FieldValue::Selected("Male".to_string())));
    assert_eq!(by_name["country"].value, Some(FieldValue::Selected("China".to_string())));
}

#[test]
fn flattens_form_into_page_content() {
    let filled = PdfProcessor::from_document(form_fixture())
        .fill_form_text(&[
            ("name", "张三"),
            ("agree", "true"),
            ("gender", "Male"),
            ("country", "China"),
        ])
        .unwrap();
    let flattened = filled.flatten_form().unwrap();
    let doc = flattened.document();

    let page = doc
        .get_object(doc.get_pages()[&1])
        .unwrap()
        .as_dict()
        .unwrap();
    assert!(page.get(b"Annots").is_err(), "widget annotations should be removed");
    assert!(
        doc.catalog().unwrap().get(b"AcroForm").is_err(),
        "AcroForm should be removed"
    );
    // Chinese and choice values become visible page text.
    let layout = flattened.extract_text_layout().unwrap();
    let text = layout.full_text();
    assert!(text.contains("张三"), "flattened text: {text}");
    assert!(text.contains("China"), "flattened text: {text}");

    // Reloading the flattened document keeps zero form fields.
    let reloaded = PdfProcessor::from_bytes(&flattened.into_bytes().unwrap()).unwrap();
    assert!(reloaded.form_fields().unwrap().is_empty());
}
