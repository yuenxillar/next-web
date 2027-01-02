use std::collections::HashMap;

use ego_tree::NodeId;
use scraper::{ElementRef, Html, Node};

pub use crate::html::svg_inline::{VectorCmd, VectorGraphic, VectorShape};

use crate::html::{
    color::Color,
    fonts::{FontStore, ShapedPiece},
    geometry::PageGeometry,
    image_store::ImageStore,
    options::HtmlToPdfOptions,
    style::{
        AlignItems, BackgroundRepeat, BackgroundSize, BorderSide, BorderStyle, Clear, ComputedStyle,
        Dimension, Display, Float, FontStyle, Gradient, JustifyContent, ListStyleType, PageBreak,
        Position, TextAlign, TextShadow, TextTransform, VerticalAlign, WhiteSpace,
    },
};

/// A single page of drawing items. `backgrounds` are painted before `items`.
#[derive(Debug, Clone, Default)]
pub struct PageCanvas {
    pub backgrounds: Vec<DrawItem>,
    pub items: Vec<DrawItem>,
}

/// Drawing primitive in CSS pixel coordinates with a top-left origin.
#[derive(Debug, Clone)]
pub enum DrawItem {
    Rect {
        x: f32,
        y: f32,
        width: f32,
        height: f32,
        color: Color,
    },
    BorderLine {
        x1: f32,
        y1: f32,
        x2: f32,
        y2: f32,
        width: f32,
        color: Color,
        style: BorderStyle,
    },
    Text(TextDraw),
    Image {
        x: f32,
        y: f32,
        width: f32,
        height: f32,
        image_id: usize,
    },
    /// An image drawn clipped to a rectangle (used by tiled/repeated background images).
    ClippedImage {
        clip_x: f32,
        clip_y: f32,
        clip_w: f32,
        clip_h: f32,
        x: f32,
        y: f32,
        width: f32,
        height: f32,
        image_id: usize,
    },
    /// A filled rounded rectangle (`border-radius`).
    RoundedRect {
        x: f32,
        y: f32,
        width: f32,
        height: f32,
        /// Corner radii: top-left, top-right, bottom-right, bottom-left.
        radius: [f32; 4],
        color: Color,
    },
    /// A rectangle filled with a CSS linear/radial gradient (optionally rounded).
    GradientRect {
        x: f32,
        y: f32,
        width: f32,
        height: f32,
        radius: [f32; 4],
        gradient: Gradient,
    },
    /// A stroked rounded rectangle (uniform border with `border-radius`).
    RoundedRectStroke {
        x: f32,
        y: f32,
        width: f32,
        height: f32,
        radius: [f32; 4],
        line_width: f32,
        color: Color,
        style: BorderStyle,
    },
    /// Inline `<svg>` vector graphic painted with native PDF path operators.
    Vector {
        x: f32,
        y: f32,
        width: f32,
        height: f32,
        graphic: VectorGraphic,
    },
    /// A group of items painted under a transform matrix and/or opacity.
    Group {
        /// CSS-pixel affine matrix `[a, b, c, d, e, f]`.
        matrix: Option<[f32; 6]>,
        opacity: f32,
        items: Vec<DrawItem>,
    },
}

/// A positioned run of shaped text sharing color and decorations.
#[derive(Debug, Clone)]
pub struct TextDraw {
    pub x: f32,
    pub baseline: f32,
    pub pieces: Vec<ShapedPiece>,
    pub size_px: f32,
    pub color: Color,
    pub underline: bool,
    pub strike: bool,
    /// `text-shadow` layers painted behind the glyphs.
    pub shadows: Vec<TextShadow>,
}

/// Destination of a link produced from an `<a href="...">` element.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LinkTarget {
    /// External URI (`http://`, `https://`, `mailto:`, ...).
    Uri(String),
    /// Internal anchor name (`href="#id"`).
    Destination(String),
}

/// Clickable area generated for a link.
#[derive(Debug, Clone)]
pub struct LinkArea {
    pub page_index: usize,
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
    pub target: LinkTarget,
}

/// Bookmark entry generated from headings (`h1`-`h6` or `data-outline-*`).
#[derive(Debug, Clone)]
pub struct OutlineEntry {
    pub level: u8,
    pub title: String,
    pub page_index: usize,
    pub y: f32,
}

pub struct LayoutOutput {
    pub pages: Vec<PageCanvas>,
    pub links: Vec<LinkArea>,
    pub outlines: Vec<OutlineEntry>,
    pub anchors: HashMap<String, (usize, f32)>,
}

#[derive(Debug, Clone)]
struct InlineLine {
    tokens: Vec<PositionedToken>,
    width: f32,
    height: f32,
    baseline: f32,
    indent: f32,
    available: f32,
    align: TextAlign,
    is_last: bool,
}

impl InlineLine {
    fn spacer(height: f32) -> Self {
        Self {
            tokens: Vec::new(),
            width: 0.0,
            height: height.max(1.0),
            baseline: 0.0,
            indent: 0.0,
            available: 0.0,
            align: TextAlign::Left,
            is_last: true,
        }
    }

    fn spacer_at(height: f32, indent: f32, available: f32, align: TextAlign) -> Self {
        Self {
            tokens: Vec::new(),
            width: 0.0,
            height: height.max(1.0),
            baseline: 0.0,
            indent,
            available,
            align,
            is_last: true,
        }
    }
}

struct PendingTextRun {
    x: f32,
    width: f32,
    pieces: Vec<ShapedPiece>,
    size_px: f32,
    color: Color,
    underline: bool,
    strike: bool,
    background: Color,
    ascent: f32,
    descent: f32,
    link: Option<String>,
    shadows: Vec<TextShadow>,
}

#[derive(Debug, Clone)]
struct PositionedToken {
    x: f32,
    width: f32,
    ascent: f32,
    descent: f32,
    kind: TokenKind,
}

#[derive(Debug, Clone)]
enum TokenKind {
    Text {
        text: String,
        pieces: Vec<ShapedPiece>,
        size_px: f32,
        color: Color,
        underline: bool,
        strike: bool,
        background: Color,
        link: Option<String>,
        shadows: Vec<TextShadow>,
    },
    Image {
        image_id: usize,
        height: f32,
        link: Option<String>,
    },
    Vector {
        graphic: VectorGraphic,
        width: f32,
        height: f32,
    },
    Atomic(Box<AtomicBlock>),
}

#[derive(Debug, Clone)]
struct AtomicBlock {
    width: f32,
    height: f32,
    padding_left: f32,
    padding_top: f32,
    border_left: f32,
    border_top: f32,
    border: [BorderSide; 4],
    background: Color,
    lines: Vec<InlineLine>,
}

#[derive(Debug, Clone)]
struct InlineStyleInfo {
    primary_font: usize,
    font_size: f32,
    color: Color,
    background: Color,
    line_height_px: f32,
    underline: bool,
    strike: bool,
    white_space: WhiteSpace,
    link: Option<String>,
    shadows: Vec<TextShadow>,
}

#[derive(Debug, Clone)]
enum AtomKind {
    Text {
        text: String,
        pieces: Vec<ShapedPiece>,
        width: f32,
    },
    Break,
    Image {
        image_id: usize,
        width: f32,
        height: f32,
    },
    Vector {
        graphic: VectorGraphic,
        width: f32,
        height: f32,
    },
    Atomic(Box<AtomicBlock>),
}

#[derive(Debug, Clone)]
struct InlineAtom {
    kind: AtomKind,
    style: InlineStyleInfo,
    is_space: bool,
}

#[derive(Debug, Clone)]
struct BlockMetrics {
    border_box_x: f32,
    border_box_width: f32,
    content_x: f32,
    content_width: f32,
    padding_top: f32,
    padding_right: f32,
    padding_bottom: f32,
    padding_left: f32,
    border_top: f32,
    border_right: f32,
    border_bottom: f32,
    border_left: f32,
    margin_top: f32,
    margin_bottom: f32,
    border: [BorderSide; 4],
}

/// A floated box occupying a band on one page.
#[derive(Debug, Clone)]
struct FloatBox {
    page_index: usize,
    side: Float,
    /// Left edge of the occupied band (includes the left margin).
    x: f32,
    y: f32,
    /// Occupied width including margins (a gap is applied when avoiding floats).
    width: f32,
    height: f32,
}

/// A positioned ancestor used as containing block for absolute descendants.
#[derive(Debug, Clone)]
struct PosBlock {
    page_index: usize,
    x: f32,
    y: f32,
    width: f32,
    height: f32,
}

/// Snapshot of the draw state before laying out a `position: relative` block.
struct FlowSnapshot {
    page_index: usize,
    items_len: usize,
    backgrounds_len: usize,
    links_len: usize,
}

/// Snapshot used to wrap the draw items of an element with `opacity`/`transform`.
struct EffectSnapshot {
    page_index: usize,
    page_lens: Vec<(usize, usize)>,
    box_x: f32,
    box_y: f32,
    box_w: f32,
}

/// A table cell with its content laid out, ready to be painted on any page.
struct PreparedCell {
    style: ComputedStyle,
    metrics: BlockMetrics,
    border: [BorderSide; 4],
    lines: Vec<InlineLine>,
    content_height: f32,
    cell_x: f32,
    cell_width: f32,
    /// Number of rows this cell spans (>= 1).
    rowspan: usize,
}

impl PreparedCell {
    fn total_height(&self) -> f32 {
        self.content_height
            + self.metrics.padding_top
            + self.metrics.padding_bottom
            + self.metrics.border_top
            + self.metrics.border_bottom
    }
}

/// Lay out the document into a list of pages.
pub fn layout_document(
    html: &Html,
    styles: &HashMap<NodeId, ComputedStyle>,
    options: &HtmlToPdfOptions,
    geometry: PageGeometry,
    fonts: &mut FontStore,
    images: &mut ImageStore,
) -> LayoutOutput {
    let default_font = fonts.default_primary().unwrap_or(0);
    let mut engine = LayoutEngine {
        styles,
        fonts,
        images,
        options,
        geometry,
        default_font,
        pages: vec![PageCanvas::default()],
        page_index: 0,
        cursor_y: geometry.content_top_px(),
        page_canvas_background: None,
        links: Vec::new(),
        outlines: Vec::new(),
        anchors: HashMap::new(),
        measuring: false,
        floats: Vec::new(),
        pos_stack: Vec::new(),
        no_pagination: false,
    };
    engine.layout_root(html);
    if engine.pages.is_empty() {
        engine.pages.push(PageCanvas::default());
    }
    LayoutOutput {
        pages: engine.pages,
        links: engine.links,
        outlines: engine.outlines,
        anchors: engine.anchors,
    }
}

struct LayoutEngine<'a> {
    styles: &'a HashMap<NodeId, ComputedStyle>,
    fonts: &'a mut FontStore,
    images: &'a mut ImageStore,
    options: &'a HtmlToPdfOptions,
    geometry: PageGeometry,
    default_font: usize,
    pages: Vec<PageCanvas>,
    page_index: usize,
    cursor_y: f32,
    page_canvas_background: Option<Color>,
    links: Vec<LinkArea>,
    outlines: Vec<OutlineEntry>,
    anchors: HashMap<String, (usize, f32)>,
    /// True while measuring an unbreakable block (suppresses nested pagination logic).
    measuring: bool,
    /// Floats active on their page (cleared when a new page starts).
    floats: Vec<FloatBox>,
    /// Stack of positioned containing blocks (for `position: absolute`).
    pos_stack: Vec<PosBlock>,
    /// While laying out absolutely positioned boxes pagination is suppressed.
    no_pagination: bool,
}

impl<'a> LayoutEngine<'a> {
    fn layout_root(&mut self, html: &Html) {
        let root = html.tree.root();
        let body = root
            .descendants()
            .find(|node| {
                node.value()
                    .as_element()
                    .is_some_and(|element| element.name() == "body")
            });

        if let Some(body) = body {
            if let Some(style) = self.styles.get(&body.id()).cloned() {
                if style.display != Display::None {
                    // Paint an explicit body/html background across the whole page.
                    self.paint_page_canvas_background(style.background);
                    let containing_x = self.geometry.content_left_px();
                    let containing_width = self.geometry.content_width_px();
                    self.layout_block_box(body, &style, containing_x, containing_width, None);
                }
            }
        } else {
            // Fallback: lay out the root element content.
            for child in root.children() {
                if child.value().is_element() {
                    if let Some(style) = self.styles.get(&child.id()).cloned() {
                        let containing_x = self.geometry.content_left_px();
                        let containing_width = self.geometry.content_width_px();
                        self.layout_child_block(child, &style, containing_x, containing_width);
                    }
                }
            }
        }
    }

    fn paint_page_canvas_background(&mut self, color: Color) {
        if color.is_transparent() {
            return;
        }
        let width = self.geometry.width_px;
        let height = self.geometry.height_px;
        for page in &mut self.pages {
            page.backgrounds.insert(
                0,
                DrawItem::Rect {
                    x: 0.0,
                    y: 0.0,
                    width,
                    height,
                    color,
                },
            );
        }
        // Remember for pages created later.
        self.page_canvas_background = Some(color);
    }

    // ------------------------------------------------------------------
    // Flow helpers
    // ------------------------------------------------------------------

    fn new_page(&mut self) {
        self.pages.push(PageCanvas::default());
        self.page_index = self.pages.len() - 1;
        self.cursor_y = self.geometry.content_top_px();
        self.floats.clear();
        if let Some(color) = self.page_canvas_background {
            let width = self.geometry.width_px;
            let height = self.geometry.height_px;
            if let Some(page) = self.pages.last_mut() {
                page.backgrounds.push(DrawItem::Rect {
                    x: 0.0,
                    y: 0.0,
                    width,
                    height,
                    color,
                });
            }
        }
    }

    fn ensure_space(&mut self, height: f32) {
        if self.no_pagination {
            return;
        }
        let bottom = self.geometry.content_bottom_px();
        let top = self.geometry.content_top_px();
        if self.cursor_y + height > bottom + 0.01 && self.cursor_y > top + 0.5 {
            self.new_page();
        }
    }

    fn push_item(&mut self, item: DrawItem) {
        self.pages[self.page_index].items.push(item);
    }

    // ------------------------------------------------------------------
    // Block layout
    // ------------------------------------------------------------------

    fn resolve_font(&mut self, style: &ComputedStyle) -> usize {
        self.fonts
            .resolve(
                &style.font_family,
                style.font_weight,
                style.font_style == FontStyle::Italic,
            )
            .unwrap_or(self.default_font)
    }

    fn compute_block_metrics(
        &self,
        style: &ComputedStyle,
        containing_x: f32,
        containing_width: f32,
    ) -> BlockMetrics {
        let base = containing_width.max(0.0);
        let auto_left = style.margin[3].is_auto();
        let auto_right = style.margin[1].is_auto();
        let mut margin_top = style.margin[0].resolve(base);
        let margin_right = style.margin[1].resolve(base);
        let margin_bottom = style.margin[2].resolve(base);
        let mut margin_left = style.margin[3].resolve(base);
        let padding_top = style.padding[0].resolve(base);
        let padding_right = style.padding[1].resolve(base);
        let padding_bottom = style.padding[2].resolve(base);
        let padding_left = style.padding[3].resolve(base);

        let border = style.border;
        let border_top = border[0].effective_width();
        let border_right = border[1].effective_width();
        let border_bottom = border[2].effective_width();
        let border_left = border[3].effective_width();

        let extra_h = border_left + padding_left + padding_right + border_right;
        let specified = style.width.resolve(base);
        let mut content_width = match specified {
            Some(width) => {
                if style.box_sizing_border {
                    width - extra_h
                } else {
                    width
                }
            }
            None => base - (margin_left + margin_right + extra_h),
        };
        if content_width < 0.0 {
            content_width = 0.0;
        }

        if let Some(max_width) = style.max_width.resolve(base) {
            if max_width > 0.0 {
                let limit = if style.box_sizing_border {
                    max_width - extra_h
                } else {
                    max_width
                };
                if limit >= 0.0 && content_width > limit {
                    content_width = limit;
                }
            }
        }

        let used_width = content_width + extra_h;
        let free = base - used_width;
        if free > 0.0 {
            match (auto_left, auto_right) {
                (true, true) => margin_left = free / 2.0,
                (true, false) => margin_left = free,
                _ => {}
            }
        }
        let _ = &mut margin_top;

        BlockMetrics {
            border_box_x: containing_x + margin_left,
            border_box_width: used_width,
            content_x: containing_x + margin_left + border_left + padding_left,
            content_width,
            padding_top,
            padding_right,
            padding_bottom,
            padding_left,
            border_top,
            border_right,
            border_bottom,
            border_left,
            margin_top,
            margin_bottom,
            border,
        }
    }

    fn layout_children(
        &mut self,
        node: ego_tree::NodeRef<'_, Node>,
        block_style: &ComputedStyle,
        content_x: f32,
        content_width: f32,
    ) {
        if block_style.display == Display::FlexRow {
            self.layout_flex_container(node, block_style, content_x, content_width);
            return;
        }
        let mut pseudo_lead: Vec<InlineAtom> = match &block_style.pseudo_before {
            Some(pseudo) => self.pseudo_atoms(pseudo),
            None => Vec::new(),
        };
        let mut pseudo_tail: Vec<InlineAtom> = match &block_style.pseudo_after {
            Some(pseudo) => self.pseudo_atoms(pseudo),
            None => Vec::new(),
        };
        let mut inline_batch: Vec<ego_tree::NodeRef<'_, Node>> = Vec::new();
        let mut first_batch = true;
        let mut list_index: i64 = 0;

        for child in node.children() {
            match child.value() {
                Node::Text(_) => inline_batch.push(child),
                Node::Element(element) => {
                    let tag = element.name();
                    if tag == "br" {
                        inline_batch.push(child);
                        continue;
                    }
                    let Some(child_style) = self.styles.get(&child.id()).cloned() else {
                        continue;
                    };
                    if child_style.display == Display::None {
                        continue;
                    }
                    // Floats leave the normal flow and occupy a side band.
                    if matches!(child_style.float, Float::Left | Float::Right) {
                        self.flush_inline_batch(
                            &mut inline_batch,
                            block_style,
                            content_x,
                            content_width,
                            &mut first_batch,
                            &mut pseudo_lead,
                            &mut pseudo_tail,
                            false,
                        );
                        first_batch = false;
                        self.layout_float(child, &child_style, content_x, content_width);
                        continue;
                    }
                    if child_style.clear != Clear::None {
                        self.flush_inline_batch(
                            &mut inline_batch,
                            block_style,
                            content_x,
                            content_width,
                            &mut first_batch,
                            &mut pseudo_lead,
                            &mut pseudo_tail,
                            false,
                        );
                        first_batch = false;
                        self.apply_clear(child_style.clear);
                    }
                    if tag == "img" || tag == "svg" {
                        inline_batch.push(child);
                        continue;
                    }
                    // Absolutely positioned boxes are laid out out-of-flow.
                    if matches!(child_style.position, Position::Absolute | Position::Fixed) {
                        self.flush_inline_batch(
                            &mut inline_batch,
                            block_style,
                            content_x,
                            content_width,
                            &mut first_batch,
                            &mut pseudo_lead,
                            &mut pseudo_tail,
                            false,
                        );
                        first_batch = false;
                        self.layout_absolute(child, &child_style, content_x, content_width);
                        continue;
                    }
                    match child_style.display {
                        Display::Inline | Display::InlineBlock => inline_batch.push(child),
                        Display::Table => {
                            self.flush_inline_batch(
                                &mut inline_batch,
                                block_style,
                                content_x,
                                content_width,
                                &mut first_batch,
                                &mut pseudo_lead,
                                &mut pseudo_tail,
                                false,
                            );
                            first_batch = false;
                            let (span_x, span_width) =
                                self.available_span(content_x, content_width, self.cursor_y);
                            self.layout_flow_block(child, &child_style, span_x, span_width, None);
                        }
                        _ => {
                            self.flush_inline_batch(
                                &mut inline_batch,
                                block_style,
                                content_x,
                                content_width,
                                &mut first_batch,
                                &mut pseudo_lead,
                                &mut pseudo_tail,
                                false,
                            );
                            first_batch = false;
                            let (span_x, span_width) =
                                self.available_span(content_x, content_width, self.cursor_y);
                            let marker = if child_style.display == Display::ListItem {
                                list_index += 1;
                                Some(self.list_marker_text(&child_style, list_index))
                            } else {
                                None
                            };
                            self.layout_flow_block(
                                child,
                                &child_style,
                                span_x,
                                span_width,
                                marker,
                            );
                        }
                    }
                }
                _ => {}
            }
        }

        self.flush_inline_batch(
            &mut inline_batch,
            block_style,
            content_x,
            content_width,
            &mut first_batch,
            &mut pseudo_lead,
            &mut pseudo_tail,
            true,
        );
    }

    /// Build inline atoms for `::before` / `::after` generated content.
    fn pseudo_atoms(&mut self, pseudo: &crate::html::style::PseudoStyle) -> Vec<InlineAtom> {
        let mut atoms = Vec::new();
        if pseudo.content.is_empty() {
            return atoms;
        }
        self.push_text_atoms(&pseudo.content, &pseudo.style, &mut atoms, None);
        atoms
    }

    fn layout_child_block(
        &mut self,
        node: ego_tree::NodeRef<'_, Node>,
        style: &ComputedStyle,
        containing_x: f32,
        containing_width: f32,
    ) {
        if style.display == Display::None {
            return;
        }
        if style.display == Display::Table {
            self.layout_table_box(node, style, containing_x, containing_width);
        } else {
            self.layout_block_box(node, style, containing_x, containing_width, None);
        }
    }

    /// Intrinsic (shrink-to-fit) content width for floats / absolute boxes.
    fn intrinsic_block_width(
        &mut self,
        node: ego_tree::NodeRef<'_, Node>,
        style: &ComputedStyle,
        max_width: f32,
    ) -> f32 {
        let limit = max_width.max(10.0);
        let atoms = self.collect_atoms_for_children(node, style, limit);
        let lines = self.build_lines_from_atoms(atoms, limit, 0.0, style.text_align);
        let natural = lines
            .iter()
            .map(|line| line.width)
            .fold(0.0f32, f32::max)
            .max(1.0);
        let extra = style.padding[3].resolve(limit)
            + style.padding[1].resolve(limit)
            + style.border[3].effective_width()
            + style.border[1].effective_width();
        let margin = style.margin[3].resolve(limit) + style.margin[1].resolve(limit);
        let cap = (limit - extra - margin).max(1.0);
        let target = if style.box_sizing_border {
            natural + extra
        } else {
            natural
        };
        target.min(cap)
    }

    /// `position: relative` visual offset from `top/right/bottom/left` insets.
    fn relative_offset(&self, style: &ComputedStyle, containing_width: f32) -> Option<(f32, f32)> {
        let mut dx = 0.0f32;
        let mut dy = 0.0f32;
        if let Some(left) = style.insets[3] {
            dx += left.resolve(containing_width);
        }
        if let Some(right) = style.insets[1] {
            dx -= right.resolve(containing_width);
        }
        if let Some(top) = style.insets[0] {
            dy += top.resolve(containing_width);
        }
        if let Some(bottom) = style.insets[2] {
            dy -= bottom.resolve(containing_width);
        }
        Some((dx, dy))
    }

    fn flow_snapshot(&self) -> FlowSnapshot {
        FlowSnapshot {
            page_index: self.page_index,
            items_len: self.pages[self.page_index].items.len(),
            backgrounds_len: self.pages[self.page_index].backgrounds.len(),
            links_len: self.links.len(),
        }
    }

    /// Translate draw items produced after `snapshot` (used by `position: relative`).
    fn shift_items_after(&mut self, snapshot: FlowSnapshot, dx: f32, dy: f32) {
        if let Some(page) = self.pages.get_mut(snapshot.page_index) {
            for item in page.items.iter_mut().skip(snapshot.items_len) {
                translate_draw_item(item, dx, dy);
            }
            for item in page.backgrounds.iter_mut().skip(snapshot.backgrounds_len) {
                translate_draw_item(item, dx, dy);
            }
        }
        for page in self.pages.iter_mut().skip(snapshot.page_index + 1) {
            for item in page.items.iter_mut() {
                translate_draw_item(item, dx, dy);
            }
            for item in page.backgrounds.iter_mut() {
                translate_draw_item(item, dx, dy);
            }
        }
        for link in self.links.iter_mut().skip(snapshot.links_len) {
            link.x += dx;
            link.y += dy;
        }
    }

    /// Lay out a block-level flow child, applying float-aware horizontal span and
    /// `position: relative` visual offset.
    fn layout_flow_block(
        &mut self,
        node: ego_tree::NodeRef<'_, Node>,
        style: &ComputedStyle,
        containing_x: f32,
        containing_width: f32,
        marker: Option<String>,
    ) {
        let relative = style.position == Position::Relative;
        let snapshot = if relative {
            Some(self.flow_snapshot())
        } else {
            None
        };
        let has_effect = style.opacity < 0.999 || !style.transform.is_identity();
        let effect_snapshot = if has_effect && !self.measuring && !self.no_pagination {
            let metrics = self.compute_block_metrics(style, containing_x, containing_width);
            Some(self.capture_effect_snapshot(
                metrics.border_box_x,
                self.cursor_y + metrics.margin_top,
                metrics.border_box_width,
            ))
        } else {
            None
        };
        if style.display == Display::Table {
            self.layout_table_box(node, style, containing_x, containing_width);
        } else {
            self.layout_block_box(node, style, containing_x, containing_width, marker);
        }
        let mut relative_dx = 0.0f32;
        let mut relative_dy = 0.0f32;
        if let (Some(snapshot), Some((dx, dy))) =
            (snapshot, self.relative_offset(style, containing_width))
        {
            if dx.abs() > 0.01 || dy.abs() > 0.01 {
                self.shift_items_after(snapshot, dx, dy);
                relative_dx = dx;
                relative_dy = dy;
            }
        }
        if let Some(effect) = effect_snapshot {
            let box_h = (self.cursor_y - effect.box_y).max(1.0).min(
                (self.geometry.content_bottom_px() - self.geometry.content_top_px()).max(1.0),
            );
            self.apply_visual_effect(style, effect, relative_dx, relative_dy, box_h);
        }
    }

    fn capture_effect_snapshot(&self, box_x: f32, box_y: f32, box_w: f32) -> EffectSnapshot {
        EffectSnapshot {
            page_index: self.page_index,
            page_lens: self
                .pages
                .iter()
                .map(|page| (page.items.len(), page.backgrounds.len()))
                .collect(),
            box_x,
            box_y,
            box_w,
        }
    }

    /// Wrap the items produced while laying out an element into a `Group` with
    /// its `transform` matrix (around `transform-origin`) and/or `opacity`.
    fn apply_visual_effect(
        &mut self,
        style: &ComputedStyle,
        snapshot: EffectSnapshot,
        relative_dx: f32,
        relative_dy: f32,
        box_h: f32,
    ) {
        let opacity = style.opacity.clamp(0.0, 1.0);
        let raw_matrix = style.transform.matrix_value();
        if raw_matrix.is_none() && opacity >= 0.999 {
            return;
        }
        let box_x = snapshot.box_x + relative_dx;
        let box_y = snapshot.box_y + relative_dy;
        let box_w = snapshot.box_w.max(1.0);
        let box_h = box_h.max(1.0);
        let origin_x = box_x + style.transform_origin[0].resolve(box_w);
        let origin_y_base = box_y + style.transform_origin[1].resolve(box_h);
        let content_top = self.geometry.content_top_px();

        for page_index in snapshot.page_index..self.pages.len() {
            let (item_start, bg_start) = snapshot
                .page_lens
                .get(page_index)
                .copied()
                .unwrap_or((0, 0));
            let page = &mut self.pages[page_index];
            let origin_y = if page_index == snapshot.page_index {
                origin_y_base
            } else {
                content_top + style.transform_origin[1].resolve(box_h)
            };
            let matrix = raw_matrix.map(|matrix| {
                let origin = [1.0, 0.0, 0.0, 1.0, origin_x, origin_y];
                let neg_origin = [1.0, 0.0, 0.0, 1.0, -origin_x, -origin_y];
                multiply_matrix(origin, multiply_matrix(matrix, neg_origin))
            });
            if page.items.len() > item_start {
                let items: Vec<DrawItem> = page.items.split_off(item_start);
                page.items.push(DrawItem::Group {
                    matrix,
                    opacity,
                    items,
                });
            }
            let new_backgrounds = page.backgrounds.len().saturating_sub(bg_start);
            if new_backgrounds > 0 {
                let items: Vec<DrawItem> = page.backgrounds.drain(..new_backgrounds).collect();
                page.backgrounds.push(DrawItem::Group {
                    matrix,
                    opacity,
                    items,
                });
            }
        }
    }

    /// Horizontal span still available at `y` on the current page after floats.
    fn available_span(&self, content_x: f32, content_width: f32, y: f32) -> (f32, f32) {
        const GAP: f32 = 8.0;
        let mut left = content_x;
        let mut right = content_x + content_width;
        for float in &self.floats {
            if float.page_index != self.page_index {
                continue;
            }
            if y + 0.5 < float.y || y >= float.y + float.height {
                continue;
            }
            match float.side {
                Float::Left => left = left.max(float.x + float.width + GAP),
                Float::Right => right = right.min(float.x - GAP),
                Float::None => {}
            }
        }
        if right - left < 24.0 {
            // No practical room beside the float: fall back to a minimal column.
            right = left + content_width.min(24.0);
        }
        (left, (right - left).max(1.0))
    }

    /// `clear: left/right/both` moves the flow below the matching floats.
    fn apply_clear(&mut self, clear: Clear) {
        let mut target = self.cursor_y;
        let page = self.page_index;
        for float in &self.floats {
            if float.page_index != page {
                continue;
            }
            let relevant = match clear {
                Clear::Left => float.side == Float::Left,
                Clear::Right => float.side == Float::Right,
                Clear::Both => true,
                Clear::None => false,
            };
            if relevant {
                target = target.max(float.y + float.height);
            }
        }
        if target > self.cursor_y {
            self.cursor_y = target;
            let bottom = self.geometry.content_bottom_px();
            if self.cursor_y > bottom - 1.0 {
                self.new_page();
            }
        }
    }

    /// Lay out a floated element beside the current flow and register the occupied band.
    fn layout_float(
        &mut self,
        node: ego_tree::NodeRef<'_, Node>,
        style: &ComputedStyle,
        containing_x: f32,
        containing_width: f32,
    ) {
        if containing_width <= 2.0 {
            return;
        }
        if self.measuring || self.no_pagination {
            // Measuring or inside an absolute box: degrade to a plain block.
            self.layout_block_box(node, style, containing_x, containing_width, None);
            return;
        }
        let side = if style.float == Float::Right {
            Float::Right
        } else {
            Float::Left
        };
        let mut float_style = style.clone();
        float_style.page_break_before = PageBreak::Auto;
        float_style.page_break_after = PageBreak::Auto;
        float_style.break_inside_avoid = false;
        float_style.position = Position::Static;

        let is_image = node
            .value()
            .as_element()
            .is_some_and(|element| element.name() == "img");
        if is_image && float_style.width.is_auto() {
            if let Some(atom) = self.build_image_atom(node, &float_style, containing_width, None) {
                if let AtomKind::Image { width, .. } = atom.kind {
                    float_style.width = Dimension::Px(width);
                }
            }
        } else if float_style.width.is_auto() {
            let natural = self.intrinsic_block_width(node, &float_style, containing_width);
            float_style.width = Dimension::Px(natural);
        }

        let margin_left = float_style.margin[3].resolve(containing_width).max(0.0);
        let margin_right = float_style.margin[1].resolve(containing_width).max(0.0);
        let margin_top = float_style.margin[0].resolve(containing_width).max(0.0);
        let metrics = self.compute_block_metrics(&float_style, containing_x, containing_width);
        let outer_width = (metrics.border_box_width + margin_left + margin_right)
            .min(containing_width)
            .max(1.0);

        let ptop = self.geometry.content_top_px();
        let pbottom = self.geometry.content_bottom_px();
        let page_height = (pbottom - ptop).max(1.0);

        // Measure content height on a scratch page to decide whether it fits here.
        let measured = if is_image {
            let mut h = 0.0f32;
            if let Some(atom) = self.build_image_atom(node, &float_style, containing_width, None) {
                if let AtomKind::Image { height, .. } = atom.kind {
                    h = height;
                }
            }
            h
        } else {
            self.measure_block_height(node, &float_style, containing_x, containing_width)
        };
        let float_height = if measured.is_finite() && measured > 0.0 {
            measured
        } else {
            page_height
        };

        if float_height <= page_height {
            self.ensure_space(float_height + margin_top + 2.0);
        }
        let top_y = self.cursor_y + margin_top;

        // Stack beside floats already occupying this band on the same side.
        let band: Vec<(f32, f32)> = self
            .floats
            .iter()
            .filter(|f| {
                f.page_index == self.page_index
                    && f.side == side
                    && top_y + 0.5 >= f.y
                    && top_y < f.y + f.height
            })
            .map(|f| (f.x, f.width))
            .collect();
        let border_x = match side {
            Float::Right => {
                let mut right_edge = containing_x + containing_width;
                for (fx, _fw) in &band {
                    right_edge = right_edge.min(*fx);
                }
                (right_edge - outer_width + margin_left).max(containing_x + margin_left)
            }
            _ => {
                let mut x = containing_x + margin_left;
                for (fx, fw) in &band {
                    x = x.max(fx + fw + margin_left);
                }
                x
            }
        };

        let page_before = self.page_index;
        let saved_cursor = self.cursor_y;

        if is_image {
            // Paint the image directly; it has no children content to lay out.
            if let Some(atom) = self.build_image_atom(node, &float_style, containing_width, None) {
                if let AtomKind::Image {
                    image_id,
                    width,
                    height,
                } = atom.kind
                {
                    self.pages[page_before].items.push(DrawItem::Image {
                        x: border_x,
                        y: top_y,
                        width,
                        height,
                        image_id,
                    });
                    self.floats.push(FloatBox {
                        page_index: page_before,
                        side,
                        x: border_x - margin_left,
                        y: top_y,
                        width: outer_width,
                        height: (height + margin_top).max(1.0),
                    });
                }
            }
            return;
        }

        // Lay out in place, then restore the main flow position so content continues beside it.
        // Sibling floats must not squeeze the content of this float's own box.
        let saved_floats = std::mem::take(&mut self.floats);
        self.cursor_y = top_y - margin_top;
        self.layout_block_box(
            node,
            &float_style,
            border_x - margin_left,
            containing_width,
            None,
        );
        self.floats = saved_floats;
        let bottom_y = self.cursor_y;
        let page_after = self.page_index;
        self.page_index = page_before;
        self.cursor_y = saved_cursor;
        let _ = page_after;
        let height = (bottom_y - top_y).max(1.0);
        self.floats.push(FloatBox {
            page_index: page_before,
            side,
            x: border_x - margin_left,
            y: top_y,
            width: outer_width,
            height,
        });
    }

    /// Lay out an absolutely positioned box (out of flow) against the nearest
    /// positioned ancestor, or the page content area when there is none.
    fn layout_absolute(
        &mut self,
        node: ego_tree::NodeRef<'_, Node>,
        style: &ComputedStyle,
        _containing_x: f32,
        _containing_width: f32,
    ) {
        let page_area = PosBlock {
            page_index: self.page_index,
            x: self.geometry.content_left_px(),
            y: self.geometry.content_top_px(),
            width: self.geometry.content_width_px(),
            height: (self.geometry.content_bottom_px() - self.geometry.content_top_px()).max(1.0),
        };
        let containing_block = if style.position == Position::Fixed {
            page_area
        } else {
            self.pos_stack.last().cloned().unwrap_or(page_area)
        };

        let mut abs_style = style.clone();
        abs_style.page_break_before = PageBreak::Auto;
        abs_style.page_break_after = PageBreak::Auto;
        abs_style.break_inside_avoid = false;

        let width_base = containing_block.width.max(10.0);
        let left_offset = style.insets[3].map(|edge| edge.resolve(width_base));
        let right_offset = style.insets[1].map(|edge| edge.resolve(width_base));
        let top_offset = style.insets[0].map(|edge| edge.resolve(width_base));
        let bottom_offset = style.insets[2].map(|edge| edge.resolve(width_base));

        // Resolve width: explicit, left+right stretch, or shrink-to-fit.
        if abs_style.width.is_auto() {
            match (left_offset, right_offset) {
                (Some(left), Some(right)) => {
                    abs_style.width = Dimension::Px((containing_block.width - left - right).max(1.0));
                }
                _ => {
                    let natural = self.intrinsic_block_width(node, &abs_style, width_base);
                    abs_style.width = Dimension::Px(natural);
                }
            }
        }
        let metrics = self.compute_block_metrics(&abs_style, 0.0, width_base);
        let box_w = metrics.border_box_width;
        let margin_left = abs_style.margin[3].resolve(width_base).max(0.0);
        let margin_top = abs_style.margin[0].resolve(width_base).max(0.0);

        // Resolve height: explicit, top+bottom stretch, or measured content height.
        let box_h = match abs_style.height {
            Dimension::Px(value) => value.max(1.0),
            Dimension::Percent(percent) => (containing_block.height * percent / 100.0).max(1.0),
            Dimension::Calc { percent, px } => {
                (containing_block.height * percent / 100.0 + px).max(1.0)
            }
            Dimension::Auto => match (top_offset, bottom_offset) {
                (Some(top), Some(bottom)) => {
                    let stretched = (containing_block.height - top - bottom).max(1.0);
                    abs_style.height = Dimension::Px(stretched);
                    stretched
                }
                _ => {
                    let measured =
                        self.measure_block_height(node, &abs_style, 0.0, width_base);
                    if measured.is_finite() && measured > 0.0 {
                        measured
                    } else {
                        containing_block.height.max(1.0)
                    }
                }
            },
        };

        let target_x = match (left_offset, right_offset) {
            (Some(left), _) => containing_block.x + left,
            (None, Some(right)) => containing_block.x + containing_block.width - right - box_w,
            (None, None) => containing_block.x,
        };
        let target_y = match (top_offset, bottom_offset) {
            (Some(top), _) => containing_block.y + top,
            (None, Some(bottom)) => containing_block.y + containing_block.height - bottom - box_h,
            (None, None) => self.cursor_y,
        };

        let saved_cursor = self.cursor_y;
        let saved_page = self.page_index;
        let saved_no_pagination = self.no_pagination;
        self.no_pagination = true;
        let use_page = containing_block
            .page_index
            .min(self.pages.len().saturating_sub(1));
        self.page_index = use_page;
        self.cursor_y = target_y - margin_top;
        if abs_style.display == Display::Table {
            self.layout_table_box(node, &abs_style, target_x - margin_left, width_base);
        } else {
            self.layout_block_box(node, &abs_style, target_x - margin_left, width_base, None);
        }
        self.no_pagination = saved_no_pagination;
        self.cursor_y = saved_cursor;
        self.page_index = saved_page;
    }

    /// Lay out direct children of a flex container: wrapping cards with
    /// `flex-wrap`, `justify-content`, `align-items`, `gap` and `row-gap`.
    fn layout_flex_container(
        &mut self,
        node: ego_tree::NodeRef<'_, Node>,
        container_style: &ComputedStyle,
        content_x: f32,
        content_width: f32,
    ) {
        let mut items: Vec<AtomicBlock> = Vec::new();
        for child in node.children() {
            match child.value() {
                Node::Text(text) => {
                    let raw = text.text.to_string();
                    if raw.trim().is_empty() {
                        continue;
                    }
                    let mut atoms = Vec::new();
                    self.push_text_atoms(&raw, container_style, &mut atoms, None);
                    if atoms.is_empty() {
                        continue;
                    }
                    let lines = self.build_lines_from_atoms(
                        atoms,
                        content_width,
                        0.0,
                        container_style.text_align,
                    );
                    if lines.is_empty() {
                        continue;
                    }
                    let width = lines
                        .iter()
                        .map(|line| line.width)
                        .fold(0.0f32, f32::max)
                        .max(1.0);
                    let height: f32 = lines.iter().map(|line| line.height).sum::<f32>().max(1.0);
                    items.push(AtomicBlock {
                        width,
                        height,
                        padding_left: 0.0,
                        padding_top: 0.0,
                        border_left: 0.0,
                        border_top: 0.0,
                        border: [BorderSide::NONE; 4],
                        background: Color::TRANSPARENT,
                        lines,
                    });
                }
                Node::Element(element) => {
                    if element.name() == "br" {
                        continue;
                    }
                    let Some(child_style) = self.styles.get(&child.id()).cloned() else {
                        continue;
                    };
                    if child_style.display == Display::None {
                        continue;
                    }
                    let block = self.build_atomic_block(child, &child_style, content_width);
                    items.push(block);
                }
                _ => {}
            }
        }
        if items.is_empty() {
            return;
        }

        // Group items into flex lines.
        let column_gap = container_style.column_gap.max(0.0);
        let mut rows: Vec<Vec<AtomicBlock>> = Vec::new();
        let mut current: Vec<AtomicBlock> = Vec::new();
        let mut current_width = 0.0f32;
        for item in items {
            let item_width = item.width.min(content_width).max(1.0);
            let wraps = !current.is_empty()
                && container_style.flex_wrap
                && current_width + column_gap + item_width > content_width + 0.01;
            if wraps {
                rows.push(std::mem::take(&mut current));
                current_width = 0.0;
            }
            current_width = if current.is_empty() {
                item_width
            } else {
                current_width + column_gap + item_width
            };
            current.push(item);
        }
        if !current.is_empty() {
            rows.push(current);
        }

        for (row_index, row) in rows.iter().enumerate() {
            if row_index > 0 && container_style.row_gap > 0.0 {
                self.cursor_y += container_style.row_gap;
            }
            let row_height = row.iter().map(|item| item.height).fold(1.0f32, f32::max);
            self.ensure_space(row_height);
            let y_top = self.cursor_y;

            let count = row.len();
            let items_width: f32 = row
                .iter()
                .map(|item| item.width.min(content_width))
                .sum::<f32>()
                + column_gap * count.saturating_sub(1) as f32;
            let free = (content_width - items_width).max(0.0);

            let mut start_x = content_x;
            let mut spacing = column_gap;
            match container_style.justify_content {
                JustifyContent::FlexStart => {}
                JustifyContent::Center => start_x += free / 2.0,
                JustifyContent::FlexEnd => start_x += free,
                JustifyContent::SpaceBetween => {
                    if count > 1 {
                        spacing = column_gap + free / (count as f32 - 1.0);
                    }
                }
                JustifyContent::SpaceAround => {
                    let each = free / count as f32;
                    start_x += each / 2.0;
                    spacing = column_gap + each;
                }
                JustifyContent::SpaceEvenly => {
                    let each = free / (count as f32 + 1.0);
                    start_x += each;
                    spacing = column_gap + each;
                }
            }

            let mut x = start_x;
            for item in row {
                let item_y = y_top
                    + match container_style.align_items {
                        AlignItems::Center => ((row_height - item.height) / 2.0).max(0.0),
                        AlignItems::FlexEnd => (row_height - item.height).max(0.0),
                        _ => 0.0,
                    };
                let draw_height = if matches!(container_style.align_items, AlignItems::Stretch) {
                    row_height
                } else {
                    item.height
                };
                self.paint_flex_item(item, x, item_y, draw_height);
                x += item.width.min(content_width) + spacing;
            }
            self.cursor_y = y_top + row_height;
        }
    }

    fn paint_flex_item(&mut self, block: &AtomicBlock, x: f32, y: f32, height: f32) {
        let page_index = self.page_index;
        if !block.background.is_transparent() {
            self.pages[page_index].items.push(DrawItem::Rect {
                x,
                y,
                width: block.width,
                height,
                color: block.background,
            });
        }
        let mut borders = border_items(x, y, block.width, height, &block.border);
        self.pages[page_index].items.append(&mut borders);
        let content_x = x + block.border_left + block.padding_left;
        let mut line_y = y + block.border_top + block.padding_top;
        for line in &block.lines {
            self.paint_line(line, content_x, line_y);
            line_y += line.height.max(1.0);
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn flush_inline_batch(
        &mut self,
        batch: &mut Vec<ego_tree::NodeRef<'_, Node>>,
        block_style: &ComputedStyle,
        content_x: f32,
        content_width: f32,
        first_batch: &mut bool,
        lead: &mut Vec<InlineAtom>,
        tail: &mut Vec<InlineAtom>,
        include_tail: bool,
    ) {
        if batch.is_empty() && lead.is_empty() {
            return;
        }
        let nodes = std::mem::take(batch);
        let indent = if *first_batch {
            block_style.text_indent
        } else {
            0.0
        };
        let (batch_x, batch_width) = self.available_span(content_x, content_width, self.cursor_y);
        let mut atoms = std::mem::take(lead);
        for node in nodes {
            self.collect_node_atoms(node, block_style, batch_width, &mut atoms, None);
        }
        if include_tail && !tail.is_empty() {
            atoms.append(tail);
        }
        if atoms.is_empty() {
            return;
        }
        let lines = self.build_lines_from_atoms(atoms, batch_width, indent, block_style.text_align);
        if !lines.is_empty() {
            *first_batch = false;
            self.paint_lines_to_flow(
                &lines,
                batch_x,
                block_style.orphans.max(1) as usize,
                block_style.widows.max(1) as usize,
            );
        }
    }

    /// Paint inline lines, honoring `orphans` / `widows` when an inline block has
    /// to split across pages.
    fn paint_lines_to_flow(
        &mut self,
        lines: &[InlineLine],
        content_x: f32,
        orphans: usize,
        widows: usize,
    ) {
        let total = lines.len();
        if total == 0 {
            return;
        }
        let line_height = |index: usize| lines[index].height.max(1.0);
        let top = self.geometry.content_top_px();
        let bottom = self.geometry.content_bottom_px();
        let orphans = orphans.max(1);
        let widows = widows.max(1);

        let mut start = 0usize;
        while start < total {
            let remaining_height: f32 = (start..total).map(line_height).sum();
            if self.cursor_y + remaining_height <= bottom + 0.01 {
                for index in start..total {
                    let height = line_height(index);
                    let y = self.cursor_y;
                    self.paint_line(&lines[index], content_x, y);
                    self.cursor_y += height;
                }
                break;
            }

            // How many lines fit on the current page starting at `start`?
            let available = (bottom - self.cursor_y).max(0.0);
            let mut fit = 0usize;
            let mut used = 0.0f32;
            while start + fit < total {
                let height = line_height(start + fit);
                if used + height > available + 0.01 {
                    break;
                }
                used += height;
                fit += 1;
            }
            let on_fresh_page = self.cursor_y <= top + 0.5;

            let mut take = fit;
            let mut following = total - start - take;
            // Widows: keep at least `widows` lines for the next page.
            if take > 0 && following > 0 && following < widows {
                take = take.saturating_sub(widows - following);
                following = total - start - take;
            }
            // Orphans: do not strand fewer than `orphans` lines at the bottom.
            if take > 0 && take < orphans && !on_fresh_page && following > 0 {
                take = 0;
            }

            if take == 0 {
                if on_fresh_page {
                    // Fresh page still cannot satisfy the constraints: place one line.
                    let height = line_height(start);
                    let y = self.cursor_y;
                    self.paint_line(&lines[start], content_x, y);
                    self.cursor_y += height;
                    take = 1;
                } else {
                    self.new_page();
                    continue;
                }
            }

            for index in start..(start + take) {
                let height = line_height(index);
                let y = self.cursor_y;
                self.paint_line(&lines[index], content_x, y);
                self.cursor_y += height;
            }
            start += take;
            if start < total {
                self.new_page();
            }
        }
    }

    fn layout_block_box(
        &mut self,
        node: ego_tree::NodeRef<'_, Node>,
        style: &ComputedStyle,
        containing_x: f32,
        containing_width: f32,
        marker: Option<String>,
    ) {
        if style.display == Display::None {
            return;
        }
        if style.page_break_before == PageBreak::Always
            && !self.no_pagination
            && self.cursor_y > self.geometry.content_top_px() + 0.5
        {
            self.new_page();
        }
        if style.break_inside_avoid && !self.measuring {
            self.apply_break_avoid(node, style, containing_x, containing_width);
        }
        let metrics = self.compute_block_metrics(style, containing_x, containing_width);
        self.cursor_y += metrics.margin_top;

        // Keep the box start together with at least one line of content.
        let min_height = metrics.border_top
            + metrics.padding_top
            + metrics.padding_bottom
            + metrics.border_bottom
            + (style.font_size * 1.2).min(40.0);
        self.ensure_space(min_height);

        let border_top_y = self.cursor_y;
        let start_page = self.page_index;
        let content_start_y = border_top_y + metrics.border_top + metrics.padding_top;
        self.cursor_y = content_start_y;

        let target_content_height: Option<f32> = match style.height {
            Dimension::Px(value) => Some(if style.box_sizing_border {
                (value
                    - metrics.padding_top
                    - metrics.padding_bottom
                    - metrics.border_top
                    - metrics.border_bottom)
                    .max(0.0)
            } else {
                value.max(0.0)
            }),
            _ => None,
        };

        let content_x = metrics.content_x;
        let content_width = metrics.content_width;

        if let Some(element) = node.value().as_element() {
            if let Some(id) = element.attr("id") {
                let id = id.trim();
                if !id.is_empty() {
                    self.anchors
                        .entry(id.to_string())
                        .or_insert((self.page_index, border_top_y));
                }
            }
            if let Some(level) = heading_level(element) {
                let title = node_text_content(node);
                if !title.is_empty() {
                    self.outlines.push(OutlineEntry {
                        level,
                        title,
                        page_index: self.page_index,
                        y: border_top_y,
                    });
                }
            }
        }

        if let Some(marker) = marker.as_deref() {
            if !marker.is_empty() {
                self.draw_list_marker(marker, style, content_x, self.cursor_y);
            }
        }

        let establishes_block = matches!(
            style.position,
            Position::Relative | Position::Absolute | Position::Fixed
        );
        if establishes_block {
            self.pos_stack.push(PosBlock {
                page_index: self.page_index,
                x: content_x,
                y: content_start_y,
                width: content_width,
                height: target_content_height.unwrap_or(0.0),
            });
        }
        self.layout_children(node, style, content_x, content_width);
        if establishes_block {
            self.pos_stack.pop();
        }

        let used_content_height = (self.cursor_y - content_start_y).max(0.0);
        if let Some(target) = target_content_height {
            if used_content_height < target {
                self.cursor_y = content_start_y + target;
            }
        }

        self.cursor_y += metrics.padding_bottom + metrics.border_bottom;
        let end_y = self.cursor_y;
        let mut end_page = self.page_index;

        // If the block's content ended right at the top of a fresh page without drawing
        // anything there, keep the decoration on the previous page instead.
        if end_page > start_page
            && end_y <= self.geometry.content_top_px() + 0.5
            && self.pages[end_page].items.is_empty()
            && self.pages[end_page].backgrounds.is_empty()
        {
            end_page -= 1;
            let previous_bottom = self.geometry.content_bottom_px();
            self.paint_block_decorations(
                style,
                &metrics,
                start_page,
                border_top_y,
                end_page,
                previous_bottom,
            );
            self.pages.pop();
            self.page_index = end_page;
            self.cursor_y = previous_bottom;
        } else {
            self.paint_block_decorations(
                style,
                &metrics,
                start_page,
                border_top_y,
                end_page,
                end_y,
            );
        }

        self.cursor_y += metrics.margin_bottom;
        if style.page_break_after == PageBreak::Always && !self.no_pagination {
            self.new_page();
        }
    }

    fn paint_block_decorations(
        &mut self,
        style: &ComputedStyle,
        metrics: &BlockMetrics,
        start_page: usize,
        top_y: f32,
        end_page: usize,
        end_y: f32,
    ) {
        let content_top = self.geometry.content_top_px();
        let content_bottom = self.geometry.content_bottom_px();
        let x = metrics.border_box_x;
        let width = metrics.border_box_width;

        // Resolve the background image once (also registers it in the image store).
        let bg_image = style.background_image.as_deref().and_then(|src| {
            let id = self.images.load(src, self.options.base_path.as_deref())?;
            let image = self.images.get(id)?;
            Some((id, image.width as f32, image.height as f32))
        });

        let mut fragments: Vec<(usize, f32, f32)> = Vec::new();
        if start_page == end_page {
            if end_y > top_y + 0.01 {
                fragments.push((start_page, top_y, end_y));
            }
        } else {
            fragments.push((start_page, top_y, content_bottom.max(top_y + 1.0)));
            for page in (start_page + 1)..end_page {
                fragments.push((page, content_top, content_bottom));
            }
            if end_y > content_top + 0.5 {
                fragments.push((end_page, content_top, end_y));
            }
        }

        for (page_index, top, bottom) in fragments {
            if page_index >= self.pages.len() || bottom <= top + 0.01 {
                continue;
            }
            let height = bottom - top;
            let radius = resolve_border_radius(style, width, height);
            let with_shadow = page_index == start_page;
            let mut items = box_background_items(style, x, top, width, height, radius, with_shadow);
            if let Some((image_id, image_w, image_h)) = bg_image {
                items.extend(self.background_image_items(
                    style, image_id, image_w, image_h, x, top, width, height,
                ));
            }
            if radius.iter().any(|r| *r > 0.01) {
                items.extend(rounded_border_items(x, top, width, height, radius, &metrics.border));
            } else {
                items.extend(border_items(x, top, width, height, &metrics.border));
            }
            if items.is_empty() {
                continue;
            }
            let page = &mut self.pages[page_index];
            let mut combined = items;
            combined.append(&mut page.backgrounds);
            page.backgrounds = combined;
        }
    }

    /// Move an unbreakable block (`break-inside: avoid`) to the next page when it
    /// does not fit in the remaining space.
    fn apply_break_avoid(
        &mut self,
        node: ego_tree::NodeRef<'_, Node>,
        style: &ComputedStyle,
        containing_x: f32,
        containing_width: f32,
    ) {
        if !style.break_inside_avoid
            || self.measuring
            || self.no_pagination
            || style.display == Display::None
        {
            return;
        }
        // Nothing on this page yet, or the element is taller than a page: keep the flow.
        if self.cursor_y <= self.geometry.content_top_px() + 0.5 {
            return;
        }
        let height = self.measure_block_height(node, style, containing_x, containing_width);
        let bottom = self.geometry.content_bottom_px();
        if height.is_finite() && self.cursor_y + height > bottom + 0.01 {
            self.new_page();
        }
    }

    /// Lay the block out on a scratch page to learn its natural height without
    /// committing any content, links, outlines or anchors.
    fn measure_block_height(
        &mut self,
        node: ego_tree::NodeRef<'_, Node>,
        style: &ComputedStyle,
        containing_x: f32,
        containing_width: f32,
    ) -> f32 {
        let saved_measuring = self.measuring;
        let saved_pages = std::mem::take(&mut self.pages);
        let saved_page_index = self.page_index;
        let saved_cursor = self.cursor_y;
        let saved_links = std::mem::take(&mut self.links);
        let saved_outlines = std::mem::take(&mut self.outlines);
        let saved_anchors = std::mem::take(&mut self.anchors);
        let saved_floats = std::mem::take(&mut self.floats);
        let saved_positions = std::mem::take(&mut self.pos_stack);
        let saved_no_pagination = self.no_pagination;

        self.measuring = true;
        self.no_pagination = false;
        self.pages = vec![PageCanvas::default()];
        self.page_index = 0;
        self.cursor_y = self.geometry.content_top_px();
        self.layout_child_block(node, style, containing_x, containing_width);
        let height = if self.pages.len() > 1 {
            f32::INFINITY
        } else {
            self.cursor_y - self.geometry.content_top_px()
        };

        self.measuring = saved_measuring;
        self.no_pagination = saved_no_pagination;
        self.pages = saved_pages;
        self.page_index = saved_page_index;
        self.cursor_y = saved_cursor;
        self.links = saved_links;
        self.outlines = saved_outlines;
        self.anchors = saved_anchors;
        self.floats = saved_floats;
        self.pos_stack = saved_positions;
        height
    }

    /// Tile/reposition a background image inside one box fragment (clipped to it).
    #[allow(clippy::too_many_arguments)]
    fn background_image_items(
        &self,
        style: &ComputedStyle,
        image_id: usize,
        image_w: f32,
        image_h: f32,
        box_x: f32,
        box_y: f32,
        box_w: f32,
        box_h: f32,
    ) -> Vec<DrawItem> {
        if box_w <= 0.0 || box_h <= 0.0 || image_w <= 0.0 || image_h <= 0.0 {
            return Vec::new();
        }
        let (tile_w, tile_h) = match style.background_size {
            BackgroundSize::Auto => (image_w, image_h),
            BackgroundSize::Cover => {
                let scale = (box_w / image_w).max(box_h / image_h);
                (image_w * scale, image_h * scale)
            }
            BackgroundSize::Contain => {
                let scale = (box_w / image_w).min(box_h / image_h);
                (image_w * scale, image_h * scale)
            }
            BackgroundSize::Explicit(width, height) => {
                match (width.resolve(box_w), height.resolve(box_h)) {
                    (Some(w), Some(h)) => (w, h),
                    (Some(w), None) => (w, image_h * w / image_w),
                    (None, Some(h)) => (image_w * h / image_h, h),
                    (None, None) => (image_w, image_h),
                }
            }
        };
        if tile_w < 1.0 || tile_h < 1.0 {
            return Vec::new();
        }
        let position = style.background_position;
        let offset_x = position[0].resolve(box_w - tile_w);
        let offset_y = position[1].resolve(box_h - tile_h);

        let repeat_x = matches!(
            style.background_repeat,
            BackgroundRepeat::Repeat | BackgroundRepeat::RepeatX
        );
        let repeat_y = matches!(
            style.background_repeat,
            BackgroundRepeat::Repeat | BackgroundRepeat::RepeatY
        );

        const MAX_TILES: usize = 400;
        let mut tiles: Vec<(f32, f32)> = Vec::new();
        if repeat_x && repeat_y {
            let anchor_x = box_x + offset_x;
            let anchor_y = box_y + offset_y;
            let k_min_x = ((box_x - anchor_x) / tile_w).floor() as i32;
            let k_max_x = ((box_x + box_w - anchor_x) / tile_w).ceil() as i32;
            let k_min_y = ((box_y - anchor_y) / tile_h).floor() as i32;
            let k_max_y = ((box_y + box_h - anchor_y) / tile_h).ceil() as i32;
            'outer: for ky in k_min_y..=k_max_y {
                for kx in k_min_x..=k_max_x {
                    let tx = anchor_x + kx as f32 * tile_w;
                    let ty = anchor_y + ky as f32 * tile_h;
                    if tx + tile_w <= box_x + 0.01
                        || tx >= box_x + box_w - 0.01
                        || ty + tile_h <= box_y + 0.01
                        || ty >= box_y + box_h - 0.01
                    {
                        continue;
                    }
                    tiles.push((tx, ty));
                    if tiles.len() >= MAX_TILES {
                        break 'outer;
                    }
                }
            }
        } else if repeat_x {
            let anchor_x = box_x + offset_x;
            let ty = box_y + offset_y;
            let k_min = ((box_x - anchor_x) / tile_w).floor() as i32;
            let k_max = ((box_x + box_w - anchor_x) / tile_w).ceil() as i32;
            for kx in k_min..=k_max {
                let tx = anchor_x + kx as f32 * tile_w;
                if tx + tile_w <= box_x + 0.01 || tx >= box_x + box_w - 0.01 {
                    continue;
                }
                tiles.push((tx, ty));
                if tiles.len() >= MAX_TILES {
                    break;
                }
            }
        } else if repeat_y {
            let tx = box_x + offset_x;
            let anchor_y = box_y + offset_y;
            let k_min = ((box_y - anchor_y) / tile_h).floor() as i32;
            let k_max = ((box_y + box_h - anchor_y) / tile_h).ceil() as i32;
            for ky in k_min..=k_max {
                let ty = anchor_y + ky as f32 * tile_h;
                if ty + tile_h <= box_y + 0.01 || ty >= box_y + box_h - 0.01 {
                    continue;
                }
                tiles.push((tx, ty));
                if tiles.len() >= MAX_TILES {
                    break;
                }
            }
        } else {
            tiles.push((box_x + offset_x, box_y + offset_y));
        }

        tiles
            .into_iter()
            .map(|(tx, ty)| DrawItem::ClippedImage {
                clip_x: box_x,
                clip_y: box_y,
                clip_w: box_w,
                clip_h: box_h,
                x: tx,
                y: ty,
                width: tile_w,
                height: tile_h,
                image_id,
            })
            .collect()
    }

    fn draw_list_marker(
        &mut self,
        marker: &str,
        style: &ComputedStyle,
        content_x: f32,
        y_top: f32,
    ) {
        let primary = self.resolve_font(style);
        let size = style.font_size;
        let pieces = self.fonts.shape_text(primary, marker, size);
        let width: f32 = pieces.iter().map(|piece| piece.width_px).sum();
        if width <= 0.0 {
            return;
        }
        let ascent = self.fonts.ascent_px(primary, size);
        let x = content_x - width - (size * 0.4).max(4.0);
        if x < 0.0 {
            return;
        }
        self.push_item(DrawItem::Text(TextDraw {
            x,
            baseline: y_top + ascent,
            pieces,
            size_px: size,
            color: style.color,
            underline: false,
            strike: false,
            shadows: style.text_shadow.clone(),
        }));
    }

    fn list_marker_text(&self, style: &ComputedStyle, index: i64) -> String {
        if style.list_style_none {
            return String::new();
        }
        match style.list_style_type {
            ListStyleType::Disc => "•".to_string(),
            ListStyleType::Circle => "◦".to_string(),
            ListStyleType::Square => "▪".to_string(),
            ListStyleType::Decimal => format!("{index}."),
            ListStyleType::LowerAlpha => format!("{}.", alpha_label(index, false)),
            ListStyleType::UpperAlpha => format!("{}.", alpha_label(index, true)),
            ListStyleType::None => String::new(),
        }
    }

    // ------------------------------------------------------------------
    // Inline layout
    // ------------------------------------------------------------------

    fn inline_style_info_linked(
        &mut self,
        style: &ComputedStyle,
        link: Option<String>,
    ) -> InlineStyleInfo {
        let primary_font = self.resolve_font(style);
        InlineStyleInfo {
            primary_font,
            font_size: style.font_size,
            color: style.color,
            background: style.background,
            line_height_px: style.line_height.resolve(style.font_size),
            underline: style.underline,
            strike: style.strike,
            white_space: style.white_space,
            link,
            shadows: style.text_shadow.clone(),
        }
    }

    fn collect_node_atoms(
        &mut self,
        node: ego_tree::NodeRef<'_, Node>,
        inherited_style: &ComputedStyle,
        max_width: f32,
        atoms: &mut Vec<InlineAtom>,
        link: Option<String>,
    ) {
        match node.value() {
            Node::Text(text) => {
                let raw = text.text.to_string();
                self.push_text_atoms(&raw, inherited_style, atoms, link);
            }
            Node::Element(element) => {
                let tag = element.name();
                let style = self
                    .styles
                    .get(&node.id())
                    .cloned()
                    .unwrap_or_else(|| inherited_style.clone());
                if style.display == Display::None {
                    return;
                }
                let mut link = link;
                if tag == "a" {
                    if let Some(href) = element.attr("href") {
                        let href = href.trim();
                        if !href.is_empty() {
                            link = Some(href.to_string());
                        }
                    }
                }
                if style.display == Display::Table {
                    // Inline context containing a table: degrade to inline text flow.
                }
                if tag == "br" {
                    let info = self.inline_style_info_linked(&style, link);
                    atoms.push(InlineAtom {
                        kind: AtomKind::Break,
                        style: info,
                        is_space: false,
                    });
                    return;
                }
                if tag == "img" {
                    if let Some(atom) =
                        self.build_image_atom(node, &style, max_width, link.clone())
                    {
                        atoms.push(atom);
                    }
                    return;
                }
                if tag == "svg" {
                    if let Some(atom) = self.build_svg_atom(node, &style, max_width) {
                        atoms.push(atom);
                    }
                    return;
                }
                if style.display == Display::InlineBlock {
                    let info = self.inline_style_info_linked(&style, link);
                    let block = self.build_atomic_block(node, &style, max_width);
                    atoms.push(InlineAtom {
                        kind: AtomKind::Atomic(Box::new(block)),
                        style: info,
                        is_space: false,
                    });
                    return;
                }
                for child in node.children() {
                    self.collect_node_atoms(child, &style, max_width, atoms, link.clone());
                }
            }
            _ => {}
        }
    }

    fn collect_atoms_for_children(
        &mut self,
        node: ego_tree::NodeRef<'_, Node>,
        style: &ComputedStyle,
        max_width: f32,
    ) -> Vec<InlineAtom> {
        let mut atoms = Vec::new();
        for child in node.children() {
            self.collect_node_atoms(child, style, max_width, &mut atoms, None);
        }
        atoms
    }

    fn push_units(&mut self, text: String, info: &InlineStyleInfo, atoms: &mut Vec<InlineAtom>) {
        if text.is_empty() {
            return;
        }
        for unit in tokenize_units(&text) {
            if let Some(atom) = self.make_text_atom(&unit, info, false) {
                atoms.push(atom);
            }
        }
    }

    fn make_text_atom(
        &mut self,
        text: &str,
        info: &InlineStyleInfo,
        is_space: bool,
    ) -> Option<InlineAtom> {
        if text.is_empty() {
            return None;
        }
        let pieces = self.fonts.shape_text(info.primary_font, text, info.font_size);
        let width: f32 = pieces.iter().map(|piece| piece.width_px).sum();
        Some(InlineAtom {
            kind: AtomKind::Text {
                text: text.to_string(),
                pieces,
                width,
            },
            style: info.clone(),
            is_space,
        })
    }

    fn push_text_atoms(
        &mut self,
        raw: &str,
        style: &ComputedStyle,
        atoms: &mut Vec<InlineAtom>,
        link: Option<String>,
    ) {
        if raw.is_empty() {
            return;
        }
        let text = apply_text_transform(raw, style.text_transform);
        let info = self.inline_style_info_linked(style, link);
        let white_space = style.white_space;

        if white_space.preserves_newlines() {
            let normalized = text.replace("\r\n", "\n").replace('\r', "\n");
            for (index, line) in normalized.split('\n').enumerate() {
                if index > 0 {
                    atoms.push(InlineAtom {
                        kind: AtomKind::Break,
                        style: info.clone(),
                        is_space: false,
                    });
                }
                if line.is_empty() {
                    continue;
                }
                if white_space.preserves_spaces() {
                    let mut buffer = String::new();
                    for ch in line.chars() {
                        if ch == ' ' || ch == '\t' {
                            if !buffer.is_empty() {
                                self.push_units(std::mem::take(&mut buffer), &info, atoms);
                            }
                            let spaces = if ch == '\t' { "    " } else { " " };
                            for space in spaces.chars() {
                                if let Some(atom) =
                                    self.make_text_atom(&space.to_string(), &info, true)
                                {
                                    atoms.push(atom);
                                }
                            }
                        } else {
                            buffer.push(ch);
                        }
                    }
                    if !buffer.is_empty() {
                        self.push_units(buffer, &info, atoms);
                    }
                } else {
                    // pre-line: collapse spaces, keep the hard newline.
                    let mut pending_space = false;
                    let mut buffer = String::new();
                    for ch in line.chars() {
                        if ch == ' ' || ch == '\t' {
                            if !buffer.is_empty() {
                                self.push_units(std::mem::take(&mut buffer), &info, atoms);
                            }
                            pending_space = true;
                        } else {
                            if pending_space {
                                if let Some(atom) = self.make_text_atom(" ", &info, true) {
                                    atoms.push(atom);
                                }
                                pending_space = false;
                            }
                            buffer.push(ch);
                        }
                    }
                    if !buffer.is_empty() {
                        self.push_units(buffer, &info, atoms);
                    }
                }
            }
            return;
        }

        // normal / nowrap: collapse all whitespace runs into a single space.
        let mut buffer = String::new();
        let mut pending_space = false;
        for ch in text.chars() {
            if ch.is_whitespace() {
                if !buffer.is_empty() {
                    self.push_units(std::mem::take(&mut buffer), &info, atoms);
                }
                pending_space = true;
            } else {
                if pending_space {
                    if let Some(atom) = self.make_text_atom(" ", &info, true) {
                        atoms.push(atom);
                    }
                    pending_space = false;
                }
                buffer.push(ch);
            }
        }
        if !buffer.is_empty() {
            self.push_units(buffer, &info, atoms);
        }
    }

    fn build_image_atom(
        &mut self,
        node: ego_tree::NodeRef<'_, Node>,
        style: &ComputedStyle,
        max_width: f32,
        link: Option<String>,
    ) -> Option<InlineAtom> {
        let src = node.value().as_element()?.attr("src")?;
        let image_id = self
            .images
            .load(src, self.options.base_path.as_deref())?;
        let (intrinsic_w, intrinsic_h) = {
            let image = self.images.get(image_id)?;
            (image.width as f32, image.height as f32)
        };

        let mut width = style.width.resolve(max_width);
        let height_specified = match style.height {
            Dimension::Px(value) => Some(value),
            Dimension::Percent(percent) => Some(intrinsic_h * percent / 100.0),
            Dimension::Calc { percent, px } => {
                Some((intrinsic_h * percent / 100.0 + px).max(1.0))
            }
            Dimension::Auto => None,
        };
        let mut height = height_specified;
        match (width, height) {
            (Some(w), Some(h)) => {
                width = Some(w);
                height = Some(h);
            }
            (Some(w), None) => {
                height = Some(if intrinsic_w > 0.0 {
                    intrinsic_h * w / intrinsic_w
                } else {
                    intrinsic_h
                });
            }
            (None, Some(h)) => {
                width = Some(if intrinsic_h > 0.0 {
                    intrinsic_w * h / intrinsic_h
                } else {
                    intrinsic_w
                });
            }
            (None, None) => {
                width = Some(intrinsic_w);
                height = Some(intrinsic_h);
            }
        }

        if let Some(max_w) = style.max_width.resolve(max_width) {
            if max_w > 0.0 && width.unwrap_or(0.0) > max_w {
                let old_w = width.unwrap_or(intrinsic_w);
                width = Some(max_w);
                if height_specified.is_none() && old_w > 0.0 {
                    height = Some(
                        height.unwrap_or(intrinsic_h) * max_w / old_w,
                    );
                }
            }
        }

        let width = width.unwrap_or(intrinsic_w).max(1.0);
        let height = height.unwrap_or(intrinsic_h).max(1.0);
        let info = self.inline_style_info_linked(style, link);
        Some(InlineAtom {
            kind: AtomKind::Image {
                image_id,
                width,
                height,
            },
            style: info,
            is_space: false,
        })
    }

    /// Build an inline atom for an `<svg>` element (parsed into vector paths).
    fn build_svg_atom(
        &mut self,
        node: ego_tree::NodeRef<'_, Node>,
        style: &ComputedStyle,
        max_width: f32,
    ) -> Option<InlineAtom> {
        let element = ElementRef::wrap(node)?;
        let markup = element.html();
        let graphic = crate::html::svg_inline::parse_inline_svg(&markup)?;
        let natural_w = graphic.width.max(1.0);
        let natural_h = graphic.height.max(1.0);

        let width = style.width.resolve(max_width);
        let height_specified = match style.height {
            Dimension::Px(value) => Some(value),
            Dimension::Calc { percent, px } => {
                Some((natural_h * percent / 100.0 + px).max(1.0))
            }
            _ => None,
        };
        let height = height_specified;
        let (final_w, final_h) = match (width, height) {
            (Some(w), Some(h)) => (w.max(1.0), h.max(1.0)),
            (Some(w), None) => {
                let h = natural_h * w / natural_w;
                (w.max(1.0), h.max(1.0))
            }
            (None, Some(h)) => {
                let w = natural_w * h / natural_h;
                (w.max(1.0), h.max(1.0))
            }
            (None, None) => {
                let mut w = natural_w;
                let mut h = natural_h;
                if let Some(max_w) = style.max_width.resolve(max_width) {
                    if max_w > 0.0 && w > max_w {
                        h *= max_w / w;
                        w = max_w;
                    }
                }
                (w.max(1.0), h.max(1.0))
            }
        };
        // Keep `max-width` when an explicit width was given.
        let (final_w, final_h) = if let Some(max_w) = style.max_width.resolve(max_width) {
            if max_w > 0.0 && final_w > max_w {
                let scale = max_w / final_w;
                (max_w, final_h * scale)
            } else {
                (final_w, final_h)
            }
        } else {
            (final_w, final_h)
        };

        let graphic = graphic.scaled_to(final_w, final_h);
        let info = self.inline_style_info_linked(style, None);
        Some(InlineAtom {
            kind: AtomKind::Vector {
                graphic,
                width: final_w,
                height: final_h,
            },
            style: info,
            is_space: false,
        })
    }

    fn build_atomic_block(
        &mut self,
        node: ego_tree::NodeRef<'_, Node>,
        style: &ComputedStyle,
        max_width: f32,
    ) -> AtomicBlock {
        let metrics = self.compute_block_metrics(style, 0.0, max_width);
        let box_extra =
            metrics.padding_left + metrics.padding_right + metrics.border_left + metrics.border_right;

        let (content_width, lines) = if style.width.is_auto() {
            let natural_atoms = self.collect_atoms_for_children(node, style, max_width.max(100.0));
            let natural_lines = self.build_lines_from_atoms(
                natural_atoms,
                max_width.max(100.0),
                0.0,
                style.text_align,
            );
            let natural = natural_lines
                .iter()
                .map(|line| line.width)
                .fold(0.0f32, f32::max);
            let content_width = natural.min((max_width - box_extra).max(1.0));
            let atoms = self.collect_atoms_for_children(node, style, content_width);
            let lines = self.build_lines_from_atoms(atoms, content_width, 0.0, style.text_align);
            (content_width, lines)
        } else {
            let content_width = metrics.content_width;
            let atoms = self.collect_atoms_for_children(node, style, content_width);
            let lines = self.build_lines_from_atoms(atoms, content_width, 0.0, style.text_align);
            (content_width, lines)
        };

        let mut content_height: f32 = lines.iter().map(|line| line.height).sum();
        if let Dimension::Px(value) = style.height {
            let target = if style.box_sizing_border {
                (value
                    - metrics.padding_top
                    - metrics.padding_bottom
                    - metrics.border_top
                    - metrics.border_bottom)
                    .max(0.0)
            } else {
                value.max(0.0)
            };
            content_height = content_height.max(target);
        }

        AtomicBlock {
            width: (content_width + box_extra).max(1.0),
            height: (content_height
                + metrics.padding_top
                + metrics.padding_bottom
                + metrics.border_top
                + metrics.border_bottom)
                .max(1.0),
            padding_left: metrics.padding_left,
            padding_top: metrics.padding_top,
            border_left: metrics.border_left,
            border_top: metrics.border_top,
            border: style.border,
            background: style.background,
            lines,
        }
    }

    fn build_lines_from_atoms(
        &mut self,
        atoms: Vec<InlineAtom>,
        max_width: f32,
        first_indent: f32,
        align: TextAlign,
    ) -> Vec<InlineLine> {
        let mut lines: Vec<InlineLine> = Vec::new();
        let mut current: Vec<InlineAtom> = Vec::new();
        let mut width = 0.0f32;
        let mut indent = first_indent.max(0.0).min(max_width * 0.8);
        let mut available = (max_width - indent).max(1.0);

        for atom in atoms {
            if matches!(atom.kind, AtomKind::Break) {
                let height = atom.style.line_height_px.max(1.0);
                let has_content = current.iter().any(|item| !item.is_space);
                if current.is_empty() || !has_content {
                    current.clear();
                    lines.push(InlineLine::spacer_at(height, indent, available, align));
                } else if let Some(line) =
                    self.finish_line(&mut current, indent, available, align)
                {
                    lines.push(line);
                } else {
                    current.clear();
                }
                width = 0.0;
                indent = 0.0;
                available = max_width;
                continue;
            }

            if atom.is_space {
                let has_content = current.iter().any(|item| !item.is_space);
                let preserves_spaces = atom.style.white_space.preserves_spaces();
                if !has_content && !preserves_spaces {
                    continue;
                }
                if current.last().map(|last| last.is_space).unwrap_or(false) && !preserves_spaces {
                    continue;
                }
                width += atom_width(&atom);
                current.push(atom);
                continue;
            }

            let atom_w = atom_width(&atom);
            let allows_wrap = atom.style.white_space.allows_wrap();
            let has_content = current.iter().any(|item| !item.is_space);
            if allows_wrap && has_content && width + atom_w > available + 0.01 {
                if let Some(line) = self.finish_line(&mut current, indent, available, align) {
                    lines.push(line);
                } else {
                    current.clear();
                }
                width = 0.0;
                indent = 0.0;
                available = max_width;
            }

            // Break overly long text atoms character by character when allowed.
            if allows_wrap && atom_w > available + 0.01 {
                if let AtomKind::Text { text, .. } = &atom.kind {
                    if text.chars().count() > 1 {
                        let text = text.clone();
                        let info = atom.style.clone();
                        for ch in text.chars() {
                            let Some(sub) = self.make_text_atom(&ch.to_string(), &info, false)
                            else {
                                continue;
                            };
                            let sub_w = atom_width(&sub);
                            if current.iter().any(|item| !item.is_space)
                                && width + sub_w > available + 0.01
                            {
                                if let Some(line) =
                                    self.finish_line(&mut current, indent, available, align)
                                {
                                    lines.push(line);
                                } else {
                                    current.clear();
                                }
                                width = 0.0;
                                indent = 0.0;
                                available = max_width;
                            }
                            width += sub_w;
                            current.push(sub);
                        }
                        continue;
                    }
                }
            }

            width += atom_w;
            current.push(atom);
        }

        if !current.is_empty() {
            if let Some(line) = self.finish_line(&mut current, indent, available, align) {
                lines.push(line);
            }
        }

        if let Some(last) = lines.last_mut() {
            last.is_last = true;
        }
        lines
    }

    fn finish_line(
        &mut self,
        atoms: &mut Vec<InlineAtom>,
        indent: f32,
        available: f32,
        align: TextAlign,
    ) -> Option<InlineLine> {
        while let Some(last) = atoms.last() {
            if last.is_space && !last.style.white_space.preserves_spaces() {
                atoms.pop();
            } else {
                break;
            }
        }
        let has_content = atoms.iter().any(|atom| !atom.is_space);
        if !has_content {
            atoms.clear();
            return None;
        }

        let mut tokens = Vec::with_capacity(atoms.len());
        let mut x = 0.0f32;
        let mut max_above = 0.0f32;
        let mut max_below = 0.0f32;
        let mut max_line_height = 0.0f32;

        for atom in atoms.iter() {
            let (ascent, descent, line_height) = self.atom_metrics(atom);
            let content_height = ascent + descent;
            let leading = line_height - content_height;
            let above = ascent + leading / 2.0;
            let below = descent + leading / 2.0;
            max_above = max_above.max(above);
            max_below = max_below.max(below);
            max_line_height = max_line_height.max(line_height);
            let width = atom_width(atom);
            let kind = atom_to_token(atom);
            tokens.push(PositionedToken {
                x,
                width,
                ascent,
                descent,
                kind,
            });
            x += width;
        }
        atoms.clear();

        let mut height = (max_above + max_below).max(max_line_height).max(1.0);
        let mut baseline = max_above.max(0.0);
        if baseline > height {
            height = baseline + max_below.max(0.0);
        }
        baseline = baseline.min(height);

        Some(InlineLine {
            tokens,
            width: x,
            height,
            baseline,
            indent,
            available,
            align,
            is_last: false,
        })
    }

    fn atom_metrics(&self, atom: &InlineAtom) -> (f32, f32, f32) {
        match &atom.kind {
            AtomKind::Text { .. } => {
                let ascent = self
                    .fonts
                    .ascent_px(atom.style.primary_font, atom.style.font_size);
                let descent = self
                    .fonts
                    .descent_px(atom.style.primary_font, atom.style.font_size);
                (ascent, descent, atom.style.line_height_px.max(1.0))
            }
            AtomKind::Image { height, .. } => (*height, 0.0, *height),
            AtomKind::Vector { height, .. } => (*height, 0.0, *height),
            AtomKind::Atomic(block) => (block.height, 0.0, block.height),
            AtomKind::Break => (0.0, 0.0, atom.style.line_height_px.max(1.0)),
        }
    }

    // ------------------------------------------------------------------
    // Painting
    // ------------------------------------------------------------------

    fn paint_line(&mut self, line: &InlineLine, start_x: f32, y_top: f32) {
        let reference = line.available.max(line.width).max(1.0);
        let offset = match line.align {
            TextAlign::Left => 0.0,
            TextAlign::Center => ((reference - line.width) / 2.0).max(0.0),
            TextAlign::Right => (reference - line.width).max(0.0),
            TextAlign::Justify => 0.0,
        };
        let mut extra_per_space = 0.0f32;
        if line.align == TextAlign::Justify && !line.is_last && line.width > 0.0 {
            let spaces = line
                .tokens
                .iter()
                .filter(|token| is_space_token(token))
                .count();
            if spaces > 0 {
                extra_per_space = (line.available - line.width).max(0.0) / spaces as f32;
            }
        }
        let baseline_y = y_top + line.baseline;
        let mut extra_cursor = 0.0f32;
        let mut run: Option<PendingTextRun> = None;

        for token in &line.tokens {
            let x = start_x + line.indent + offset + token.x + extra_cursor;
            let mergeable = extra_per_space <= 0.0;

            if mergeable {
                if let TokenKind::Text {
                    text,
                    pieces,
                    size_px,
                    color,
                    underline,
                    strike,
                    background,
                    link,
                    shadows,
                } = &token.kind
                {
                    let same_style = run.as_ref().is_none_or(|current| {
                        current.size_px == *size_px
                            && current.color == *color
                            && current.underline == *underline
                            && current.strike == *strike
                            && current.background == *background
                            && current.link == *link
                            && current.shadows == *shadows
                    });
                    if !same_style {
                        self.flush_text_run(run.take(), baseline_y);
                    }
                    if !background.is_transparent() && !text.trim().is_empty() {
                        self.push_item(DrawItem::Rect {
                            x,
                            y: baseline_y - token.ascent,
                            width: token.width,
                            height: (token.ascent + token.descent).max(size_px * 0.9),
                            color: *background,
                        });
                    }
                    if let Some(current) = run.as_mut() {
                        append_pieces(&mut current.pieces, pieces);
                        current.width += token.width;
                    } else {
                        run = Some(PendingTextRun {
                            x,
                            width: token.width,
                            pieces: pieces.clone(),
                            size_px: *size_px,
                            color: *color,
                            underline: *underline,
                            strike: *strike,
                            background: *background,
                            ascent: token.ascent,
                            descent: token.descent,
                            link: link.clone(),
                            shadows: shadows.clone(),
                        });
                    }
                    if extra_per_space > 0.0 && is_space_token(token) {
                        extra_cursor += extra_per_space;
                    }
                    continue;
                }
            }

            self.flush_text_run(run.take(), baseline_y);
            self.paint_token(token, x, y_top, line.baseline);
            if extra_per_space > 0.0 && is_space_token(token) {
                extra_cursor += extra_per_space;
            }
        }
        self.flush_text_run(run.take(), baseline_y);
    }

    fn flush_text_run(&mut self, run: Option<PendingTextRun>, baseline_y: f32) {
        let Some(run) = run else {
            return;
        };
        if run.pieces.is_empty() {
            return;
        }
        if let Some(href) = run.link.clone() {
            if !href.is_empty() {
                self.record_link(
                    &href,
                    run.x,
                    baseline_y - run.ascent,
                    run.width,
                    run.ascent + run.descent,
                );
            }
        }
        self.push_item(DrawItem::Text(TextDraw {
            x: run.x,
            baseline: baseline_y,
            pieces: run.pieces,
            size_px: run.size_px,
            color: run.color,
            underline: run.underline,
            strike: run.strike,
            shadows: run.shadows,
        }));
        if run.underline {
            self.push_item(DrawItem::Rect {
                x: run.x,
                y: baseline_y + run.size_px * 0.12,
                width: run.width,
                height: (run.size_px * 0.06).max(1.0),
                color: run.color,
            });
        }
        if run.strike {
            self.push_item(DrawItem::Rect {
                x: run.x,
                y: baseline_y - run.size_px * 0.28,
                width: run.width,
                height: (run.size_px * 0.06).max(1.0),
                color: run.color,
            });
        }
    }

    fn paint_token(&mut self, token: &PositionedToken, x: f32, line_top: f32, baseline_offset: f32) {
        let baseline_y = line_top + baseline_offset;
        match &token.kind {
            TokenKind::Text {
                text,
                pieces,
                size_px,
                color,
                underline,
                strike,
                background,
                link,
                shadows,
            } => {
                if let Some(href) = link {
                    if !href.is_empty() && !text.trim().is_empty() {
                        self.record_link(
                            href,
                            x,
                            baseline_y - token.ascent,
                            token.width,
                            token.ascent + token.descent,
                        );
                    }
                }
                if !background.is_transparent() && !text.trim().is_empty() {
                    self.push_item(DrawItem::Rect {
                        x,
                        y: baseline_y - token.ascent,
                        width: token.width,
                        height: (token.ascent + token.descent).max(size_px * 0.9),
                        color: *background,
                    });
                }
                self.push_item(DrawItem::Text(TextDraw {
                    x,
                    baseline: baseline_y,
                    pieces: pieces.clone(),
                    size_px: *size_px,
                    color: *color,
                    underline: *underline,
                    strike: *strike,
                    shadows: shadows.clone(),
                }));
                if *underline {
                    self.push_item(DrawItem::Rect {
                        x,
                        y: baseline_y + size_px * 0.12,
                        width: token.width,
                        height: (size_px * 0.06).max(1.0),
                        color: *color,
                    });
                }
                if *strike {
                    self.push_item(DrawItem::Rect {
                        x,
                        y: baseline_y - size_px * 0.28,
                        width: token.width,
                        height: (size_px * 0.06).max(1.0),
                        color: *color,
                    });
                }
            }
            TokenKind::Image {
                image_id,
                height,
                link,
            } => {
                if let Some(href) = link {
                    if !href.is_empty() {
                        self.record_link(href, x, baseline_y - *height, token.width, *height);
                    }
                }
                self.push_item(DrawItem::Image {
                    x,
                    y: baseline_y - *height,
                    width: token.width,
                    height: *height,
                    image_id: *image_id,
                });
            }
            TokenKind::Vector {
                graphic,
                width,
                height,
            } => {
                self.push_item(DrawItem::Vector {
                    x,
                    y: baseline_y - *height,
                    width: *width,
                    height: *height,
                    graphic: graphic.clone(),
                });
            }
            TokenKind::Atomic(block) => {
                let box_y = baseline_y - block.height;
                self.paint_atomic_block(block, x, box_y);
            }
        }
    }

    fn record_link(&mut self, href: &str, x: f32, y: f32, width: f32, height: f32) {
        let href = href.trim();
        if href.is_empty() || width <= 0.0 {
            return;
        }
        let target = if let Some(id) = href.strip_prefix('#') {
            LinkTarget::Destination(id.to_string())
        } else if href == "#" || href.is_empty() {
            return;
        } else {
            LinkTarget::Uri(href.to_string())
        };
        self.links.push(LinkArea {
            page_index: self.page_index,
            x,
            y,
            width,
            height: height.max(6.0),
            target,
        });
    }

    fn paint_atomic_block(&mut self, block: &AtomicBlock, x: f32, y: f32) {
        {
            let page = &mut self.pages[self.page_index];
            if !block.background.is_transparent() {
                page.items.push(DrawItem::Rect {
                    x,
                    y,
                    width: block.width,
                    height: block.height,
                    color: block.background,
                });
            }
            let mut borders = border_items(x, y, block.width, block.height, &block.border);
            page.items.append(&mut borders);
        }
        let content_x = x + block.border_left + block.padding_left;
        let mut line_y = y + block.border_top + block.padding_top;
        for line in &block.lines {
            self.paint_line(line, content_x, line_y);
            line_y += line.height.max(1.0);
        }
    }

    // ------------------------------------------------------------------
    // Tables
    // ------------------------------------------------------------------

    fn is_table_row(&self, node: ego_tree::NodeRef<'_, Node>) -> bool {
        self.styles
            .get(&node.id())
            .is_some_and(|style| style.display == Display::TableRow)
    }

    fn collect_table_rows<'d>(
        &self,
        table: ego_tree::NodeRef<'d, Node>,
    ) -> (
        Vec<ego_tree::NodeRef<'d, Node>>,
        Vec<ego_tree::NodeRef<'d, Node>>,
    ) {
        let mut headers = Vec::new();
        let mut bodies = Vec::new();
        for child in table.children() {
            if !child.value().is_element() {
                continue;
            }
            let Some(style) = self.styles.get(&child.id()) else {
                continue;
            };
            match style.display {
                Display::TableHeaderGroup => {
                    for row in child.children() {
                        if row.value().is_element() && self.is_table_row(row) {
                            headers.push(row);
                        }
                    }
                }
                Display::TableFooterGroup | Display::TableRowGroup => {
                    for row in child.children() {
                        if row.value().is_element() && self.is_table_row(row) {
                            bodies.push(row);
                        }
                    }
                }
                Display::TableRow => bodies.push(child),
                _ => {}
            }
        }
        (headers, bodies)
    }

    fn table_row_cells<'d>(
        &self,
        row: ego_tree::NodeRef<'d, Node>,
    ) -> Vec<(ego_tree::NodeRef<'d, Node>, ComputedStyle, usize, usize)> {
        let mut cells = Vec::new();
        for child in row.children() {
            let Some(element) = child.value().as_element() else {
                continue;
            };
            let Some(style) = self.styles.get(&child.id()) else {
                continue;
            };
            if style.display != Display::TableCell {
                continue;
            }
            let colspan = element
                .attr("colspan")
                .and_then(|value| value.trim().parse::<usize>().ok())
                .unwrap_or(1)
                .clamp(1, 64);
            let rowspan = element
                .attr("rowspan")
                .and_then(|value| value.trim().parse::<usize>().ok())
                .unwrap_or(1)
                .clamp(1, 64);
            cells.push((child, style.clone(), colspan, rowspan));
        }
        cells
    }

    /// Declared `colgroup` / `col` widths, in table column order.
    fn collect_col_widths(&self, table: ego_tree::NodeRef<'_, Node>) -> Vec<Option<Dimension>> {
        let mut widths: Vec<Option<Dimension>> = Vec::new();
        let declared = |id: NodeId| -> Option<Dimension> {
            self.styles
                .get(&id)
                .map(|style| style.width)
                .filter(|width| !width.is_auto())
        };
        for child in table.children() {
            let Some(element) = child.value().as_element() else {
                continue;
            };
            match element.name() {
                "colgroup" => {
                    let group_span = element
                        .attr("span")
                        .and_then(|value| value.trim().parse::<usize>().ok())
                        .unwrap_or(1)
                        .clamp(1, 64);
                    let mut has_cols = false;
                    for col in child.children() {
                        let Some(col_element) = col.value().as_element() else {
                            continue;
                        };
                        if col_element.name() != "col" {
                            continue;
                        }
                        has_cols = true;
                        let span = col_element
                            .attr("span")
                            .and_then(|value| value.trim().parse::<usize>().ok())
                            .unwrap_or(1)
                            .clamp(1, 64);
                        let width = declared(col.id());
                        for _ in 0..span {
                            widths.push(width);
                        }
                    }
                    if !has_cols {
                        let width = declared(child.id());
                        for _ in 0..group_span {
                            widths.push(width);
                        }
                    }
                }
                "col" => {
                    let span = element
                        .attr("span")
                        .and_then(|value| value.trim().parse::<usize>().ok())
                        .unwrap_or(1)
                        .clamp(1, 64);
                    let width = declared(child.id());
                    for _ in 0..span {
                        widths.push(width);
                    }
                }
                _ => {}
            }
        }
        widths
    }

    fn cell_intrinsic_width(
        &mut self,
        cell: ego_tree::NodeRef<'_, Node>,
        style: &ComputedStyle,
    ) -> f32 {
        let atoms = self.collect_atoms_for_children(cell, style, 2000.0);
        let mut max_width = 0.0f32;
        let mut current = 0.0f32;
        for atom in atoms {
            if matches!(atom.kind, AtomKind::Break) {
                max_width = max_width.max(current);
                current = 0.0;
            } else {
                current += atom_width(&atom);
            }
        }
        max_width = max_width.max(current);
        let padding = style.padding[1].resolve(0.0) + style.padding[3].resolve(0.0);
        let border = style.border[1].effective_width() + style.border[3].effective_width();
        (max_width + padding + border).clamp(12.0, 2000.0)
    }

    fn layout_table_box(
        &mut self,
        node: ego_tree::NodeRef<'_, Node>,
        style: &ComputedStyle,
        containing_x: f32,
        containing_width: f32,
    ) {
        if style.display == Display::None {
            return;
        }
        if style.page_break_before == PageBreak::Always
            && !self.no_pagination
            && self.cursor_y > self.geometry.content_top_px() + 0.5
        {
            self.new_page();
        }
        if style.break_inside_avoid && !self.measuring {
            self.apply_break_avoid(node, style, containing_x, containing_width);
        }
        let mut metrics = self.compute_block_metrics(style, containing_x, containing_width);
        self.cursor_y += metrics.margin_top;

        let border_attr = node
            .value()
            .as_element()
            .and_then(|element| element.attr("border"))
            .and_then(|value| value.trim().parse::<f32>().ok())
            .filter(|value| *value > 0.0)
            .unwrap_or(0.0);

        let min_height = metrics.border_top + metrics.padding_top + metrics.border_bottom + metrics.padding_bottom + 24.0;
        self.ensure_space(min_height);

        let border_top_y = self.cursor_y;
        let start_page = self.page_index;
        let table_x = metrics.content_x;
        let table_width = metrics.content_width;
        self.cursor_y = border_top_y + metrics.border_top + metrics.padding_top;

        let (header_rows, body_rows) = self.collect_table_rows(node);
        let header_count = header_rows.len();
        let all_rows: Vec<ego_tree::NodeRef<'_, Node>> =
            header_rows.iter().chain(body_rows.iter()).copied().collect();
        let row_count = all_rows.len();

        // 1. Grid placement: resolve colspan/rowspan into (row, column) slots.
        let rows_raw: Vec<Vec<(ego_tree::NodeRef<'_, Node>, ComputedStyle, usize, usize)>> =
            all_rows.iter().map(|row| self.table_row_cells(*row)).collect();
        let mut occupied: Vec<Vec<bool>> = vec![Vec::new(); row_count];
        let mut placements: Vec<Vec<(ego_tree::NodeRef<'_, Node>, ComputedStyle, usize, usize, usize)>> =
            vec![Vec::new(); row_count];
        for (row_index, cells) in rows_raw.into_iter().enumerate() {
            let mut col = 0usize;
            for (cell_node, style, colspan, rowspan) in cells {
                while col < occupied[row_index].len() && occupied[row_index][col] {
                    col += 1;
                }
                let col_span = colspan.max(1);
                let mut row_span = rowspan.max(1).min(row_count - row_index).max(1);
                // Header rows repeat on every page: keep their cells inside the header band.
                if row_index < header_count {
                    row_span = row_span.min(header_count - row_index);
                }
                for rr in row_index..(row_index + row_span).min(row_count) {
                    let needed = col + col_span;
                    if occupied[rr].len() < needed {
                        occupied[rr].resize(needed, false);
                    }
                    for cc in col..needed {
                        occupied[rr][cc] = true;
                    }
                }
                placements[row_index].push((cell_node, style, col_span, row_span, col));
                col += col_span;
            }
        }
        let col_declared = self.collect_col_widths(node);
        let column_count = occupied
            .iter()
            .map(Vec::len)
            .max()
            .unwrap_or(0)
            .max(col_declared.len());

        let mut widths = vec![0.0f32; column_count];
        if column_count > 0 {
            let mut fixed: Vec<Option<f32>> = vec![None; column_count];
            let mut percent: Vec<Option<f32>> = vec![None; column_count];
            let mut intrinsic: Vec<f32> = vec![12.0; column_count];
            for (index, declared) in col_declared.iter().enumerate() {
                match declared {
                    Some(Dimension::Px(value)) => fixed[index] = Some(*value),
                    Some(Dimension::Percent(value)) => percent[index] = Some(*value),
                    _ => {}
                }
            }

            for row_slots in &placements {
                for (cell_node, cell_style, colspan, _rowspan, cell_col) in row_slots {
                    let col = *cell_col;
                    let span = (*colspan).min(column_count.saturating_sub(col).max(1));
                    if span == 0 {
                        break;
                    }
                    if span == 1 {
                        match cell_style.width {
                            Dimension::Px(value) => {
                                let value = if cell_style.box_sizing_border {
                                    value
                                } else {
                                    value
                                        + cell_style.padding[1].resolve(0.0)
                                        + cell_style.padding[3].resolve(0.0)
                                        + cell_style.border[1].effective_width()
                                        + cell_style.border[3].effective_width()
                                };
                                fixed[col] = Some(fixed[col].map_or(value, |old| old.max(value)));
                            }
                            Dimension::Percent(value) => {
                                percent[col] = Some(percent[col].map_or(value, |old| old.max(value)));
                            }
                            Dimension::Calc { .. } | Dimension::Auto => {}
                        }
                    }
                    let intrinsic_cell = self.cell_intrinsic_width(*cell_node, cell_style);
                    let per_column = intrinsic_cell / span as f32;
                    for c in col..(col + span).min(column_count) {
                        if span > 1 && (fixed[c].is_some() || percent[c].is_some()) {
                            // Explicit columns keep their width; still allow intrinsic to grow if needed.
                        }
                        intrinsic[c] = intrinsic[c].max(per_column);
                    }
                }
            }

            // Auto-width tables shrink to fit their content like browsers do.
            let mut base = table_width;
            if style.width.is_auto() && percent.iter().all(Option::is_none) {
                let preferred: f32 = (0..column_count)
                    .map(|index| {
                        fixed[index].unwrap_or_else(|| intrinsic[index].max(12.0))
                    })
                    .sum();
                if preferred < table_width {
                    base = preferred.max(12.0);
                    metrics.content_width = base;
                    metrics.border_box_width = base
                        + metrics.padding_left
                        + metrics.padding_right
                        + metrics.border_left
                        + metrics.border_right;
                }
            }
            let fixed_total: f32 = fixed.iter().flatten().sum();
            let percent_total: f32 = percent.iter().flatten().map(|p| p / 100.0 * base).sum();
            let auto_cols: Vec<usize> = (0..column_count)
                .filter(|&index| fixed[index].is_none() && percent[index].is_none())
                .collect();
            let auto_weight: f32 = auto_cols
                .iter()
                .map(|&index| intrinsic[index].max(12.0))
                .sum();
            let remaining = (base - fixed_total - percent_total).max(0.0);

            for index in 0..column_count {
                widths[index] = if let Some(value) = fixed[index] {
                    value
                } else if let Some(value) = percent[index] {
                    base * value / 100.0
                } else if auto_weight > 0.0 {
                    remaining * intrinsic[index].max(12.0) / auto_weight
                } else {
                    0.0
                };
            }
            let total: f32 = widths.iter().sum();
            if total > base + 0.01 && total > 0.0 {
                let scale = base / total;
                for width in &mut widths {
                    *width *= scale;
                }
            }
        }

        // 3. Prepare cells (threaded layout lines, natural heights) and row heights.
        let mut prepared: Vec<Vec<PreparedCell>> = Vec::with_capacity(row_count);
        for row_slots in &placements {
            let mut row_cells = Vec::with_capacity(row_slots.len());
            for (cell_node, cell_style, colspan, rowspan, cell_col) in row_slots {
                let col = *cell_col;
                let end_col = (col + *colspan).min(widths.len());
                let cell_x = table_x + widths[..col.min(widths.len())].iter().sum::<f32>();
                let cell_width = widths[col.min(widths.len())..end_col]
                    .iter()
                    .sum::<f32>()
                    .max(8.0);
                let mut cell = cell_style.clone();
                for side in 0..4 {
                    if !cell.border[side].is_visible() && border_attr > 0.0 {
                        cell.border[side] = BorderSide {
                            width: border_attr.max(1.0),
                            style: BorderStyle::Solid,
                            color: Color::rgb(128, 128, 128),
                        };
                    }
                }
                let border = cell.border;
                let cell_metrics = self.compute_block_metrics(&cell, cell_x, cell_width);
                let lines = self.build_cell_lines(*cell_node, &cell, cell_metrics.content_width);
                let natural_height: f32 = lines.iter().map(|line| line.height).sum::<f32>().max(0.0);
                let explicit_height = match cell.height {
                    Dimension::Px(value) => Some(if cell.box_sizing_border {
                        (value
                            - cell_metrics.padding_top
                            - cell_metrics.padding_bottom
                            - cell_metrics.border_top
                            - cell_metrics.border_bottom)
                            .max(0.0)
                    } else {
                        value.max(0.0)
                    }),
                    _ => None,
                };
                let content_height = natural_height.max(explicit_height.unwrap_or(0.0));
                row_cells.push(PreparedCell {
                    style: cell,
                    metrics: cell_metrics,
                    border,
                    lines,
                    content_height,
                    cell_x,
                    cell_width,
                    rowspan: *rowspan,
                });
            }
            prepared.push(row_cells);
        }

        let mut row_heights = vec![0.0f32; row_count];
        for (row_index, row_cells) in prepared.iter().enumerate() {
            for cell in row_cells {
                if cell.rowspan == 1 {
                    row_heights[row_index] = row_heights[row_index].max(cell.total_height());
                }
            }
        }
        // A rowspan cell taller than the sum of its spanned rows pushes down the last row.
        for (row_index, row_cells) in prepared.iter().enumerate() {
            for cell in row_cells {
                if cell.rowspan > 1 {
                    let end = (row_index + cell.rowspan).min(row_count);
                    let needed = cell.total_height();
                    let used: f32 = row_heights[row_index..end].iter().sum();
                    if needed > used + 0.01 {
                        let last = end.saturating_sub(1);
                        row_heights[last] += needed - used;
                    }
                }
            }
        }

        // 4. Paginate by row groups: rows tied together by a rowspan stay on one page.
        if all_rows.is_empty() {
            self.cursor_y += style.font_size * 0.5;
        } else {
            if header_count > 0
                && self.emit_table_row_group(
                    0,
                    header_count,
                    &prepared,
                    &row_heights,
                    table_x,
                    true,
                )
            {
                let _ = self.emit_table_row_group(
                    0,
                    header_count,
                    &prepared,
                    &row_heights,
                    table_x,
                    false,
                );
            }
            let mut row_index = header_count;
            while row_index < row_count {
                let mut end = row_index + 1;
                loop {
                    let mut expanded = end;
                    for r in row_index..end.min(prepared.len()) {
                        for cell in &prepared[r] {
                            let span_end = (r + cell.rowspan).min(row_count);
                            if span_end > expanded {
                                expanded = span_end;
                            }
                        }
                    }
                    if expanded <= end {
                        break;
                    }
                    end = expanded.min(row_count);
                }
                let end = end.min(row_count).max(row_index + 1);
                if self.emit_table_row_group(
                    row_index,
                    end,
                    &prepared,
                    &row_heights,
                    table_x,
                    true,
                ) {
                    if header_count > 0 {
                        let _ = self.emit_table_row_group(
                            0,
                            header_count,
                            &prepared,
                            &row_heights,
                            table_x,
                            false,
                        );
                    }
                    let _ = self.emit_table_row_group(
                        row_index,
                        end,
                        &prepared,
                        &row_heights,
                        table_x,
                        false,
                    );
                }
                row_index = end;
            }
        }

        self.cursor_y += metrics.padding_bottom + metrics.border_bottom;
        let end_y = self.cursor_y;
        let end_page = self.page_index;
        self.paint_block_decorations(style, &metrics, start_page, border_top_y, end_page, end_y);
        self.cursor_y += metrics.margin_bottom;
        if style.page_break_after == PageBreak::Always && !self.no_pagination {
            self.new_page();
        }
    }

    /// Paint rows `row_start..row_end` as one atomic group. Returns `true` when the
    /// group was moved to a fresh page (caller must repaint headers and the group).
    fn emit_table_row_group(
        &mut self,
        row_start: usize,
        row_end: usize,
        prepared: &[Vec<PreparedCell>],
        row_heights: &[f32],
        _table_x: f32,
        allow_break: bool,
    ) -> bool {
        if row_end <= row_start || row_end > prepared.len() {
            return false;
        }
        let group_height: f32 = row_heights[row_start..row_end].iter().sum();
        if allow_break
            && self.cursor_y + group_height > self.geometry.content_bottom_px() + 0.01
            && self.cursor_y > self.geometry.content_top_px() + 0.5
        {
            self.new_page();
            return true;
        }

        let mut row_y = self.cursor_y;
        for r in row_start..row_end {
            for cell in &prepared[r] {
                let y = row_y;
                let width = cell.cell_width;
                let height: f32 = if cell.rowspan <= 1 {
                    row_heights[r]
                } else {
                    let end_row = (r + cell.rowspan).min(row_heights.len());
                    row_heights[r..end_row].iter().sum()
                };
                let x = cell.cell_x;
                let page_index = self.page_index;

                let cell_radius = resolve_border_radius(&cell.style, width, height);
                let mut bg_items =
                    box_background_items(&cell.style, x, y, width, height, cell_radius, false);
                self.pages[page_index].backgrounds.append(&mut bg_items);
                for side in 0..4 {
                    let border = cell.border[side];
                    if !border.is_visible() {
                        continue;
                    }
                    let (x1, y1, x2, y2) = match side {
                        0 => (x, y, x + width, y),
                        1 => (x + width, y, x + width, y + height),
                        2 => (x, y + height, x + width, y + height),
                        _ => (x, y, x, y + height),
                    };
                    self.pages[page_index].backgrounds.push(DrawItem::BorderLine {
                        x1,
                        y1,
                        x2,
                        y2,
                        width: border.width,
                        color: border.color,
                        style: border.style,
                    });
                }

                let inner_height = (height
                    - cell.metrics.padding_top
                    - cell.metrics.padding_bottom
                    - cell.metrics.border_top
                    - cell.metrics.border_bottom)
                    .max(0.0);
                let extra = (inner_height - cell.content_height).max(0.0);
                let vertical_offset = match cell.style.vertical_align {
                    VerticalAlign::Top => 0.0,
                    VerticalAlign::Middle => extra / 2.0,
                    VerticalAlign::Bottom => extra,
                };
                let mut line_y = y
                    + cell.metrics.border_top
                    + cell.metrics.padding_top
                    + vertical_offset;
                let text_x = cell.metrics.content_x;
                for line in &cell.lines {
                    self.paint_line(line, text_x, line_y);
                    line_y += line.height.max(1.0);
                }
            }
            row_y += row_heights[r];
        }
        self.cursor_y += group_height;
        false
    }

    fn build_cell_lines(
        &mut self,
        cell: ego_tree::NodeRef<'_, Node>,
        style: &ComputedStyle,
        width: f32,
    ) -> Vec<InlineLine> {
        let mut lines = Vec::new();
        self.build_block_lines_into_cell(cell, style, width, &mut lines, 0);
        if let Some(last) = lines.last_mut() {
            last.is_last = true;
        }
        lines
    }

    fn build_block_lines_into_cell(
        &mut self,
        node: ego_tree::NodeRef<'_, Node>,
        style: &ComputedStyle,
        width: f32,
        lines: &mut Vec<InlineLine>,
        depth: usize,
    ) {
        if depth > 16 {
            return;
        }
        let mut batch: Vec<ego_tree::NodeRef<'_, Node>> = Vec::new();
        let mut first_batch = true;

        for child in node.children() {
            match child.value() {
                Node::Text(_) => batch.push(child),
                Node::Element(element) => {
                    let tag = element.name();
                    if tag == "br" || tag == "img" {
                        batch.push(child);
                        continue;
                    }
                    let Some(child_style) = self.styles.get(&child.id()).cloned() else {
                        continue;
                    };
                    if child_style.display == Display::None {
                        continue;
                    }
                    if matches!(child_style.display, Display::Inline | Display::InlineBlock) {
                        batch.push(child);
                        continue;
                    }
                    self.flush_cell_batch(&mut batch, style, width, lines, &mut first_batch);
                    let margin_top = child_style.margin[0].resolve(width).max(0.0);
                    let margin_bottom = child_style.margin[2].resolve(width).max(0.0);
                    let margin_left = child_style.margin[3].resolve(width);
                    let margin_right = child_style.margin[1].resolve(width);
                    let padding_left = child_style.padding[3].resolve(width);
                    let padding_right = child_style.padding[1].resolve(width);
                    let border_left = child_style.border[3].effective_width();
                    let border_right = child_style.border[1].effective_width();
                    let border_top = child_style.border[0].effective_width();
                    let border_bottom = child_style.border[2].effective_width();
                    let padding_top = child_style.padding[0].resolve(width);
                    let padding_bottom = child_style.padding[2].resolve(width);

                    if child_style.display == Display::TableRow {
                        // Flatten table rows inside cells: cells become blocks side by side is not
                        // supported; render their content sequentially as stacked text.
                    }
                    if margin_top + padding_top + border_top > 0.5 {
                        lines.push(InlineLine::spacer(
                            margin_top + padding_top + border_top,
                        ));
                    }
                    let inner_width = (width
                        - margin_left
                        - margin_right
                        - padding_left
                        - padding_right
                        - border_left
                        - border_right)
                        .max(10.0);
                    let start_index = lines.len();
                    self.build_block_lines_into_cell(child, &child_style, inner_width, lines, depth + 1);
                    let offset = margin_left + padding_left + border_left;
                    if offset.abs() > 0.1 {
                        for line in &mut lines[start_index..] {
                            line.indent += offset;
                        }
                    }
                    let bottom_extra = padding_bottom + border_bottom + margin_bottom;
                    if bottom_extra > 0.5 {
                        lines.push(InlineLine::spacer(bottom_extra));
                    }
                }
                _ => {}
            }
        }
        self.flush_cell_batch(&mut batch, style, width, lines, &mut first_batch);
    }

    fn flush_cell_batch(
        &mut self,
        batch: &mut Vec<ego_tree::NodeRef<'_, Node>>,
        style: &ComputedStyle,
        width: f32,
        lines: &mut Vec<InlineLine>,
        first_batch: &mut bool,
    ) {
        if batch.is_empty() {
            return;
        }
        let nodes = std::mem::take(batch);
        let mut atoms = Vec::new();
        for node in nodes {
            self.collect_node_atoms(node, style, width, &mut atoms, None);
        }
        if atoms.is_empty() {
            return;
        }
        let indent = if *first_batch {
            style.text_indent
        } else {
            0.0
        };
        let mut built = self.build_lines_from_atoms(atoms, width, indent, style.text_align);
        if !built.is_empty() {
            *first_batch = false;
            lines.append(&mut built);
        }
    }
}

fn heading_level(element: &scraper::node::Element) -> Option<u8> {
    match element.name() {
        "h1" => Some(1),
        "h2" => Some(2),
        "h3" => Some(3),
        "h4" => Some(4),
        "h5" => Some(5),
        "h6" => Some(6),
        _ => {
            if let Some(level) = element
                .attr("data-outline-level")
                .and_then(|value| value.trim().parse::<u8>().ok())
            {
                Some(level.clamp(1, 6))
            } else if element.attr("data-outline").is_some() {
                Some(1)
            } else {
                None
            }
        }
    }
}

fn node_text_content(node: ego_tree::NodeRef<'_, Node>) -> String {
    let mut text = String::new();
    for descendant in node.descendants() {
        if let Some(part) = descendant.value().as_text() {
            let piece = part.text.to_string();
            if piece.trim().is_empty() {
                text.push(' ');
            } else {
                text.push_str(&piece);
            }
        }
    }
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn append_pieces(target: &mut Vec<ShapedPiece>, pieces: &[ShapedPiece]) {
    for piece in pieces {
        if let Some(last) = target.last_mut() {
            if last.font_id == piece.font_id {
                last.glyphs.extend(piece.glyphs.iter().cloned());
                last.width_px += piece.width_px;
                continue;
            }
        }
        target.push(piece.clone());
    }
}

fn atom_width(atom: &InlineAtom) -> f32 {
    match &atom.kind {
        AtomKind::Text { width, .. } => *width,
        AtomKind::Break => 0.0,
        AtomKind::Image { width, .. } => *width,
        AtomKind::Vector { width, .. } => *width,
        AtomKind::Atomic(block) => block.width,
    }
}

fn atom_to_token(atom: &InlineAtom) -> TokenKind {
    match &atom.kind {
        AtomKind::Text { text, pieces, .. } => TokenKind::Text {
            text: text.clone(),
            pieces: pieces.clone(),
            size_px: atom.style.font_size,
            color: atom.style.color,
            underline: atom.style.underline,
            strike: atom.style.strike,
            background: atom.style.background,
            link: atom.style.link.clone(),
            shadows: atom.style.shadows.clone(),
        },
        AtomKind::Image { image_id, height, .. } => TokenKind::Image {
            image_id: *image_id,
            height: *height,
            link: atom.style.link.clone(),
        },
        AtomKind::Vector {
            graphic,
            width,
            height,
        } => TokenKind::Vector {
            graphic: graphic.clone(),
            width: *width,
            height: *height,
        },
        AtomKind::Atomic(block) => TokenKind::Atomic(block.clone()),
        AtomKind::Break => TokenKind::Text {
            text: String::new(),
            pieces: Vec::new(),
            size_px: atom.style.font_size,
            color: atom.style.color,
            underline: false,
            strike: false,
            background: Color::TRANSPARENT,
            link: None,
            shadows: Vec::new(),
        },
    }
}

fn is_space_token(token: &PositionedToken) -> bool {
    match &token.kind {
        TokenKind::Text { text, .. } => text.chars().all(char::is_whitespace),
        _ => false,
    }
}

fn translate_draw_item(item: &mut DrawItem, dx: f32, dy: f32) {
    match item {
        DrawItem::Rect { x, y, .. }
        | DrawItem::Image { x, y, .. }
        | DrawItem::RoundedRect { x, y, .. }
        | DrawItem::GradientRect { x, y, .. }
        | DrawItem::RoundedRectStroke { x, y, .. }
        | DrawItem::Vector { x, y, .. } => {
            *x += dx;
            *y += dy;
        }
        DrawItem::ClippedImage {
            clip_x,
            clip_y,
            x,
            y,
            ..
        } => {
            *clip_x += dx;
            *clip_y += dy;
            *x += dx;
            *y += dy;
        }
        DrawItem::BorderLine {
            x1, y1, x2, y2, ..
        } => {
            *x1 += dx;
            *y1 += dy;
            *x2 += dx;
            *y2 += dy;
        }
        DrawItem::Text(text) => {
            text.x += dx;
            text.baseline += dy;
        }
        DrawItem::Group { items, .. } => {
            for child in items.iter_mut() {
                translate_draw_item(child, dx, dy);
            }
        }
    }
}

/// Compose two CSS affine matrices: `first` applied after `second` (`first * second`).
fn multiply_matrix(first: [f32; 6], second: [f32; 6]) -> [f32; 6] {
    let [a1, b1, c1, d1, e1, f1] = first;
    let [a2, b2, c2, d2, e2, f2] = second;
    [
        a1 * a2 + c1 * b2,
        b1 * a2 + d1 * b2,
        a1 * c2 + c1 * d2,
        b1 * c2 + d1 * d2,
        a1 * e2 + c1 * f2 + e1,
        b1 * e2 + d1 * f2 + f1,
    ]
}

/// Resolve `border-radius` corner radii (TL, TR, BR, BL) against a box size.
fn resolve_border_radius(style: &ComputedStyle, width: f32, height: f32) -> [f32; 4] {
    let base = width.min(height).max(0.0);
    let mut radii = [0.0f32; 4];
    for (index, value) in style.border_radius.iter().enumerate() {
        radii[index] = match value {
            crate::html::style::EdgeValue::Px(px) => px.max(0.0),
            crate::html::style::EdgeValue::Percent(percent) => (base * percent / 100.0).max(0.0),
            crate::html::style::EdgeValue::Calc { percent, px } => {
                (base * percent / 100.0 + px).max(0.0)
            }
            crate::html::style::EdgeValue::Auto => 0.0,
        };
    }
    clamp_radius(radii, width, height)
}

fn clamp_radius(mut radii: [f32; 4], width: f32, height: f32) -> [f32; 4] {    let pairs = [
        (radii[0] + radii[1], width),
        (radii[3] + radii[2], width),
        (radii[0] + radii[3], height),
        (radii[1] + radii[2], height),
    ];
    let mut scale = 1.0f32;
    for (sum, limit) in pairs {
        if sum > limit && sum > 0.0 && limit > 0.0 {
            scale = scale.min(limit / sum);
        }
    }
    if scale < 1.0 {
        for radius in &mut radii {
            *radius *= scale;
        }
    }
    radii
}

/// Background, gradient, box-shadow and border items for one box.
fn box_background_items(
    style: &ComputedStyle,
    x: f32,
    y: f32,
    width: f32,
    height: f32,
    radius: [f32; 4],
    with_shadow: bool,
) -> Vec<DrawItem> {
    let mut items = Vec::new();
    if with_shadow {
        for shadow in &style.box_shadow {
            if shadow.inset || shadow.color.is_transparent() {
                continue;
            }
            let base_alpha = shadow.color.a;
            if shadow.blur > 0.5 {
                // Approximate a soft blur with three layered translucent boxes.
                const LAYERS: usize = 3;
                for layer in 0..LAYERS {
                    let t = (layer + 1) as f32 / LAYERS as f32;
                    let expand = shadow.spread + shadow.blur * (1.0 - t * 0.75);
                    let alpha = ((base_alpha as f32) * 0.42).round().clamp(1.0, 255.0) as u8;
                    let color = Color::rgba(shadow.color.r, shadow.color.g, shadow.color.b, alpha);
                    let sx = x + shadow.offset_x - expand;
                    let sy = y + shadow.offset_y - expand;
                    let sw = (width + expand * 2.0).max(0.0);
                    let sh = (height + expand * 2.0).max(0.0);
                    if sw <= 0.0 || sh <= 0.0 {
                        continue;
                    }
                    let layer_radius = expanded_shadow_radius(radius, expand, sw, sh);
                    items.push(rounded_or_rect(sx, sy, sw, sh, layer_radius, color));
                }
            } else {
                let expand = shadow.spread;
                let sx = x + shadow.offset_x - expand;
                let sy = y + shadow.offset_y - expand;
                let sw = (width + expand * 2.0).max(0.0);
                let sh = (height + expand * 2.0).max(0.0);
                if sw <= 0.0 || sh <= 0.0 {
                    continue;
                }
                let layer_radius = expanded_shadow_radius(radius, expand, sw, sh);
                items.push(rounded_or_rect(sx, sy, sw, sh, layer_radius, shadow.color));
            }
        }
    }
    if let Some(gradient) = &style.background_gradient {
        items.push(DrawItem::GradientRect {
            x,
            y,
            width,
            height,
            radius,
            gradient: gradient.clone(),
        });
    } else if !style.background.is_transparent() && width > 0.0 && height > 0.0 {
        items.push(rounded_or_rect(x, y, width, height, radius, style.background));
    }
    items
}

/// Grow corner radii by `expand` (zero-radius corners stay sharp).
fn expanded_shadow_radius(radius: [f32; 4], expand: f32, width: f32, height: f32) -> [f32; 4] {
    let grown = [
        if radius[0] > 0.0 { radius[0] + expand } else { 0.0 },
        if radius[1] > 0.0 { radius[1] + expand } else { 0.0 },
        if radius[2] > 0.0 { radius[2] + expand } else { 0.0 },
        if radius[3] > 0.0 { radius[3] + expand } else { 0.0 },
    ];
    clamp_radius([grown[0].max(0.0), grown[1].max(0.0), grown[2].max(0.0), grown[3].max(0.0)], width, height)
}

fn rounded_or_rect(
    x: f32,
    y: f32,
    width: f32,
    height: f32,
    radius: [f32; 4],
    color: Color,
) -> DrawItem {
    if radius.iter().any(|r| *r > 0.01) {
        DrawItem::RoundedRect {
            x,
            y,
            width,
            height,
            radius,
            color,
        }
    } else {
        DrawItem::Rect {
            x,
            y,
            width,
            height,
            color,
        }
    }
}

/// Border items for a rounded box. A uniform border becomes one stroked
/// rounded path; mixed side widths/colors fall back to straight edges.
fn rounded_border_items(
    x: f32,
    y: f32,
    width: f32,
    height: f32,
    radius: [f32; 4],
    border: &[BorderSide; 4],
) -> Vec<DrawItem> {
    let mut visible = Vec::new();
    for side in border {
        if side.is_visible() {
            visible.push(*side);
        }
    }
    if visible.is_empty() {
        return Vec::new();
    }
    let first = visible[0];
    let uniform = visible.len() == 4
        && visible.iter().all(|side| {
            (side.width - first.width).abs() < 0.01
                && side.style == first.style
                && side.color == first.color
        });
    if !uniform {
        return border_items(x, y, width, height, border);
    }
    vec![DrawItem::RoundedRectStroke {
        x,
        y,
        width,
        height,
        radius,
        line_width: first.width,
        color: first.color,
        style: first.style,
    }]
}

fn border_items(x: f32, y: f32, width: f32, height: f32, border: &[BorderSide; 4]) -> Vec<DrawItem> {
    let mut items = Vec::new();
    // top
    if border[0].is_visible() {
        let side = border[0];
        let bw = side.width.min(height.max(0.0)).max(0.5);
        if side.style == BorderStyle::Solid || side.style == BorderStyle::Double {
            items.push(DrawItem::Rect {
                x,
                y,
                width,
                height: bw,
                color: side.color,
            });
        } else {
            items.push(DrawItem::BorderLine {
                x1: x,
                y1: y + bw / 2.0,
                x2: x + width,
                y2: y + bw / 2.0,
                width: bw,
                color: side.color,
                style: side.style,
            });
        }
    }
    // right
    if border[1].is_visible() {
        let side = border[1];
        let bw = side.width.min(width.max(0.0)).max(0.5);
        if side.style == BorderStyle::Solid || side.style == BorderStyle::Double {
            items.push(DrawItem::Rect {
                x: x + width - bw,
                y,
                width: bw,
                height,
                color: side.color,
            });
        } else {
            items.push(DrawItem::BorderLine {
                x1: x + width - bw / 2.0,
                y1: y,
                x2: x + width - bw / 2.0,
                y2: y + height,
                width: bw,
                color: side.color,
                style: side.style,
            });
        }
    }
    // bottom
    if border[2].is_visible() {
        let side = border[2];
        let bw = side.width.min(height.max(0.0)).max(0.5);
        if side.style == BorderStyle::Solid || side.style == BorderStyle::Double {
            items.push(DrawItem::Rect {
                x,
                y: y + height - bw,
                width,
                height: bw,
                color: side.color,
            });
        } else {
            items.push(DrawItem::BorderLine {
                x1: x,
                y1: y + height - bw / 2.0,
                x2: x + width,
                y2: y + height - bw / 2.0,
                width: bw,
                color: side.color,
                style: side.style,
            });
        }
    }
    // left
    if border[3].is_visible() {
        let side = border[3];
        let bw = side.width.min(width.max(0.0)).max(0.5);
        if side.style == BorderStyle::Solid || side.style == BorderStyle::Double {
            items.push(DrawItem::Rect {
                x,
                y,
                width: bw,
                height,
                color: side.color,
            });
        } else {
            items.push(DrawItem::BorderLine {
                x1: x + bw / 2.0,
                y1: y,
                x2: x + bw / 2.0,
                y2: y + height,
                width: bw,
                color: side.color,
                style: side.style,
            });
        }
    }
    items
}

fn apply_text_transform(text: &str, transform: TextTransform) -> String {
    match transform {
        TextTransform::None => text.to_string(),
        TextTransform::Uppercase => text.chars().flat_map(char::to_uppercase).collect(),
        TextTransform::Lowercase => text.chars().flat_map(char::to_lowercase).collect(),
        TextTransform::Capitalize => {
            let mut result = String::with_capacity(text.len());
            let mut at_word_start = true;
            for ch in text.chars() {
                if ch.is_whitespace() {
                    at_word_start = true;
                    result.push(ch);
                } else if at_word_start {
                    result.extend(ch.to_uppercase());
                    at_word_start = false;
                } else {
                    result.push(ch);
                }
            }
            result
        }
    }
}

fn tokenize_units(text: &str) -> Vec<String> {
    let mut units = Vec::new();
    let mut current = String::new();
    for ch in text.chars() {
        if is_cjk_char(ch) {
            if !current.is_empty() {
                units.push(std::mem::take(&mut current));
            }
            units.push(ch.to_string());
        } else {
            current.push(ch);
        }
    }
    if !current.is_empty() {
        units.push(current);
    }
    units
}

fn is_cjk_char(ch: char) -> bool {
    matches!(
        ch as u32,
        0x1100..=0x11FF
            | 0x2E80..=0x2FFF
            | 0x3000..=0x303F
            | 0x3040..=0x30FF
            | 0x3100..=0x31FF
            | 0x3200..=0x9FFF
            | 0xA000..=0xA4CF
            | 0xAC00..=0xD7AF
            | 0xF900..=0xFAFF
            | 0xFE30..=0xFE4F
            | 0xFF00..=0xFFEF
            | 0x20000..=0x3FFFF
    )
}

fn alpha_label(index: i64, upper: bool) -> String {
    if index <= 0 {
        return index.to_string();
    }
    let mut n = index as u32;
    let mut label = String::new();
    while n > 0 {
        let rem = (n - 1) % 26;
        let ch = char::from_u32(u32::from(b'a') + rem).unwrap_or('a');
        label.insert(0, if upper { ch.to_ascii_uppercase() } else { ch });
        n = (n - 1) / 26;
    }
    label
}
