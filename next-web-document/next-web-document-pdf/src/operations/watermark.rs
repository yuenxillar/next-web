use std::{
    fs,
    path::{Path, PathBuf},
};

use image::{DynamicImage, GenericImageView, Rgba, RgbaImage};
use lopdf::content::Operation;
use lopdf::{Dictionary, Document, Object, ObjectId};
use rusttype::{Font, Scale, point};

use crate::{
    PdfResult,
    core::{
        content::{add_extgstate_opacity, append_operations, register_resource, unique_resource_name},
        page::{page_ids, page_media_box, page_resources, set_page_resources},
        xobject::add_dynamic_image,
    },
    error::pdf_error::PdfError,
    operation::PdfOperation,
};

/// Watermark operation configuration.
pub struct PdfWatermarkOperation {
    /// Watermark payload.
    pub content: WatermarkType,
    /// Placement strategy.
    pub layout: WatermarkLayout,
    /// Rotation angle in degrees.
    pub angle: f64,
    /// Global opacity in the range [0.0, 1.0].
    pub opacity: f32,
    /// Legacy field kept for backwards compatibility. Positioning is controlled by `layout`.
    pub offset: (f64, f64),
}

impl PdfOperation<()> for PdfWatermarkOperation {
    fn execute(self, doc: &mut Document) -> PdfResult<()> {
        let gs_id = add_extgstate_opacity(doc, self.opacity);
        let prepared = PreparedWatermark::prepare(doc, &self.content)?;

        for (_, page_id) in page_ids(doc) {
            let media_box = page_media_box(doc, page_id)?;
            let mut resources = page_resources(doc, page_id)?;

            let gs_name = unique_resource_name(&resources, "ExtGState", "WsGS");
            register_resource(
                &mut resources,
                "ExtGState",
                &gs_name,
                Object::Reference(gs_id),
            );
            let names = prepared.register_resources(&mut resources);
            set_page_resources(doc, page_id, resources)?;

            let coordinates = self.layout.resolve_points(
                media_box.width,
                media_box.height,
                prepared.width,
                prepared.height,
            );

            let angle_rad = self.angle.to_radians();
            let c = angle_rad.cos();
            let s = angle_rad.sin();
            let mut operations = Vec::new();

            for (cx, cy) in coordinates {
                operations.push(Operation::new("q", vec![]));
                operations.push(Operation::new(
                    "gs",
                    vec![Object::Name(gs_name.as_bytes().to_vec())],
                ));
                operations.push(Operation::new(
                    "cm",
                    vec![
                        c.into(),
                        s.into(),
                        (-s).into(),
                        c.into(),
                        cx.into(),
                        cy.into(),
                    ],
                ));

                prepared.append_operations(&mut operations, &names);
                operations.push(Operation::new("Q", vec![]));
            }

            append_operations(doc, page_id, operations)?;
        }

        Ok(())
    }
}

#[derive(Debug, Clone)]
struct PreparedWatermark {
    width: f64,
    height: f64,
    kind: PreparedWatermarkKind,
}

#[derive(Debug, Clone)]
enum PreparedWatermarkKind {
    StandardText {
        content: String,
        font_name: String,
        font_size: f32,
        color_rgb: (f32, f32, f32),
    },
    Image {
        object_id: ObjectId,
    },
}

/// Resource names chosen for one page (resources are page scoped in PDF).
#[derive(Debug, Clone, Default)]
struct PreparedNames {
    font: Option<String>,
    image: Option<String>,
}

impl PreparedWatermark {
    fn prepare(doc: &mut Document, content: &WatermarkType) -> PdfResult<Self> {
        match content {
            WatermarkType::Text {
                content,
                font_name,
                font_path,
                font_size,
                color_rgb,
            } => {
                // Non-Latin text cannot be encoded with the standard Type1 fonts used by the
                // text path; transparently render it to an image with a font file instead.
                let fallback_font = if font_path.is_none() && !content.is_ascii() {
                    find_fallback_font()
                } else {
                    None
                };

                if let Some(font_path) = font_path.as_deref().or(fallback_font.as_deref()) {
                    let rendered =
                        render_text_to_image(font_path, content, *font_size, *color_rgb)?;
                    let (width, height) = rendered.dimensions();
                    let object_id = add_dynamic_image(doc, &rendered);
                    Ok(Self {
                        width: f64::from(width),
                        height: f64::from(height),
                        kind: PreparedWatermarkKind::Image { object_id },
                    })
                } else {
                    let width = estimate_text_width(content, *font_size);
                    let height = f64::from(*font_size) * 1.2;
                    Ok(Self {
                        width,
                        height,
                        kind: PreparedWatermarkKind::StandardText {
                            content: content.clone(),
                            font_name: font_name.clone().unwrap_or_else(|| "Helvetica".to_string()),
                            font_size: *font_size,
                            color_rgb: *color_rgb,
                        },
                    })
                }
            }
            WatermarkType::Image {
                path,
                width,
                height,
            } => {
                let object_id = crate::core::xobject::add_image_file(doc, path)?;
                Ok(Self {
                    width: f64::from(*width),
                    height: f64::from(*height),
                    kind: PreparedWatermarkKind::Image { object_id },
                })
            }
        }
    }

    fn register_resources(&self, resources: &mut Dictionary) -> PreparedNames {
        match &self.kind {
            PreparedWatermarkKind::StandardText { font_name, .. } => {
                let name = unique_resource_name(resources, "Font", "WsFont");
                let font_dict = Dictionary::from_iter(vec![
                    ("Type", "Font".into()),
                    ("Subtype", "Type1".into()),
                    ("BaseFont", Object::Name(font_name.as_bytes().to_vec())),
                ]);
                register_resource(
                    resources,
                    "Font",
                    &name,
                    Object::Dictionary(font_dict),
                );
                PreparedNames {
                    font: Some(name),
                    image: None,
                }
            }
            PreparedWatermarkKind::Image { object_id } => {
                let name = unique_resource_name(resources, "XObject", "WsImage");
                register_resource(
                    resources,
                    "XObject",
                    &name,
                    Object::Reference(*object_id),
                );
                PreparedNames {
                    font: None,
                    image: Some(name),
                }
            }
        }
    }

    fn append_operations(&self, operations: &mut Vec<Operation>, names: &PreparedNames) {
        match &self.kind {
            PreparedWatermarkKind::StandardText {
                content,
                font_size,
                color_rgb,
                ..
            } => {
                let tx = -(self.width / 2.0);
                let ty = -(self.height / 2.8);
                let font_name = names.font.as_deref().unwrap_or("WsFont");

                operations.push(Operation::new("BT", vec![]));
                operations.push(Operation::new(
                    "rg",
                    vec![color_rgb.0.into(), color_rgb.1.into(), color_rgb.2.into()],
                ));
                operations.push(Operation::new(
                    "Tf",
                    vec![Object::Name(font_name.as_bytes().to_vec()), (*font_size).into()],
                ));
                operations.push(Operation::new("Td", vec![tx.into(), ty.into()]));
                operations.push(Operation::new(
                    "Tj",
                    vec![Object::string_literal(content.as_bytes().to_vec())],
                ));
                operations.push(Operation::new("ET", vec![]));
            }
            PreparedWatermarkKind::Image { .. } => {
                let resource_name = names.image.as_deref().unwrap_or("WsImage");
                operations.push(Operation::new(
                    "cm",
                    vec![
                        self.width.into(),
                        0.into(),
                        0.into(),
                        self.height.into(),
                        (-self.width / 2.0).into(),
                        (-self.height / 2.0).into(),
                    ],
                ));
                operations.push(Operation::new(
                    "Do",
                    vec![Object::Name(resource_name.as_bytes().to_vec())],
                ));
            }
        }
    }
}

fn find_fallback_font() -> Option<PathBuf> {
    const CANDIDATES: &[&str] = &[
        r"C:\Windows\Fonts\simhei.ttf",
        r"C:\Windows\Fonts\Deng.ttf",
        r"C:\Windows\Fonts\ARIALUNI.TTF",
        "/System/Library/Fonts/Supplemental/Arial Unicode.ttf",
        "/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf",
        "/usr/share/fonts/opentype/noto/NotoSansCJK-Regular.ttc",
    ];
    CANDIDATES
        .iter()
        .map(PathBuf::from)
        .find(|path| path.exists())
}

fn estimate_text_width(content: &str, font_size: f32) -> f64 {
    let average = if content.is_ascii() { 0.52 } else { 0.9 };
    content.chars().count() as f64 * f64::from(font_size) * average
}

fn render_text_to_image(
    font_path: &Path,
    content: &str,
    font_size: f32,
    color_rgb: (f32, f32, f32),
) -> PdfResult<DynamicImage> {
    let font_data = fs::read(font_path)?;
    let font = Font::try_from_vec(font_data).ok_or_else(|| {
        PdfError::AnalysisError(format!(
            "failed to parse font file: {}",
            font_path.display()
        ))
    })?;

    let scale = Scale::uniform(font_size.max(1.0));
    let v_metrics = font.v_metrics(scale);
    let glyphs: Vec<_> = font
        .layout(content, scale, point(0.0, v_metrics.ascent))
        .collect();

    let mut min_x = i32::MAX;
    let mut min_y = i32::MAX;
    let mut max_x = i32::MIN;
    let mut max_y = i32::MIN;

    for glyph in &glyphs {
        if let Some(bounds) = glyph.pixel_bounding_box() {
            min_x = min_x.min(bounds.min.x);
            min_y = min_y.min(bounds.min.y);
            max_x = max_x.max(bounds.max.x);
            max_y = max_y.max(bounds.max.y);
        }
    }

    if min_x == i32::MAX || min_y == i32::MAX {
        return Ok(DynamicImage::ImageRgba8(RgbaImage::from_pixel(
            1,
            1,
            Rgba([0, 0, 0, 0]),
        )));
    }

    let padding = 6i32;
    let width = (max_x - min_x + padding * 2).max(1) as u32;
    let height = (max_y - min_y + padding * 2).max(1) as u32;
    let mut image = RgbaImage::from_pixel(width, height, Rgba([0, 0, 0, 0]));

    let red = (color_rgb.0.clamp(0.0, 1.0) * 255.0).round() as u8;
    let green = (color_rgb.1.clamp(0.0, 1.0) * 255.0).round() as u8;
    let blue = (color_rgb.2.clamp(0.0, 1.0) * 255.0).round() as u8;

    for glyph in glyphs {
        if let Some(bounds) = glyph.pixel_bounding_box() {
            glyph.draw(|x, y, coverage| {
                let target_x = x as i32 + bounds.min.x - min_x + padding;
                let target_y = y as i32 + bounds.min.y - min_y + padding;

                if target_x < 0 || target_y < 0 {
                    return;
                }

                let target_x = target_x as u32;
                let target_y = target_y as u32;

                if target_x >= width || target_y >= height {
                    return;
                }

                let alpha = (coverage * 255.0).round() as u8;
                let pixel = image.get_pixel_mut(target_x, target_y);
                if alpha > pixel[3] {
                    *pixel = Rgba([red, green, blue, alpha]);
                }
            });
        }
    }

    Ok(DynamicImage::ImageRgba8(image))
}

/// Watermark payload.
pub enum WatermarkType {
    /// Text watermark.
    Text {
        content: String,
        /// Standard PDF base font name, for example `Helvetica`.
        font_name: Option<String>,
        /// Optional font file path. When provided, the text is rendered to a transparent image,
        /// allowing arbitrary TTF/OTF fonts and non-Latin text.
        font_path: Option<PathBuf>,
        font_size: f32,
        /// RGB color in the range [0.0, 1.0].
        color_rgb: (f32, f32, f32),
    },
    /// Image watermark.
    Image {
        path: PathBuf,
        /// Display width on the PDF page in points.
        width: f32,
        /// Display height on the PDF page in points.
        height: f32,
    },
}

/// Watermark anchor positions.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WatermarkAnchor {
    TopLeft,
    TopCenter,
    TopRight,
    CenterLeft,
    Center,
    CenterRight,
    BottomLeft,
    BottomCenter,
    BottomRight,
}

/// Watermark layout mode.
#[derive(Debug, Clone, PartialEq)]
pub enum WatermarkLayout {
    /// Single watermark centered on the page with an offset.
    Single { offset_x: f64, offset_y: f64 },
    /// Absolute page position in PDF points, using the PDF coordinate system.
    Absolute { x: f64, y: f64 },
    /// Anchor-based positioning with an offset from the anchor.
    Anchored {
        anchor: WatermarkAnchor,
        offset_x: f64,
        offset_y: f64,
    },
    /// Repeating tiled watermark.
    Tile {
        gap_x: f64,
        gap_y: f64,
        stagger: bool,
    },
}

impl WatermarkLayout {
    pub fn centered() -> Self {
        Self::Single {
            offset_x: 0.0,
            offset_y: 0.0,
        }
    }

    pub fn offset(offset_x: f64, offset_y: f64) -> Self {
        Self::Single { offset_x, offset_y }
    }

    pub fn at(x: f64, y: f64) -> Self {
        Self::Absolute { x, y }
    }

    pub fn anchored(anchor: WatermarkAnchor, offset_x: f64, offset_y: f64) -> Self {
        Self::Anchored {
            anchor,
            offset_x,
            offset_y,
        }
    }

    pub fn tiled(gap_x: f64, gap_y: f64) -> Self {
        Self::Tile {
            gap_x,
            gap_y,
            stagger: false,
        }
    }

    fn resolve_points(
        &self,
        page_width: f64,
        page_height: f64,
        item_width: f64,
        item_height: f64,
    ) -> Vec<(f64, f64)> {
        match *self {
            WatermarkLayout::Single { offset_x, offset_y } => {
                vec![(page_width / 2.0 + offset_x, page_height / 2.0 + offset_y)]
            }
            WatermarkLayout::Absolute { x, y } => vec![(x, y)],
            WatermarkLayout::Anchored {
                anchor,
                offset_x,
                offset_y,
            } => {
                let half_w = item_width / 2.0;
                let half_h = item_height / 2.0;
                let point = match anchor {
                    WatermarkAnchor::TopLeft => (half_w, page_height - half_h),
                    WatermarkAnchor::TopCenter => (page_width / 2.0, page_height - half_h),
                    WatermarkAnchor::TopRight => (page_width - half_w, page_height - half_h),
                    WatermarkAnchor::CenterLeft => (half_w, page_height / 2.0),
                    WatermarkAnchor::Center => (page_width / 2.0, page_height / 2.0),
                    WatermarkAnchor::CenterRight => (page_width - half_w, page_height / 2.0),
                    WatermarkAnchor::BottomLeft => (half_w, half_h),
                    WatermarkAnchor::BottomCenter => (page_width / 2.0, half_h),
                    WatermarkAnchor::BottomRight => (page_width - half_w, half_h),
                };

                vec![(point.0 + offset_x, point.1 + offset_y)]
            }
            WatermarkLayout::Tile {
                gap_x,
                gap_y,
                stagger,
            } => {
                let mut points = Vec::new();
                let margin_x = gap_x / 2.0;
                let margin_y = gap_y / 2.0;

                let mut row_index = 0usize;
                let mut y = margin_y;
                while y < page_height {
                    let mut x = margin_x;
                    if stagger && row_index % 2 == 1 {
                        x += gap_x / 2.0;
                    }

                    while x < page_width {
                        points.push((x, y));
                        x += gap_x;
                    }

                    y += gap_y;
                    row_index += 1;
                }

                points
            }
        }
    }
}
