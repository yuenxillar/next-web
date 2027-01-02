use image::{Rgba, RgbaImage};
use rusttype::{Font, Scale, point};

use crate::{
    PdfResult,
    error::pdf_error::PdfError,
    operations::word_to_pdf::{
        ParsedWordDocument, RunStyle, WordBlock, WordRun, WordToPdfOptions,
    },
};

#[derive(Debug, Clone)]
struct StyledToken {
    text: String,
    style: RunStyle,
    font_size_px: f32,
}

#[derive(Debug, Clone, Default)]
struct LayoutLine {
    segments: Vec<StyledToken>,
    width_px: f32,
    max_font_px: f32,
}

impl LayoutLine {
    fn new() -> Self {
        Self::default()
    }

    fn is_empty(&self) -> bool {
        self.segments.is_empty()
    }

    fn push(&mut self, token: StyledToken, width_px: f32, font_size_px: f32) {
        self.width_px += width_px;
        self.max_font_px = self.max_font_px.max(font_size_px);
        self.segments.push(token);
    }
}

pub(crate) fn layout_document_pages(
    document: &ParsedWordDocument,
    font: &Font<'_>,
    options: &WordToPdfOptions,
) -> PdfResult<Vec<RgbaImage>> {
    let scale_factor = 2.0f32;
    let (page_width_pt, page_height_pt) = options.page_size.dimensions_pt();
    let page_width_px = (page_width_pt * scale_factor).round().max(1.0) as u32;
    let page_height_px = (page_height_pt * scale_factor).round().max(1.0) as u32;
    let margin_px = (options.margin_pt * scale_factor).round().max(0.0);
    let max_width_px = (page_width_px as f32 - margin_px * 2.0).max(1.0);
    let bottom_limit_px = page_height_px as f32 - margin_px;

    let mut pages = vec![new_page_image(page_width_px, page_height_px)];
    let mut page_index = 0usize;
    let mut cursor_y = margin_px;

    for block in &document.blocks {
        match block {
            WordBlock::PageBreak => {
                page_index += 1;
                pages.push(new_page_image(page_width_px, page_height_px));
                cursor_y = margin_px;
            }
            WordBlock::Paragraph(runs) => {
                let lines = layout_paragraph_lines(runs, font, max_width_px, scale_factor, options);

                if lines.is_empty() {
                    let blank_height =
                        (options.font_size_pt * options.line_height * scale_factor).max(1.0);
                    if cursor_y + blank_height > bottom_limit_px {
                        page_index += 1;
                        pages.push(new_page_image(page_width_px, page_height_px));
                        cursor_y = margin_px;
                    }
                    cursor_y += blank_height;
                    continue;
                }

                for line in lines {
                    let line_height_px = (line.max_font_px * options.line_height).max(1.0);
                    if cursor_y + line_height_px > bottom_limit_px {
                        page_index += 1;
                        pages.push(new_page_image(page_width_px, page_height_px));
                        cursor_y = margin_px;
                    }

                    let page = pages.get_mut(page_index).ok_or_else(|| {
                        PdfError::WordConversionFailed(
                            "failed to allocate target page image".to_string(),
                        )
                    })?;

                    draw_layout_line(page, font, margin_px, cursor_y, &line);
                    cursor_y += line_height_px;
                }

                cursor_y += (options.font_size_pt * scale_factor * 0.35).max(2.0);
            }
        }
    }

    Ok(pages)
}

fn layout_paragraph_lines(
    runs: &[WordRun],
    font: &Font<'_>,
    max_width_px: f32,
    scale_factor: f32,
    options: &WordToPdfOptions,
) -> Vec<LayoutLine> {
    let mut lines = Vec::new();
    let mut current = LayoutLine::new();

    for run in runs {
        for token_text in tokenize_run_text(&run.text) {
            if token_text == "\n" {
                lines.push(std::mem::take(&mut current));
                continue;
            }

            if token_text.trim().is_empty() && current.is_empty() {
                continue;
            }

            let font_size_px =
                (run.style.font_size_pt.max(options.font_size_pt) * scale_factor).max(1.0);
            let token_width = measure_text_width(font, &token_text, font_size_px);

            if !current.is_empty()
                && !token_text.trim().is_empty()
                && current.width_px + token_width > max_width_px
            {
                lines.push(std::mem::take(&mut current));
            }

            if token_width > max_width_px {
                for part in split_token_to_fit(font, &token_text, font_size_px, max_width_px) {
                    if !current.is_empty()
                        && !part.trim().is_empty()
                        && current.width_px + measure_text_width(font, &part, font_size_px)
                            > max_width_px
                    {
                        lines.push(std::mem::take(&mut current));
                    }
                    if current.is_empty() && part.trim().is_empty() {
                        continue;
                    }
                    let part_width = measure_text_width(font, &part, font_size_px);
                    current.push(
                        StyledToken {
                            text: part,
                            style: run.style,
                            font_size_px,
                        },
                        part_width,
                        font_size_px,
                    );
                }
                continue;
            }

            if current.is_empty() && token_text.trim().is_empty() {
                continue;
            }

            current.push(
                StyledToken {
                    text: token_text,
                    style: run.style,
                    font_size_px,
                },
                token_width,
                font_size_px,
            );
        }
    }

    if !current.is_empty() {
        lines.push(current);
    }

    lines
}

fn tokenize_run_text(text: &str) -> Vec<String> {
    let mut tokens = Vec::new();
    let mut current = String::new();
    let mut current_kind: Option<bool> = None;

    for ch in text.chars() {
        if ch == '\n' {
            if !current.is_empty() {
                tokens.push(std::mem::take(&mut current));
            }
            current_kind = None;
            tokens.push("\n".to_string());
            continue;
        }

        let is_whitespace = ch.is_whitespace();
        match current_kind {
            Some(kind) if kind == is_whitespace => current.push(ch),
            Some(_) => {
                tokens.push(std::mem::take(&mut current));
                current.push(ch);
                current_kind = Some(is_whitespace);
            }
            None => {
                current.push(ch);
                current_kind = Some(is_whitespace);
            }
        }
    }

    if !current.is_empty() {
        tokens.push(current);
    }

    tokens
}

fn split_token_to_fit(
    font: &Font<'_>,
    token: &str,
    font_size_px: f32,
    max_width_px: f32,
) -> Vec<String> {
    let mut parts = Vec::new();
    let mut current = String::new();

    for ch in token.chars() {
        current.push(ch);
        if measure_text_width(font, &current, font_size_px) > max_width_px
            && current.chars().count() > 1
        {
            let last = current.pop().unwrap_or_default();
            if !current.is_empty() {
                parts.push(std::mem::take(&mut current));
            }
            current.push(last);
        }
    }

    if !current.is_empty() {
        parts.push(current);
    }

    parts
}

fn measure_text_width(font: &Font<'_>, text: &str, font_size_px: f32) -> f32 {
    let scale = Scale::uniform(font_size_px);
    let mut width = 0.0f32;

    for ch in text.chars() {
        if ch == '\t' {
            width += measure_text_width(font, "    ", font_size_px);
            continue;
        }

        let glyph = font.glyph(ch).scaled(scale);
        width += glyph.h_metrics().advance_width;
    }

    width
}

fn draw_layout_line(
    image: &mut RgbaImage,
    font: &Font<'_>,
    start_x: f32,
    top_y: f32,
    line: &LayoutLine,
) {
    let mut cursor_x = start_x;

    for segment in &line.segments {
        let font_size_px = segment.font_size_px.max(1.0);
        let scale = Scale::uniform(font_size_px);
        let v_metrics = font.v_metrics(scale);
        let baseline = top_y + v_metrics.ascent;
        let display_text = segment.text.replace('\t', "    ");

        draw_text_segment(
            image,
            font,
            &display_text,
            cursor_x,
            baseline,
            segment.style,
            font_size_px,
        );

        let segment_width = measure_text_width(font, &display_text, font_size_px);
        if segment.style.underline && !segment.text.trim().is_empty() {
            let underline_y = (baseline + font_size_px * 0.08).round() as i32;
            draw_horizontal_line(
                image,
                cursor_x.round() as i32,
                underline_y,
                (cursor_x + segment_width).round() as i32,
            );
        }

        cursor_x += segment_width;
    }
}

fn draw_text_segment(
    image: &mut RgbaImage,
    font: &Font<'_>,
    text: &str,
    x: f32,
    baseline: f32,
    style: RunStyle,
    font_size_px: f32,
) {
    let scale = Scale::uniform(font_size_px);
    let glyphs: Vec<_> = font.layout(text, scale, point(x, baseline)).collect();

    for glyph in glyphs {
        if let Some(bounds) = glyph.pixel_bounding_box() {
            glyph.draw(|gx, gy, coverage| {
                let mut target_x = gx as i32 + bounds.min.x;
                let target_y = gy as i32 + bounds.min.y;

                if style.italic {
                    let slant = ((bounds.max.y - target_y) as f32 * 0.18).round() as i32;
                    target_x += slant;
                }

                blend_pixel(image, target_x, target_y, coverage);

                if style.bold {
                    blend_pixel(image, target_x + 1, target_y, coverage);
                }
            });
        }
    }
}

fn blend_pixel(image: &mut RgbaImage, x: i32, y: i32, coverage: f32) {
    if x < 0 || y < 0 {
        return;
    }

    let x = x as u32;
    let y = y as u32;
    if x >= image.width() || y >= image.height() {
        return;
    }

    let alpha = (coverage.clamp(0.0, 1.0) * 255.0).round() as u8;
    let pixel = image.get_pixel_mut(x, y);
    let shade = 255u8.saturating_sub(alpha);
    pixel.0[0] = pixel.0[0].min(shade);
    pixel.0[1] = pixel.0[1].min(shade);
    pixel.0[2] = pixel.0[2].min(shade);
    pixel.0[3] = 255;
}

fn draw_horizontal_line(image: &mut RgbaImage, x1: i32, y: i32, x2: i32) {
    for x in x1.min(x2)..=x1.max(x2) {
        blend_pixel(image, x, y, 1.0);
    }
}

fn new_page_image(width: u32, height: u32) -> RgbaImage {
    RgbaImage::from_pixel(width, height, Rgba([255, 255, 255, 255]))
}
