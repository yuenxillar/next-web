//! Inline `<svg>` vector graphics.
//!
//! Inline SVG elements are parsed with `usvg` into a small display list of
//! vector paths that the PDF painter emits as native PDF path operators
//! (`m`/`l`/`c`/`h` + `f`/`S`). Gradients, patterns and text inside inline SVG
//! are currently skipped (solid fills/strokes only).

/// A vector graphic positioned inside the document flow (CSS pixels).
#[derive(Debug, Clone)]
pub struct VectorGraphic {
    pub width: f32,
    pub height: f32,
    pub shapes: Vec<VectorShape>,
}

/// One painted path.
#[derive(Debug, Clone)]
pub struct VectorShape {
    /// Path commands in pixels relative to the graphic's top-left corner.
    pub path: Vec<VectorCmd>,
    pub fill: Option<crate::html::color::Color>,
    pub stroke: Option<crate::html::color::Color>,
    pub stroke_width: f32,
    pub even_odd: bool,
}

/// A path command in CSS pixel coordinates (relative to the graphic origin).
#[derive(Debug, Clone, Copy)]
pub enum VectorCmd {
    MoveTo(f32, f32),
    LineTo(f32, f32),
    CubicTo(f32, f32, f32, f32, f32, f32),
    Close,
}

impl VectorGraphic {
    /// Return a copy scaled to `width` x `height` pixels.
    pub fn scaled_to(&self, width: f32, height: f32) -> Self {
        if self.width <= 0.0 || self.height <= 0.0 {
            return self.clone();
        }
        let sx = width / self.width;
        let sy = height / self.height;
        let shapes = self
            .shapes
            .iter()
            .map(|shape| {
                let path = shape
                    .path
                    .iter()
                    .map(|cmd| match *cmd {
                        VectorCmd::MoveTo(x, y) => VectorCmd::MoveTo(x * sx, y * sy),
                        VectorCmd::LineTo(x, y) => VectorCmd::LineTo(x * sx, y * sy),
                        VectorCmd::CubicTo(x1, y1, x2, y2, x, y) => {
                            VectorCmd::CubicTo(x1 * sx, y1 * sy, x2 * sx, y2 * sy, x * sx, y * sy)
                        }
                        VectorCmd::Close => VectorCmd::Close,
                    })
                    .collect();
                VectorShape {
                    path,
                    fill: shape.fill,
                    stroke: shape.stroke,
                    stroke_width: shape.stroke_width * (sx + sy) * 0.5,
                    even_odd: shape.even_odd,
                }
            })
            .collect();
        VectorGraphic {
            width,
            height,
            shapes,
        }
    }
}

/// Parse an inline `<svg>...</svg>` fragment into a vector display list.
///
/// Returns `None` when the `svg` feature is disabled or the markup fails to parse.
pub fn parse_inline_svg(markup: &str) -> Option<VectorGraphic> {
    parse_inline_svg_impl(markup)
}

#[cfg(feature = "svg")]
fn parse_inline_svg_impl(markup: &str) -> Option<VectorGraphic> {
    let options = usvg::Options::default();
    let tree = usvg::Tree::from_str(markup, &options).ok()?;
    let size = tree.size();
    let width = size.width();
    let height = size.height();
    if width <= 0.0 || height <= 0.0 {
        return None;
    }
    let mut shapes = Vec::new();
    collect_group(tree.root(), 1.0, 1.0, &mut shapes);
    if shapes.is_empty() {
        return None;
    }
    Some(VectorGraphic {
        width,
        height,
        shapes,
    })
}

#[cfg(not(feature = "svg"))]
fn parse_inline_svg_impl(_markup: &str) -> Option<VectorGraphic> {
    None
}

#[cfg(feature = "svg")]
fn collect_group(group: &usvg::Group, sx: f32, sy: f32, out: &mut Vec<VectorShape>) {
    for node in group.children() {
        match node {
            usvg::Node::Group(child) => collect_group(child, sx, sy, out),
            usvg::Node::Path(path) => {
                if !path.is_visible() {
                    continue;
                }
                let fill = path
                    .fill()
                    .and_then(|fill| paint_color(fill.paint(), fill.opacity().get()));
                let even_odd = path
                    .fill()
                    .map(|fill| matches!(fill.rule(), usvg::FillRule::EvenOdd))
                    .unwrap_or(false);
                let stroke_info = path.stroke().and_then(|stroke| {
                    let color = paint_color(stroke.paint(), stroke.opacity().get())?;
                    Some((color, stroke.width().get()))
                });
                if fill.is_none() && stroke_info.is_none() {
                    continue;
                }
                let abs = path.abs_transform();
                let mut commands = Vec::new();
                let mut current = (0.0f32, 0.0f32);
                let mut subpath_start = (0.0f32, 0.0f32);
                for segment in path.data().segments() {
                    match segment {
                        tiny_skia_path::PathSegment::MoveTo(point) => {
                            let (x, y) = map_point(&abs, point.x, point.y, sx, sy);
                            current = (x, y);
                            subpath_start = (x, y);
                            commands.push(VectorCmd::MoveTo(x, y));
                        }
                        tiny_skia_path::PathSegment::LineTo(point) => {
                            let (x, y) = map_point(&abs, point.x, point.y, sx, sy);
                            current = (x, y);
                            commands.push(VectorCmd::LineTo(x, y));
                        }
                        tiny_skia_path::PathSegment::QuadTo(c1, end) => {
                            let (px, py) = current;
                            let (c1x, c1y) = map_point(&abs, c1.x, c1.y, sx, sy);
                            let (ex, ey) = map_point(&abs, end.x, end.y, sx, sy);
                            let c2x = ex + 2.0 / 3.0 * (c1x - ex);
                            let c2y = ey + 2.0 / 3.0 * (c1y - ey);
                            let cp1x = px + 2.0 / 3.0 * (c1x - px);
                            let cp1y = py + 2.0 / 3.0 * (c1y - py);
                            current = (ex, ey);
                            commands.push(VectorCmd::CubicTo(cp1x, cp1y, c2x, c2y, ex, ey));
                        }
                        tiny_skia_path::PathSegment::CubicTo(c1, c2, end) => {
                            let (c1x, c1y) = map_point(&abs, c1.x, c1.y, sx, sy);
                            let (c2x, c2y) = map_point(&abs, c2.x, c2.y, sx, sy);
                            let (ex, ey) = map_point(&abs, end.x, end.y, sx, sy);
                            current = (ex, ey);
                            commands.push(VectorCmd::CubicTo(c1x, c1y, c2x, c2y, ex, ey));
                        }
                        tiny_skia_path::PathSegment::Close => {
                            current = subpath_start;
                            commands.push(VectorCmd::Close);
                        }
                    }
                }
                if commands.is_empty() {
                    continue;
                }
                // Scale factor for stroke widths: map a unit vector through the transform.
                let (ox, oy) = map_point(&abs, 0.0, 0.0, sx, sy);
                let (ux, uy) = map_point(&abs, 1.0, 0.0, sx, sy);
                let (vx, vy) = map_point(&abs, 0.0, 1.0, sx, sy);
                let scale_a = ((ux - ox).powi(2) + (uy - oy).powi(2)).sqrt();
                let scale_b = ((vx - ox).powi(2) + (vy - oy).powi(2)).sqrt();
                let stroke_scale = (scale_a + scale_b) * 0.5;
                out.push(VectorShape {
                    path: commands,
                    fill,
                    stroke: stroke_info.map(|(color, _)| color),
                    stroke_width: stroke_info
                        .map(|(_, width)| width * stroke_scale)
                        .unwrap_or(0.0)
                        .max(0.2),
                    even_odd,
                });
            }
            _ => {}
        }
    }
}

#[cfg(feature = "svg")]
fn map_point(
    transform: &usvg::Transform,
    x: f32,
    y: f32,
    scale_x: f32,
    scale_y: f32,
) -> (f32, f32) {
    let mut point = usvg::tiny_skia_path::Point::from_xy(x, y);
    transform.map_point(&mut point);
    (point.x * scale_x, point.y * scale_y)
}

#[cfg(feature = "svg")]
fn paint_color(paint: &usvg::Paint, opacity: f32) -> Option<crate::html::color::Color> {
    match paint {
        usvg::Paint::Color(color) => {
            let alpha = (opacity.clamp(0.0, 1.0) * 255.0).round() as u8;
            Some(crate::html::color::Color::rgba(
                color.red, color.green, color.blue, alpha,
            ))
        }
        _ => None,
    }
}
