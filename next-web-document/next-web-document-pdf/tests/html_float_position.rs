#![cfg(feature = "html")]

//! Tests for `float` / `clear` and `position` (relative / absolute / fixed).

use next_web_document_pdf::operations::text_layout::ExtractedTextSpan;
use next_web_document_pdf::{HtmlToPdfOptions, PdfProcessor};

const PNG_1X1: &str = "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mP8z8BQDwAEhQGAhKmMIQAAAABJRU5ErkJggg==";

fn render(html: &str) -> PdfProcessor {
    PdfProcessor::from_html(html, HtmlToPdfOptions::default()).expect("html should render")
}

fn span(pdf: &PdfProcessor, needle: &str) -> ExtractedTextSpan {
    let layout = pdf.extract_text_layout().unwrap();
    layout
        .spans()
        .find(|span| span.text.contains(needle))
        .cloned()
        .unwrap_or_else(|| panic!("span containing {needle:?} missing; text: {}", layout.full_text()))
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

#[test]
fn float_left_box_and_text_avoids_it_then_clear_moves_below() {
    let pdf = render(
        r#"
        <style>
            @page { size: A5; margin: 20pt; }
            .badge { float: left; width: 60px; height: 40px; background: #336699; }
            p { margin: 0; }
        </style>
        <div class="badge">BOX</div>
        <p>AFTER FLOAT TEXT</p>
        <div style="clear: both;">CLEARED</div>
        "#,
    );
    let badge = span(&pdf, "BOX");
    let text = span(&pdf, "AFTER FLOAT TEXT");
    let cleared = span(&pdf, "CLEARED");

    assert!(
        (badge.x - 20.0).abs() < 3.0,
        "float box should sit at content left (20pt), x={}",
        badge.x
    );
    // Float occupies 60px = 45pt; the following paragraph starts beside it (+ 8px gap = 6pt).
    assert!(
        (text.x - 71.0).abs() < 4.0,
        "paragraph text should avoid the float, x={} (expected ~71)",
        text.x
    );
    // `clear: both` pushes the next block below the 40px (30pt) float.
    assert!(
        cleared.y < badge.y - 25.0,
        "cleared block should sit below the float: cleared.y={} badge.y={}",
        cleared.y,
        badge.y
    );
}

#[test]
fn float_right_and_stacked_floats_on_same_side() {
    let pdf = render(
        r#"
        <style>
            @page { size: A5; margin: 20pt; }
            p { margin: 0; }
        </style>
        <div style="float: right; width: 60px; height: 30px; background: #993333;">RB</div>
        <p>LEFT FLOW TEXT</p>
        <div style="clear: both;"></div>
        <div style="float: left; width: 50px; height: 30px; background: #339933;">F1</div>
        <div style="float: left; width: 50px; height: 30px; background: #333399;">F2</div>
        <p>BESIDE BOTH</p>
        "#,
    );
    let rb = span(&pdf, "RB");
    // Right float: x = 419.53 - 20 - 45 = 354.53pt
    assert!((rb.x - 354.5).abs() < 4.0, "right float x={} (expected ~354.5)", rb.x);

    let flow = span(&pdf, "LEFT FLOW TEXT");
    assert!(
        (flow.x - 20.0).abs() < 3.0,
        "text without a left float stays at the content left, x={}",
        flow.x
    );

    let f1 = span(&pdf, "F1");
    let f2 = span(&pdf, "F2");
    assert!((f1.x - 20.0).abs() < 3.0, "F1.x={}", f1.x);
    // F2 stacks beside F1: 20 + 50px(37.5pt) = 57.5pt
    assert!((f2.x - 57.5).abs() < 3.5, "F2.x={} (expected ~57.5)", f2.x);

    let beside = span(&pdf, "BESIDE BOTH");
    // Beside two 50px floats: 20 + 75pt + gap 6pt = 101pt
    assert!(
        (beside.x - 101.0).abs() < 5.0,
        "BESIDE BOTH.x={} (expected ~101)",
        beside.x
    );
}

#[test]
fn float_image_reserves_space_for_following_text() {
    let html = format!(
        r#"
        <style>@page {{ size: A5; margin: 20pt; }} p {{ margin: 0; }}</style>
        <img src="data:image/png;base64,{PNG_1X1}" style="float: left; width: 40px; height: 40px;">
        <p>NEXT TO IMAGE</p>
        "#
    );
    let pdf = render(&html);
    let text = span(&pdf, "NEXT TO IMAGE");
    // Float width 40px = 30pt + gap 6pt => x ≈ 56pt
    assert!((text.x - 56.0).abs() < 4.0, "text.x={} (expected ~56)", text.x);
    assert!(
        has_image_xobject(pdf.document()),
        "floated image should be embedded as an XObject"
    );
}

#[test]
fn position_relative_shifts_visually_without_moving_flow() {
    let base = render(
        r#"<style>@page { size: A5; margin: 20pt; } p { margin: 0; }</style>
        <div style="height: 40px;">MOVED</div>
        <p>FOLLOWING</p>"#,
    );
    let shifted = render(
        r#"<style>@page { size: A5; margin: 20pt; } p { margin: 0; }</style>
        <div style="position: relative; top: 20px; left: 30px; height: 40px;">MOVED</div>
        <p>FOLLOWING</p>"#,
    );
    let base_rel = span(&base, "MOVED");
    let rel = span(&shifted, "MOVED");
    // left: 30px = 22.5pt
    let dx = rel.x - base_rel.x;
    assert!((dx - 22.5).abs() < 1.5, "relative left shift dx={dx} (expected 22.5)");
    // top: 20px = 15pt downward => PDF y decreases by 15
    let dy = base_rel.y - rel.y;
    assert!((dy - 15.0).abs() < 1.5, "relative top shift dy={dy} (expected 15)");

    // Subsequent flow is untouched by a relative offset.
    let base_after = span(&base, "FOLLOWING");
    let after = span(&shifted, "FOLLOWING");
    assert!(
        (after.x - base_after.x).abs() < 0.5 && (after.y - base_after.y).abs() < 0.5,
        "flow after relative block must not move: base=({},{}) shifted=({},{})",
        base_after.x,
        base_after.y,
        after.x,
        after.y
    );
}

#[test]
fn position_absolute_uses_page_content_area_and_leaves_flow_untouched() {
    let pdf = render(
        r#"
        <style>@page { size: A5; margin: 20pt; } p { margin: 0; }</style>
        <p>FLOW FIRST</p>
        <div style="position: absolute; top: 100px; right: 40px; width: 120px; height: 50px; background: #ffcc00;">
            ABS BOX
        </div>
        "#,
    );
    let flow = span(&pdf, "FLOW FIRST");
    let abs = span(&pdf, "ABS BOX");
    // right: 40px = 30pt, width 120px = 90pt => x = 419.53 - 20 - 30 - 90 = 279.53pt
    assert!((abs.x - 279.5).abs() < 4.0, "abs.x={} (expected ~279.5)", abs.x);
    assert!(
        (flow.x - 20.0).abs() < 3.0,
        "in-flow text stays at content left, x={}",
        flow.x
    );
    // top: 100px = 75pt below the content top => PDF y well below the flow line
    assert!(
        abs.y < flow.y - 40.0,
        "abs.y={} should be far below flow.y={}",
        abs.y,
        flow.y
    );
    assert_eq!(
        pdf.page_count(),
        1,
        "absolute box must not push the flow to another page"
    );
}

#[test]
fn position_absolute_inside_relative_ancestor() {
    let pdf = render(
        r#"
        <style>@page { size: A5; margin: 20pt; } p { margin: 0; }</style>
        <div style="position: relative; margin-left: 100pt; width: 200pt; height: 120pt; border: 1px solid #000;">
            <div style="position: absolute; top: 10pt; left: 20pt; width: 50pt; height: 20pt; background: #eeeeee;">
                INSIDE
            </div>
            <p>PARENT FLOW</p>
        </div>
        "#,
    );
    let parent_text = span(&pdf, "PARENT FLOW");
    let inside = span(&pdf, "INSIDE");
    // Ancestor border box starts at 20 + 100 = 120pt; content x = 120 + 0.75pt border.
    // Absolute left: 20pt => ~140.75pt
    assert!(
        (inside.x - 140.75).abs() < 3.0,
        "inside.x={} (expected ~140.75)",
        inside.x
    );
    assert!(
        (parent_text.x - 120.75).abs() < 3.0,
        "parent flow x={} (expected ~120.75)",
        parent_text.x
    );
    // Absolute top 10pt below the ancestor content top; the first flow line sits at the top.
    let dy = parent_text.y - inside.y;
    assert!(
        dy > 5.0 && dy < 22.0,
        "absolute box should be ~10pt below the flow line, dy={dy}"
    );
}
