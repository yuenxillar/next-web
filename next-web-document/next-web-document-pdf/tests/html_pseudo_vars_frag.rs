#![cfg(feature = "html")]

//! Tests for `::before` / `::after` pseudo elements, CSS custom properties
//! (`--var` / `var()`), `calc()` lengths and `orphans` / `widows` control.

use next_web_document_pdf::operations::text_layout::ExtractedTextSpan;
use next_web_document_pdf::{HtmlToPdfOptions, PdfProcessor};

fn render(html: &str) -> PdfProcessor {
    PdfProcessor::from_html(html, HtmlToPdfOptions::default()).expect("html should render")
}

fn page_text(pdf: &PdfProcessor, page: u32) -> String {
    pdf.extract_text_from_pages([page]).unwrap_or_default()
}

fn span(pdf: &PdfProcessor, needle: &str) -> ExtractedTextSpan {
    let layout = pdf.extract_text_layout().unwrap();
    layout
        .spans()
        .find(|span| span.text.contains(needle))
        .cloned()
        .unwrap_or_else(|| panic!("span containing {needle:?} missing; text: {}", layout.full_text()))
}

#[test]
fn pseudo_before_and_after_render_inline_on_the_same_line() {
    let pdf = render(
        r#"
        <style>
            @page { size: A5; margin: 20pt; }
            p { margin: 0; }
            p::before { content: "» "; color: #cc0000; font-weight: bold; }
            p::after { content: " (END)"; color: #336699; }
        </style>
        <p>BODY</p>
        "#,
    );
    let text = pdf.extract_text().unwrap();
    assert!(text.contains("»"), "before content missing: {text}");
    assert!(text.contains("BODY"), "body text missing: {text}");
    assert!(text.contains("(END)"), "after content missing: {text}");

    let star = span(&pdf, "»");
    let body = span(&pdf, "BODY");
    let end = span(&pdf, "(END)");

    // All three parts share one baseline and appear in before -> body -> after order.
    assert!(
        (star.y - body.y).abs() < 1.0 && (body.y - end.y).abs() < 1.0,
        "pseudo content should share the text line: star.y={} body.y={} end.y={}",
        star.y,
        body.y,
        end.y
    );
    assert!(
        star.x < body.x && body.x < end.x,
        "expected order star({}) < body({}) < end({})",
        star.x,
        body.x,
        end.x
    );
    assert!(
        (star.x - 20.0).abs() < 2.0,
        "before content should start at content left, x={}",
        star.x
    );
    // Pseudo element styles apply (red for ::before, blue for ::after).
    assert!(
        star.color.0 > 0.6 && star.color.1 < 0.35,
        "before colour should be reddish: {:?}",
        star.color
    );
    assert!(
        end.color.2 > 0.45 && end.color.0 < 0.4,
        "after colour should be bluish: {:?}",
        end.color
    );
}

#[test]
fn css_variables_resolve_and_inherit_into_children_and_pseudo_content() {
    let pdf = render(
        r#"
        <style>
            @page { size: A5; margin: 20pt; }
            body { --pad: 30px; --label: "» "; }
            p { margin: 0; }
            .card { --accent: #cc3300; padding-left: var(--pad); color: var(--accent); }
            .card p::before { content: var(--label); }
            .fallback { color: var(--missing, #009900); }
        </style>
        <div class="card"><p>CARD TEXT</p></div>
        <p class="fallback">FALLBACK TEXT</p>
        "#,
    );
    let text = pdf.extract_text().unwrap();
    assert!(text.contains("»"), "var() inside ::before content missing: {text}");

    let card = span(&pdf, "CARD TEXT");
    // padding-left: var(--pad) = 30px = 22.5pt; before content adds the "» " prefix.
    assert!(
        card.x > 42.0,
        "padding-left via var(--pad) should push text right of 42.5pt, x={}",
        card.x
    );
    // --accent inherited by the nested <p> via the .card block.
    assert!(
        card.color.0 > 0.6 && card.color.1 < 0.35 && card.color.2 < 0.3,
        "var(--accent) colour expected (#cc3300), got {:?}",
        card.color
    );
    // var() fallback value used when the variable is undefined.
    let fallback = span(&pdf, "FALLBACK TEXT");
    assert!(
        fallback.color.1 > 0.5 && fallback.color.0 < 0.3,
        "var fallback colour expected (#009900), got {:?}",
        fallback.color
    );
}

#[test]
fn calc_width_and_margin_are_resolved() {
    let pdf = render(
        r#"
        <style>
            @page { size: A5; margin: 20pt; }
            p { margin: 0; }
            .box { width: calc(100% - 60px); }
            .box p { text-align: right; }
        </style>
        <div class="box"><p>RIGHT EDGE</p></div>
        <div style="margin-left: calc(20px + 10pt);">CALC MARGIN</div>
        "#,
    );
    // A5: 419.53pt wide, margins 20pt each => content width 379.53pt = 506.04px.
    // .box width = 100% - 60px = 446.04px = 334.53pt => right edge at 20 + 334.53 = 354.53pt.
    let right = span(&pdf, "RIGHT EDGE");
    let right_edge = right.x + right.width;
    assert!(
        (right_edge - 354.53).abs() < 4.0,
        "calc width right edge={right_edge} (expected ~354.53)"
    );

    // margin-left: calc(20px + 10pt) = 15pt + 10pt = 25pt => x = 20 + 25 = 45pt.
    let margin = span(&pdf, "CALC MARGIN");
    assert!(
        (margin.x - 45.0).abs() < 3.0,
        "calc margin x={} (expected ~45)",
        margin.x
    );
}

#[test]
fn orphans_avoid_stranding_a_single_line_at_page_bottom() {
    // A4 content height = 745.89pt = 994.52px. Line height fixed at 20px.
    // filler 972px leaves 22.52px: only one 20px line fits (< orphans: 2) => whole
    // paragraph moves to page 2.
    let pdf = render(
        r#"
        <style>
            @page { size: A4; margin: 48pt; }
            p { margin: 0; line-height: 20px; }
        </style>
        <div style="height: 972px; background: #eeeeee;"></div>
        <p>LINE1<br>LINE2<br>LINE3<br>LINE4<br>LINE5</p>
        "#,
    );
    let first = page_text(&pdf, 1);
    let second = page_text(&pdf, 2);
    assert!(
        !first.contains("LINE1"),
        "paragraph should not start on page 1 with only one line: {first}"
    );
    assert!(second.contains("LINE1"), "paragraph should move to page 2: {second}");
    assert!(second.contains("LINE5"), "all lines should stay together on page 2: {second}");
}

#[test]
fn widows_keep_at_least_two_lines_on_the_next_page() {
    // filler 912px leaves 82.52px: four 20px lines fit, one would be stranded
    // (widows: 2) => only 3 lines stay and 2 move to page 2.
    let pdf = render(
        r#"
        <style>
            @page { size: A4; margin: 48pt; }
            p { margin: 0; line-height: 20px; }
        </style>
        <div style="height: 912px; background: #eeeeee;"></div>
        <p>LINE1<br>LINE2<br>LINE3<br>LINE4<br>LINE5</p>
        "#,
    );
    let first = page_text(&pdf, 1);
    let second = page_text(&pdf, 2);
    assert!(first.contains("LINE3"), "three lines should remain on page 1: {first}");
    assert!(
        !first.contains("LINE4"),
        "fourth line must move to page 2 to satisfy widows: {first}"
    );
    assert!(second.contains("LINE4"), "page 2 should start with LINE4: {second}");
    assert!(second.contains("LINE5"), "page 2 should contain LINE5: {second}");
}
