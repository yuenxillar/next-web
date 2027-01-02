#![cfg(feature = "html")]

//! Tests for the HTML rendering effects: `border-radius`, `opacity`,
//! `linear-gradient`/`radial-gradient`, `transform`, `box-shadow`/`text-shadow`
//! and inline `<svg>` vector output.

use lopdf::content::{Content, Operation};
use lopdf::{Dictionary, Document, Object};
use next_web_document_pdf::{HtmlToPdfOptions, PdfProcessor};

fn render(html: &str) -> PdfProcessor {
    PdfProcessor::from_html(html, HtmlToPdfOptions::default()).expect("html should render")
}

fn page_ops(pdf: &PdfProcessor) -> Vec<Operation> {
    let doc = pdf.document();
    let page_id = doc.get_pages()[&1];
    let bytes = next_web_document_pdf::core::page::page_content_bytes(doc, page_id).unwrap();
    Content::decode(&bytes).unwrap().operations
}

fn page_resources(pdf: &PdfProcessor) -> Dictionary {
    let doc = pdf.document();
    let page_id = doc.get_pages()[&1];
    next_web_document_pdf::core::page::page_resources(doc, page_id).unwrap()
}

fn num(object: &Object) -> f32 {
    match object {
        Object::Real(value) => *value as f32,
        Object::Integer(value) => *value as f32,
        _ => f32::NAN,
    }
}

fn approx(a: f32, b: f32, tolerance: f32) -> bool {
    (a - b).abs() <= tolerance
}

fn find_color_ops(ops: &[Operation], operator: &str) -> Vec<[f32; 3]> {
    ops.iter()
        .filter(|op| op.operator == operator)
        .filter(|op| op.operands.len() >= 3)
        .map(|op| [num(&op.operands[0]), num(&op.operands[1]), num(&op.operands[2])])
        .collect()
}

fn count_ops(ops: &[Operation], operator: &str) -> usize {
    ops.iter().filter(|op| op.operator == operator).count()
}

fn resolve<'a>(doc: &'a Document, object: &'a Object) -> Option<&'a Dictionary> {
    match object {
        Object::Reference(id) => doc.get_object(*id).ok()?.as_dict().ok(),
        Object::Dictionary(dict) => Some(dict),
        _ => None,
    }
}

// ---------------------------------------------------------------------------
// border-radius + rgba alpha
// ---------------------------------------------------------------------------

#[test]
fn rounded_background_and_border_use_bezier_paths_and_alpha_extgstate() {
    let html = r#"
        <div style="width:120px;height:60px;background:rgba(51,102,204,0.5);
                    border:2px solid #222222;border-radius:12px"></div>
    "#;
    let pdf = render(html);
    let ops = page_ops(&pdf);

    // Four cubic arcs per rounded path: one fill path + one stroke path.
    let curves = count_ops(&ops, "c");
    assert!(curves >= 8, "expected >=8 cubic segments for rounded fill+stroke, got {curves}");
    assert!(count_ops(&ops, "f") >= 1, "rounded background should be filled");
    assert!(count_ops(&ops, "S") >= 1, "rounded border should be stroked");
    assert!(count_ops(&ops, "gs") >= 1, "rgba background should set an ExtGState alpha");

    // Fill color is (51,102,204)/255 with alpha 0.5 via ExtGState.
    let fill_colors = find_color_ops(&ops, "rg");
    assert!(
        fill_colors
            .iter()
            .any(|c| approx(c[0], 0.2, 0.02) && approx(c[1], 0.4, 0.02) && approx(c[2], 0.8, 0.02)),
        "expected rounded background fill color, got {fill_colors:?}"
    );
    let resources = page_resources(&pdf);
    let gs = resources
        .get(b"ExtGState")
        .ok()
        .and_then(|object| object.as_dict().ok())
        .expect("ExtGState resource dictionary");
    let mut alpha_seen = false;
    for (_, value) in gs.iter() {
        if let Some(dict) = resolve(pdf.document(), value) {
            if let Ok(ca) = dict.get(b"ca") {
                let ca = match ca {
                    Object::Real(v) => *v as f32,
                    Object::Integer(v) => *v as f32,
                    _ => f32::NAN,
                };
                if approx(ca, 0.5, 0.02) {
                    alpha_seen = true;
                }
            }
        }
    }
    assert!(alpha_seen, "expected an ExtGState with ca ~= 0.5");
}

// ---------------------------------------------------------------------------
// opacity group
// ---------------------------------------------------------------------------

#[test]
fn opacity_wraps_items_in_group_with_extgstate() {
    let html = r#"
        <div style="opacity:0.4;width:100px;height:40px;background:#ff0000">
            <p style="margin:0;color:#000000">Faded</p>
        </div>
    "#;
    let pdf = render(html);
    let ops = page_ops(&pdf);
    assert!(count_ops(&ops, "gs") >= 1, "opacity group should set an ExtGState");
    assert!(count_ops(&ops, "BT") >= 1, "text inside opacity group should still paint");

    let resources = page_resources(&pdf);
    let gs = resources
        .get(b"ExtGState")
        .ok()
        .and_then(|object| object.as_dict().ok())
        .expect("ExtGState resource dictionary");
    let mut found = false;
    for (_, value) in gs.iter() {
        if let Some(dict) = resolve(pdf.document(), value) {
            if let Ok(ca) = dict.get(b"ca") {
                let ca = match ca {
                    Object::Real(v) => *v as f32,
                    Object::Integer(v) => *v as f32,
                    _ => f32::NAN,
                };
                if approx(ca, 0.4, 0.02) {
                    found = true;
                }
            }
        }
    }
    assert!(found, "expected an ExtGState with ca ~= 0.4");
    assert!(pdf.extract_text().unwrap().contains("Faded"));
}

// ---------------------------------------------------------------------------
// linear / radial gradients
// ---------------------------------------------------------------------------

#[test]
fn linear_gradient_emits_shading_and_clips_to_rounded_box() {
    let html = r#"
        <div style="width:200px;height:60px;
                    background:linear-gradient(to right,#ff0000,#0000ff);
                    border-radius:6px"></div>
    "#;
    let pdf = render(html);
    let ops = page_ops(&pdf);
    assert_eq!(count_ops(&ops, "sh"), 1, "expected one shading paint (`sh`)");
    assert!(count_ops(&ops, "W") >= 1 && count_ops(&ops, "n") >= 1, "gradient should be clipped");
    assert!(count_ops(&ops, "c") >= 4, "rounded clip should use curves");

    let doc = pdf.document();
    let resources = page_resources(&pdf);
    let shadings = resources
        .get(b"Shading")
        .ok()
        .and_then(|object| object.as_dict().ok())
        .expect("Shading resource dictionary");
    let (_, shading_ref) = shadings.iter().next().expect("one shading");
    let shading = resolve(doc, shading_ref).expect("shading dictionary");
    assert_eq!(
        shading.get(b"ShadingType").unwrap(),
        &Object::Integer(2),
        "linear gradient uses axial shading type 2"
    );
    let coords = shading.get(b"Coords").unwrap().as_array().unwrap();
    assert_eq!(coords.len(), 4);
    let (x0, y0, x1, y1) = (num(&coords[0]), num(&coords[1]), num(&coords[2]), num(&coords[3]));
    assert!(x1 > x0 + 50.0, "`to right` gradient should run left->right: {x0}..{x1}");
    assert!(approx(y0, y1, 0.5), "horizontal gradient should keep constant y: {y0} vs {y1}");

    // Function: a stitching function with one exponential segment red -> blue.
    let function = resolve(doc, shading.get(b"Function").unwrap()).expect("function dict");
    assert_eq!(function.get(b"FunctionType").unwrap(), &Object::Integer(3));
    let functions = function.get(b"Functions").unwrap().as_array().unwrap();
    assert_eq!(functions.len(), 1);
    let segment = resolve(doc, &functions[0]).expect("segment function");
    let c0 = segment.get(b"C0").unwrap().as_array().unwrap();
    let c1 = segment.get(b"C1").unwrap().as_array().unwrap();
    assert!(approx(num(&c0[0]), 1.0, 0.01) && approx(num(&c0[2]), 0.0, 0.01));
    assert!(approx(num(&c1[0]), 0.0, 0.01) && approx(num(&c1[2]), 1.0, 0.01));
}

#[test]
fn radial_gradient_emits_radial_shading() {
    let html = r#"
        <div style="width:120px;height:120px;
                    background:radial-gradient(circle at center,#ffffff,#000000)"></div>
    "#;
    let pdf = render(html);
    let ops = page_ops(&pdf);
    assert_eq!(count_ops(&ops, "sh"), 1);
    let doc = pdf.document();
    let resources = page_resources(&pdf);
    let shadings = resources
        .get(b"Shading")
        .ok()
        .and_then(|object| object.as_dict().ok())
        .expect("Shading resource dictionary");
    let (_, shading_ref) = shadings.iter().next().unwrap();
    let shading = resolve(doc, shading_ref).unwrap();
    assert_eq!(shading.get(b"ShadingType").unwrap(), &Object::Integer(3));
    let coords = shading.get(b"Coords").unwrap().as_array().unwrap();
    assert_eq!(coords.len(), 6);
    assert!(num(&coords[5]) > 10.0, "radial radius should be positive");
}

// ---------------------------------------------------------------------------
// transform
// ---------------------------------------------------------------------------

#[test]
fn transform_translate_and_rotate_emit_cm_matrix() {
    // Pure translate around a zero origin: PDF cm = [1, 0, 0, 1, 15, -22.5].
    let html = r#"
        <div style="width:80px;height:40px;background:#00aa00;
                    transform:translate(20px,30px);transform-origin:0 0"></div>
    "#;
    let pdf = render(html);
    let ops = page_ops(&pdf);
    let cm = ops
        .iter()
        .find(|op| op.operator == "cm" && op.operands.len() == 6)
        .expect("transform should emit a cm operator");
    let values: Vec<f32> = cm.operands.iter().map(num).collect();
    assert!(approx(values[0], 1.0, 1e-3) && approx(values[1], 0.0, 1e-3));
    assert!(approx(values[2], 0.0, 1e-3) && approx(values[3], 1.0, 1e-3));
    assert!(approx(values[4], 15.0, 0.1), "e should be 20px * 0.75 = 15, got {}", values[4]);
    assert!(approx(values[5], -22.5, 0.1), "f should be -30px * 0.75 = -22.5, got {}", values[5]);

    // rotate(90deg) globally: PDF matrix linear part becomes [0, 1, 1, 0].
    let html = r#"
        <div style="width:100px;height:100px;background:#123456;transform:rotate(90deg)"></div>
    "#;
    let pdf = render(html);
    let ops = page_ops(&pdf);
    let cm = ops
        .iter()
        .find(|op| op.operator == "cm" && op.operands.len() == 6)
        .expect("rotation should emit a cm operator");
    let values: Vec<f32> = cm.operands.iter().map(num).collect();
    assert!(
        approx(values[0], 0.0, 1e-3)
            && approx(values[1], 1.0, 1e-3)
            && approx(values[2], 1.0, 1e-3)
            && approx(values[3], 0.0, 1e-3),
        "rotate(90deg) matrix should be [0,1,1,0], got {values:?}"
    );
}

// ---------------------------------------------------------------------------
// box-shadow / text-shadow
// ---------------------------------------------------------------------------

#[test]
fn box_shadow_offsets_shape_and_blur_emits_layers() {
    let html = r#"
        <div style="width:80px;height:30px;background:#ffffff;box-shadow:4px 6px 0 #ff0000"></div>
    "#;
    let pdf = render(html);
    let ops = page_ops(&pdf);
    let red_index = ops
        .iter()
        .position(|op| {
            op.operator == "rg"
                && op.operands.len() >= 3
                && approx(num(&op.operands[0]), 1.0, 0.01)
                && approx(num(&op.operands[1]), 0.0, 0.01)
                && approx(num(&op.operands[2]), 0.0, 0.01)
        })
        .expect("red shadow fill color");
    let white_index = ops
        .iter()
        .position(|op| {
            op.operator == "rg"
                && op.operands.len() >= 3
                && approx(num(&op.operands[0]), 1.0, 0.01)
                && approx(num(&op.operands[1]), 1.0, 0.01)
                && approx(num(&op.operands[2]), 1.0, 0.01)
        })
        .expect("white background fill color");
    assert!(red_index < white_index, "shadow must paint before the background");

    let red_rect = ops[red_index..]
        .iter()
        .find(|op| (op.operator == "re" || op.operator == "m") && !op.operands.is_empty())
        .unwrap();
    let white_rect = ops[white_index..]
        .iter()
        .find(|op| op.operator == "re")
        .unwrap();
    assert_eq!(red_rect.operator, "re");
    let red = (num(&red_rect.operands[0]), num(&red_rect.operands[1]));
    let white = (num(&white_rect.operands[0]), num(&white_rect.operands[1]));
    assert!(approx(red.0 - white.0, 3.0, 0.1), "x offset 4px -> 3pt, got {red:?} vs {white:?}");
    assert!(approx(red.1 - white.1, -4.5, 0.1), "y offset 6px down -> -4.5pt, got {red:?} vs {white:?}");

    // Blurred shadow emits layered translucent fills + ExtGState.
    let html = r#"
        <div style="width:80px;height:30px;box-shadow:0 0 10px rgba(0,0,0,0.5)"></div>
    "#;
    let pdf = render(html);
    let ops = page_ops(&pdf);
    assert!(count_ops(&ops, "gs") >= 3, "blur should paint several alpha layers");
    assert!(count_ops(&ops, "re") >= 3, "blur layers should paint several boxes");
}

#[test]
fn text_shadow_paints_shadow_pass_before_text() {
    let html = r#"
        <p style="margin:0;font-size:20px;color:#000000;text-shadow:3px 4px #ff0000">Hi</p>
    "#;
    let pdf = render(html);
    let ops = page_ops(&pdf);
    assert_eq!(count_ops(&ops, "BT"), 2, "expected shadow pass + main text pass");
    let red_index = ops
        .iter()
        .position(|op| {
            op.operator == "rg"
                && approx(num(&op.operands[0]), 1.0, 0.01)
                && approx(num(&op.operands[1]), 0.0, 0.01)
                && approx(num(&op.operands[2]), 0.0, 0.01)
        })
        .expect("shadow color");
    let black_index = ops
        .iter()
        .position(|op| {
            op.operator == "rg"
                && approx(num(&op.operands[0]), 0.0, 0.01)
                && approx(num(&op.operands[1]), 0.0, 0.01)
                && approx(num(&op.operands[2]), 0.0, 0.01)
        })
        .expect("text color");
    assert!(red_index < black_index, "shadow pass must come before main text");

    let tm: Vec<&Operation> = ops.iter().filter(|op| op.operator == "Tm").collect();
    assert_eq!(tm.len(), 2, "shadow and main text each position once");
    let shadow_pos = (num(&tm[0].operands[4]), num(&tm[0].operands[5]));
    let main_pos = (num(&tm[1].operands[4]), num(&tm[1].operands[5]));
    assert!(approx(shadow_pos.0 - main_pos.0, 2.25, 0.1), "x offset 3px = 2.25pt");
    assert!(approx(shadow_pos.1 - main_pos.1, -3.0, 0.1), "y offset 4px = -3pt");
}

// ---------------------------------------------------------------------------
// inline SVG
// ---------------------------------------------------------------------------

#[test]
fn inline_svg_draws_vector_paths_without_images_or_text() {
    let html = r##"
        <div>
            <svg width="100" height="40" viewBox="0 0 100 40">
                <rect x="0" y="0" width="100" height="40" fill="#123456"/>
                <circle cx="50" cy="20" r="10" fill="#ff0000" stroke="#000000" stroke-width="2"/>
            </svg>
        </div>
    "##;
    let pdf = render(html);
    let ops = page_ops(&pdf);
    assert!(count_ops(&ops, "f") >= 1, "svg fills should paint with `f`");
    assert!(count_ops(&ops, "S") >= 1, "svg stroke should paint with `S`");
    assert!(count_ops(&ops, "c") >= 4, "circle should turn into cubic curves");
    assert_eq!(count_ops(&ops, "Do"), 0, "inline svg must stay vector (no XObject images)");
    assert_eq!(count_ops(&ops, "BT"), 0, "inline svg has no text operators");

    let fills = find_color_ops(&ops, "rg");
    assert!(
        fills.iter().any(|c| approx(c[0], 0x12 as f32 / 255.0, 0.01)
            && approx(c[1], 0x34 as f32 / 255.0, 0.01)
            && approx(c[2], 0x56 as f32 / 255.0, 0.01)),
        "expected SVG rect fill #123456, got {fills:?}"
    );
    assert!(
        fills
            .iter()
            .any(|c| approx(c[0], 1.0, 0.01) && approx(c[1], 0.0, 0.01) && approx(c[2], 0.0, 0.01)),
        "expected SVG circle fill red, got {fills:?}"
    );
    let doc = pdf.document();
    assert!(
        !doc.objects.values().any(|object| {
            object
                .as_stream()
                .map(|stream| {
                    stream.dict.get(b"Subtype").ok()
                        == Some(&Object::Name(b"Image".to_vec()))
                })
                .unwrap_or(false)
        }),
        "inline svg should not rasterize into an image XObject"
    );
}
