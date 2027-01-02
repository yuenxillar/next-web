use std::borrow::Cow;
use std::collections::HashMap;

use ego_tree::NodeId;
use scraper::{ElementRef, Html, Node};

use crate::html::{
    color::Color,
    css::{
        Declaration, PseudoElement, StyleSheet, parse_inline_style, split_top_level,
        split_whitespace_tokens,
    },
    options::HtmlToPdfOptions,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Display {
    Block,
    FlexRow,
    Inline,
    InlineBlock,
    ListItem,
    Table,
    TableRowGroup,
    TableHeaderGroup,
    TableFooterGroup,
    TableRow,
    TableCell,
    None,
}

impl Display {
    pub fn is_block_level(self) -> bool {
        matches!(
            self,
            Self::Block | Self::FlexRow | Self::ListItem | Self::Table
        )
    }

    pub fn is_table_row_group(self) -> bool {
        matches!(
            self,
            Self::TableRowGroup | Self::TableHeaderGroup | Self::TableFooterGroup
        )
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum TextAlign {
    #[default]
    Left,
    Center,
    Right,
    Justify,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum FontStyle {
    #[default]
    Normal,
    Italic,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum WhiteSpace {
    #[default]
    Normal,
    NoWrap,
    Pre,
    PreWrap,
    PreLine,
}

impl WhiteSpace {
    pub fn preserves_newlines(self) -> bool {
        matches!(self, Self::Pre | Self::PreWrap | Self::PreLine)
    }

    pub fn preserves_spaces(self) -> bool {
        matches!(self, Self::Pre | Self::PreWrap)
    }

    pub fn allows_wrap(self) -> bool {
        matches!(self, Self::Normal | Self::PreWrap | Self::PreLine)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum TextTransform {
    #[default]
    None,
    Uppercase,
    Lowercase,
    Capitalize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum BorderStyle {
    #[default]
    None,
    Solid,
    Dashed,
    Dotted,
    Double,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum PageBreak {
    #[default]
    Auto,
    Always,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ListStyleType {
    #[default]
    Disc,
    Circle,
    Square,
    Decimal,
    LowerAlpha,
    UpperAlpha,
    None,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum VerticalAlign {
    #[default]
    Top,
    Middle,
    Bottom,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Dimension {
    Auto,
    Px(f32),
    Percent(f32),
    /// `calc()` result: `percent% + px` (resolved against a base at layout time).
    Calc { percent: f32, px: f32 },
}

impl Default for Dimension {
    fn default() -> Self {
        Self::Auto
    }
}

impl Dimension {
    pub fn resolve(&self, base: f32) -> Option<f32> {
        match self {
            Self::Auto => None,
            Self::Px(value) => Some(*value),
            Self::Percent(percent) => Some(percent / 100.0 * base),
            Self::Calc { percent, px } => Some(percent / 100.0 * base + px),
        }
    }

    pub fn is_auto(&self) -> bool {
        matches!(self, Self::Auto)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum BackgroundRepeat {
    #[default]
    Repeat,
    RepeatX,
    RepeatY,
    NoRepeat,
}

#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub enum BackgroundSize {
    #[default]
    Auto,
    Cover,
    Contain,
    Explicit(Dimension, Dimension),
}

/// One axis of `background-position` (percent of free space, or a fixed pixel offset).
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum BackgroundOffset {
    Percent(f32),
    Px(f32),
}

impl Default for BackgroundOffset {
    fn default() -> Self {
        Self::Percent(0.0)
    }
}

impl BackgroundOffset {
    /// Resolve against the free space (`area - tile`): percentage of free space or px offset.
    pub fn resolve(&self, free: f32) -> f32 {
        match self {
            Self::Percent(percent) => free * percent / 100.0,
            Self::Px(pixels) => *pixels,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum JustifyContent {
    #[default]
    FlexStart,
    Center,
    FlexEnd,
    SpaceBetween,
    SpaceAround,
    SpaceEvenly,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum AlignItems {
    #[default]
    Stretch,
    FlexStart,
    Center,
    FlexEnd,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Float {
    #[default]
    None,
    Left,
    Right,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Clear {
    #[default]
    None,
    Left,
    Right,
    Both,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Position {
    #[default]
    Static,
    Relative,
    Absolute,
    Fixed,
}

/// CSS 2D transform: a 2x3 affine matrix in CSS pixels (`y` grows downwards).
///
/// `x' = a*x + c*y + e`, `y' = b*x + d*y + f`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Transform {
    None,
    Matrix([f32; 6]),
}

impl Default for Transform {
    fn default() -> Self {
        Self::None
    }
}

impl Transform {
    pub const IDENTITY: [f32; 6] = [1.0, 0.0, 0.0, 1.0, 0.0, 0.0];

    pub fn matrix_value(&self) -> Option<[f32; 6]> {
        match self {
            Self::None => None,
            Self::Matrix(matrix) => {
                if matrix == &Self::IDENTITY {
                    None
                } else {
                    Some(*matrix)
                }
            }
        }
    }

    pub fn is_identity(&self) -> bool {
        self.matrix_value().is_none()
    }
}

/// Parsed `box-shadow` entry (CSS pixels; blur approximated while painting).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BoxShadow {
    pub offset_x: f32,
    pub offset_y: f32,
    pub blur: f32,
    pub spread: f32,
    pub color: Color,
    pub inset: bool,
}

/// Parsed `text-shadow` entry.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TextShadow {
    pub offset_x: f32,
    pub offset_y: f32,
    pub blur: f32,
    pub color: Color,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum EdgeValue {
    Px(f32),
    Percent(f32),
    /// `calc()` result: `percent% + px`.
    Calc { percent: f32, px: f32 },
    Auto,
}

impl Default for EdgeValue {
    fn default() -> Self {
        Self::Px(0.0)
    }
}

impl EdgeValue {
    pub fn resolve(&self, base: f32) -> f32 {
        match self {
            Self::Px(value) => *value,
            Self::Percent(percent) => percent / 100.0 * base,
            Self::Calc { percent, px } => percent / 100.0 * base + px,
            Self::Auto => 0.0,
        }
    }

    pub fn is_auto(&self) -> bool {
        matches!(self, Self::Auto)
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BorderSide {
    pub width: f32,
    pub style: BorderStyle,
    pub color: Color,
}

impl BorderSide {
    pub const NONE: Self = Self {
        width: 0.0,
        style: BorderStyle::None,
        color: Color::BLACK,
    };

    pub fn is_visible(&self) -> bool {
        self.style != BorderStyle::None && self.width > 0.0
    }

    pub fn effective_width(&self) -> f32 {
        if self.is_visible() {
            self.width
        } else {
            0.0
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum LineHeight {
    Normal,
    Px(f32),
}

impl Default for LineHeight {
    fn default() -> Self {
        Self::Normal
    }
}

impl LineHeight {
    pub fn resolve(&self, font_size: f32) -> f32 {
        match self {
            Self::Normal => font_size * 1.2,
            Self::Px(value) => *value,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum GradientKind {
    /// Linear gradient; CSS angle (`0deg` points up, `180deg` points down).
    Linear { angle_deg: f32 },
    /// Radial gradient centred at `center` (percentages of the box).
    Radial { center: [f32; 2] },
}

#[derive(Debug, Clone, PartialEq)]
pub struct GradientStop {
    /// Position along the gradient line, `0.0..=1.0` (percent / 100).
    pub position: Option<f32>,
    pub color: Color,
}

/// Parsed CSS gradient (`linear-gradient()` / `radial-gradient()`).
#[derive(Debug, Clone, PartialEq)]
pub struct Gradient {
    pub kind: GradientKind,
    pub stops: Vec<GradientStop>,
}

impl Gradient {
    /// Stops normalized so the first stop is at `0.0` and the last at `1.0`.
    pub fn normalized_stops(&self) -> Vec<(f32, Color)> {
        if self.stops.is_empty() {
            return Vec::new();
        }
        let count = self.stops.len();
        let mut stops: Vec<(f32, Color)> = Vec::with_capacity(count);
        let mut last = 0.0f32;
        for (index, stop) in self.stops.iter().enumerate() {
            let default_position = if count <= 1 {
                0.0
            } else {
                index as f32 / (count - 1) as f32
            };
            let position = stop.position.unwrap_or(default_position).clamp(0.0, 1.0);
            let position = position.max(last);
            last = position;
            stops.push((position, stop.color));
        }
        if let Some((first_pos, first_color)) = stops.first().copied() {
            if first_pos > 0.001 {
                stops.insert(0, (0.0, first_color));
            }
        }
        if let Some((last_pos, last_color)) = stops.last().copied() {
            if last_pos < 0.999 {
                stops.push((1.0, last_color));
            }
        }
        stops
    }
}

/// Fully resolved style of one element.
#[derive(Debug, Clone)]
pub struct ComputedStyle {
    pub display: Display,
    pub width: Dimension,
    pub height: Dimension,
    pub max_width: Dimension,
    pub margin: [EdgeValue; 4],
    pub padding: [EdgeValue; 4],
    pub border: [BorderSide; 4],
    pub box_sizing_border: bool,

    pub color: Color,
    pub background: Color,
    pub font_family: Vec<String>,
    pub font_size: f32,
    pub font_weight: u16,
    pub font_style: FontStyle,
    pub line_height: LineHeight,
    pub text_align: TextAlign,
    pub text_indent: f32,
    pub underline: bool,
    pub strike: bool,
    pub text_transform: TextTransform,
    pub white_space: WhiteSpace,

    pub page_break_before: PageBreak,
    pub page_break_after: PageBreak,
    pub break_inside_avoid: bool,
    pub list_style_type: ListStyleType,
    pub list_style_none: bool,
    pub vertical_align: VerticalAlign,
    pub border_collapse: bool,

    // Background images
    pub background_image: Option<String>,
    pub background_repeat: BackgroundRepeat,
    pub background_size: BackgroundSize,
    pub background_position: [BackgroundOffset; 2],

    // Single-line flex container controls
    pub flex_wrap: bool,
    pub justify_content: JustifyContent,
    pub align_items: AlignItems,
    pub row_gap: f32,
    pub column_gap: f32,

    // Floats / positioning
    pub float: Float,
    pub clear: Clear,
    pub position: Position,
    /// `top`, `right`, `bottom`, `left` offsets (in order).
    pub insets: [Option<EdgeValue>; 4],

    // Fragmentation control & generated content
    pub orphans: u32,
    pub widows: u32,
    pub custom_properties: HashMap<String, String>,
    pub pseudo_before: Option<Box<PseudoStyle>>,
    pub pseudo_after: Option<Box<PseudoStyle>>,

    // Visual effects (not inherited)
    /// Corner radii: top-left, top-right, bottom-right, bottom-left.
    pub border_radius: [EdgeValue; 4],
    /// Element opacity (`0.0..=1.0`).
    pub opacity: f32,
    pub transform: Transform,
    /// Transform origin (`x`, `y`): percentages of the box or absolute pixels.
    pub transform_origin: [EdgeValue; 2],
    pub box_shadow: Vec<BoxShadow>,
    pub text_shadow: Vec<TextShadow>,
    pub background_gradient: Option<Gradient>,
}

impl ComputedStyle {
    pub fn initial(font_size: f32, families: Vec<String>) -> Self {
        Self {
            display: Display::Block,
            width: Dimension::Auto,
            height: Dimension::Auto,
            max_width: Dimension::Auto,
            margin: [EdgeValue::Px(0.0); 4],
            padding: [EdgeValue::Px(0.0); 4],
            border: [BorderSide::NONE; 4],
            box_sizing_border: false,
            color: Color::BLACK,
            background: Color::TRANSPARENT,
            font_family: families,
            font_size,
            font_weight: 400,
            font_style: FontStyle::Normal,
            line_height: LineHeight::Normal,
            text_align: TextAlign::Left,
            text_indent: 0.0,
            underline: false,
            strike: false,
            text_transform: TextTransform::None,
            white_space: WhiteSpace::Normal,
            page_break_before: PageBreak::Auto,
            page_break_after: PageBreak::Auto,
            break_inside_avoid: false,
            list_style_type: ListStyleType::Disc,
            list_style_none: false,
            vertical_align: VerticalAlign::Top,
            border_collapse: false,
            background_image: None,
            background_repeat: BackgroundRepeat::default(),
            background_size: BackgroundSize::default(),
            background_position: [BackgroundOffset::default(); 2],
            flex_wrap: false,
            justify_content: JustifyContent::default(),
            align_items: AlignItems::default(),
            row_gap: 0.0,
            column_gap: 0.0,
            float: Float::default(),
            clear: Clear::default(),
            position: Position::default(),
            insets: [None; 4],
            orphans: 2,
            widows: 2,
            custom_properties: HashMap::new(),
            pseudo_before: None,
            pseudo_after: None,
            border_radius: [EdgeValue::Px(0.0); 4],
            opacity: 1.0,
            transform: Transform::None,
            transform_origin: [EdgeValue::Percent(50.0); 2],
            box_shadow: Vec::new(),
            text_shadow: Vec::new(),
            background_gradient: None,
        }
    }

    fn inherit_from(parent: &ComputedStyle) -> Self {
        Self {
            display: Display::Inline,
            width: Dimension::Auto,
            height: Dimension::Auto,
            max_width: Dimension::Auto,
            margin: [EdgeValue::Px(0.0); 4],
            padding: [EdgeValue::Px(0.0); 4],
            border: [BorderSide::NONE; 4],
            box_sizing_border: false,
            color: parent.color,
            background: Color::TRANSPARENT,
            font_family: parent.font_family.clone(),
            font_size: parent.font_size,
            font_weight: parent.font_weight,
            font_style: parent.font_style,
            line_height: parent.line_height,
            text_align: parent.text_align,
            text_indent: parent.text_indent,
            underline: parent.underline,
            strike: parent.strike,
            text_transform: parent.text_transform,
            white_space: parent.white_space,
            page_break_before: PageBreak::Auto,
            page_break_after: PageBreak::Auto,
            break_inside_avoid: false,
            list_style_type: parent.list_style_type,
            list_style_none: parent.list_style_none,
            vertical_align: VerticalAlign::Top,
            border_collapse: parent.border_collapse,
            background_image: None,
            background_repeat: BackgroundRepeat::default(),
            background_size: BackgroundSize::default(),
            background_position: [BackgroundOffset::default(); 2],
            flex_wrap: false,
            justify_content: JustifyContent::default(),
            align_items: AlignItems::default(),
            row_gap: 0.0,
            column_gap: 0.0,
            float: Float::default(),
            clear: Clear::default(),
            position: Position::default(),
            insets: [None; 4],
            orphans: parent.orphans,
            widows: parent.widows,
            custom_properties: parent.custom_properties.clone(),
            pseudo_before: None,
            pseudo_after: None,
            border_radius: [EdgeValue::Px(0.0); 4],
            opacity: 1.0,
            transform: Transform::None,
            transform_origin: [EdgeValue::Percent(50.0); 2],
            box_shadow: Vec::new(),
            text_shadow: Vec::new(),
            background_gradient: None,
        }
    }
}

/// Generated content from `::before` / `::after` pseudo elements.
#[derive(Debug, Clone)]
pub struct PseudoStyle {
    pub content: String,
    pub style: Box<ComputedStyle>,
}

pub struct StyledDocument {
    pub styles: HashMap<NodeId, ComputedStyle>,
    pub stylesheet: StyleSheet,
    pub title: Option<String>,
    pub root_font_size: f32,
    /// `@font-face` declarations resolved to local font files: `(css family, path)`.
    pub font_faces: Vec<(String, std::path::PathBuf)>,
}

impl StyledDocument {
    pub fn style_of(&self, id: NodeId) -> Option<&ComputedStyle> {
        self.styles.get(&id)
    }
}

/// Collect stylesheets, compute the cascaded/computed style of every element.
pub fn compute_styles(html: &Html, options: &HtmlToPdfOptions) -> StyledDocument {
    let mut stylesheet = StyleSheet::default();
    let mut order = 0usize;
    let mut title: Option<String> = None;

    for node in html.tree.nodes() {
        let Some(element) = node.value().as_element() else {
            continue;
        };
        match element.name() {
            "style" => {
                let media = element.attr("media").unwrap_or("").to_ascii_lowercase();
                if !media.is_empty() && !media.contains("print") && !media.contains("all") {
                    continue;
                }
                let css: String = node
                    .descendants()
                    .filter_map(|child| child.value().as_text())
                    .map(|text| text.text.to_string())
                    .collect();
                stylesheet.extend(&css, &mut order);
            }
            "link" => {
                let rel = element.attr("rel").unwrap_or("").to_ascii_lowercase();
                if !rel.split_whitespace().any(|part| part == "stylesheet") {
                    continue;
                }
                let Some(href) = element.attr("href") else {
                    continue;
                };
                if href.starts_with("http://") || href.starts_with("https://") {
                    continue;
                }
                let path = resolve_local_href(href, options);
                if let Some(path) = path {
                    if let Ok(css) = std::fs::read_to_string(path) {
                        stylesheet.extend(&css, &mut order);
                    }
                }
            }
            "title" if title.is_none() => {
                let text: String = node
                    .descendants()
                    .filter_map(|child| child.value().as_text())
                    .map(|text| text.text.to_string())
                    .collect();
                let trimmed = text.trim();
                if !trimmed.is_empty() {
                    title = Some(trimmed.to_string());
                }
            }
            _ => {}
        }
    }

    let root_font_size = options.default_font_size_px;
    let root_style = ComputedStyle::initial(root_font_size, vec!["sans-serif".to_string()]);
    let font_faces = resolve_font_faces(&stylesheet, options);

    let mut styled = StyledDocument {
        styles: HashMap::new(),
        stylesheet,
        title,
        root_font_size,
        font_faces,
    };

    let root = html.tree.root();
    for child in root.children() {
        compute_node(child, &root_style, &mut styled, options, root_font_size);
    }

    styled
}

/// Resolve `@font-face` rules to local font files (`(css family, path)`).
fn resolve_font_faces(
    stylesheet: &StyleSheet,
    options: &HtmlToPdfOptions,
) -> Vec<(String, std::path::PathBuf)> {
    let mut faces = Vec::new();
    for rule in &stylesheet.font_faces {
        let mut family: Option<String> = None;
        let mut src: Option<String> = None;
        for declaration in &rule.declarations {
            match declaration.property.as_str() {
                "font-family" => {
                    let name = declaration
                        .value
                        .trim()
                        .trim_matches(|ch| ch == '"' || ch == '\'')
                        .to_string();
                    if !name.is_empty() {
                        family = Some(name);
                    }
                }
                "src" => {
                    src = extract_css_url(&declaration.value);
                }
                _ => {}
            }
        }
        let (Some(family), Some(src)) = (family, src) else {
            continue;
        };
        if src.starts_with("http://") || src.starts_with("https://") {
            continue;
        }
        if let Some(path) = resolve_local_href(&src, options) {
            if path.exists() {
                faces.push((family, path));
            }
        }
    }
    faces
}

/// Extract the first `url(...)` argument from a CSS value.
pub(crate) fn extract_css_url(value: &str) -> Option<String> {
    let lower = value.to_ascii_lowercase();
    let start = lower.find("url(")? + 4;
    let rest = &value[start..];
    let end = rest.find(')')?;
    let inner = rest[..end]
        .trim()
        .trim_matches(|ch| ch == '"' || ch == '\'')
        .trim();
    if inner.is_empty() {
        None
    } else {
        Some(inner.to_string())
    }
}

fn resolve_local_href(href: &str, options: &HtmlToPdfOptions) -> Option<std::path::PathBuf> {
    let href = href.trim();
    let stripped = href.strip_prefix("file://").unwrap_or(href);
    let path = std::path::Path::new(stripped);
    if path.is_absolute() {
        Some(path.to_path_buf())
    } else {
        options
            .base_path
            .as_ref()
            .map(|base| base.join(path))
            .or_else(|| Some(path.to_path_buf()))
    }
}

fn compute_node(
    node: ego_tree::NodeRef<'_, Node>,
    parent_style: &ComputedStyle,
    styled: &mut StyledDocument,
    options: &HtmlToPdfOptions,
    root_font_size: f32,
) {
    let Some(element) = ElementRef::wrap(node) else {
        return;
    };
    let style = compute_element_style(&element, parent_style, &styled.stylesheet, options, root_font_size);
    styled.styles.insert(node.id(), style.clone());

    for child in node.children() {
        if child.value().is_element() {
            compute_node(child, &style, styled, options, root_font_size);
        }
    }
}

fn compute_element_style(
    element: &ElementRef<'_>,
    parent: &ComputedStyle,
    stylesheet: &StyleSheet,
    _options: &HtmlToPdfOptions,
    root_font_size: f32,
) -> ComputedStyle {
    let tag = element.value().name().to_ascii_lowercase();

    // (tier, specificity, order, sequence, property, value)
    let mut declarations: Vec<(u8, (u32, u32, u32), usize, usize, String, String)> = Vec::new();
    let mut sequence = 0usize;

    for (property, value) in ua_default_declarations(&tag) {
        declarations.push((
            0,
            (0, 0, 0),
            0,
            sequence,
            (*property).to_string(),
            (*value).to_string(),
        ));
        sequence += 1;
    }

    for (property, value) in attribute_hints(element, &tag) {
        declarations.push((0, (0, 0, 0), 0, sequence, property, value));
        sequence += 1;
    }

    for rule in &stylesheet.rules {
        if rule.matches(element) {
            for declaration in &rule.declarations {
                declarations.push((
                    if declaration.important { 1 } else { 0 },
                    rule.specificity,
                    rule.order,
                    sequence,
                    declaration.property.clone(),
                    declaration.value.clone(),
                ));
                sequence += 1;
            }
        }
    }

    if let Some(inline) = element.value().attr("style") {
        for declaration in parse_inline_style(inline) {
            declarations.push((
                if declaration.important { 1 } else { 0 },
                (1_000_000, 0, 0),
                usize::MAX / 2,
                sequence,
                declaration.property,
                declaration.value,
            ));
            sequence += 1;
        }
    }

    declarations.sort_by(|a, b| {
        (a.0, a.1, a.2, a.3).cmp(&(b.0, b.1, b.2, b.3))
    });

    // Custom properties (`--name`) cascade like normal declarations and inherit.
    let mut custom = parent.custom_properties.clone();
    for (_, _, _, _, property, value) in &declarations {
        if property.starts_with("--") && property.len() > 2 {
            let resolved = resolve_css_vars(value, &custom);
            custom.insert(property.clone(), resolved);
        }
    }

    // Pass 1: font-size (needed to resolve em/rem for every other property).
    let mut font_size = parent.font_size;
    for (_, _, _, _, property, value) in &declarations {
        if property.starts_with("--") {
            continue;
        }
        let value = resolved_value(value, &custom);
        if property == "font-size" {
            if let Some(computed) = parse_font_size(&value, parent.font_size, root_font_size) {
                font_size = computed;
            }
        } else if property == "font" {
            if let Some(update) = parse_font_shorthand(&value, parent.font_size, root_font_size) {
                if let Some(size) = update.size {
                    font_size = size;
                }
            }
        }
    }

    let mut style = ComputedStyle::inherit_from(parent);
    style.font_size = font_size.max(1.0);
    style.custom_properties = custom.clone();

    for (_, _, _, _, property, value) in &declarations {
        if property.starts_with("--") || property == "font-size" {
            continue;
        }
        let value = resolved_value(value, &custom);
        apply_declaration(&mut style, property, &value, font_size, root_font_size);
    }

    // Generated content for `::before` / `::after` pseudo elements.
    style.pseudo_before = compute_pseudo_style(
        element,
        PseudoElement::Before,
        &style,
        stylesheet,
        root_font_size,
    );
    style.pseudo_after = compute_pseudo_style(
        element,
        PseudoElement::After,
        &style,
        stylesheet,
        root_font_size,
    );

    style
}

/// Substitute `var(--name, fallback)` references when present.
fn resolved_value<'a>(value: &'a str, custom: &HashMap<String, String>) -> Cow<'a, str> {
    if value.len() >= 4 && value.to_ascii_lowercase().contains("var(") {
        Cow::Owned(resolve_css_vars(value, custom))
    } else {
        Cow::Borrowed(value)
    }
}

/// Replace `var(--name[, fallback])` occurrences using `custom`.
fn resolve_css_vars(value: &str, custom: &HashMap<String, String>) -> String {
    let mut current = value.to_string();
    for _ in 0..8 {
        let Some(start) = find_var_call(&current) else {
            break;
        };
        let bytes = current.as_bytes();
        let mut depth = 0i32;
        let mut end = None;
        let mut index = start + 4;
        while index < bytes.len() {
            match bytes[index] {
                b'(' => depth += 1,
                b')' => {
                    if depth == 0 {
                        end = Some(index);
                        break;
                    }
                    depth -= 1;
                }
                _ => {}
            }
            index += 1;
        }
        let Some(end) = end else {
            break;
        };
        let inner = &current[start + 4..end];
        let (name_part, fallback_part) = match find_top_level_comma(inner) {
            Some(comma) => (&inner[..comma], Some(&inner[comma + 1..])),
            None => (inner, None),
        };
        let name = name_part.trim();
        let replacement = if name.starts_with("--") {
            custom.get(name).cloned()
        } else {
            None
        }
        .or_else(|| fallback_part.map(|fallback| resolve_css_vars(fallback.trim(), custom)))
        .unwrap_or_default();
        let mut next = String::with_capacity(current.len());
        next.push_str(&current[..start]);
        next.push_str(&replacement);
        next.push_str(&current[end + 1..]);
        current = next;
    }
    current
}

fn find_var_call(value: &str) -> Option<usize> {
    let bytes = value.as_bytes();
    let mut index = 0usize;
    while index + 4 <= bytes.len() {
        if bytes[index].eq_ignore_ascii_case(&b'v')
            && bytes[index + 1].eq_ignore_ascii_case(&b'a')
            && bytes[index + 2].eq_ignore_ascii_case(&b'r')
            && bytes[index + 3] == b'('
        {
            let boundary_ok = index == 0
                || !(bytes[index - 1].is_ascii_alphanumeric() || bytes[index - 1] == b'-');
            if boundary_ok {
                return Some(index);
            }
        }
        index += 1;
    }
    None
}

fn find_top_level_comma(inner: &str) -> Option<usize> {
    let mut depth = 0i32;
    for (index, ch) in inner.char_indices() {
        match ch {
            '(' => depth += 1,
            ')' => depth -= 1,
            ',' if depth == 0 => return Some(index),
            _ => {}
        }
    }
    None
}

/// Compute generated content (`content` + declarations) for one pseudo element.
fn compute_pseudo_style(
    element: &ElementRef<'_>,
    kind: PseudoElement,
    element_style: &ComputedStyle,
    stylesheet: &StyleSheet,
    root_font_size: f32,
) -> Option<Box<PseudoStyle>> {
    let mut matched: Vec<&crate::html::css::PseudoRule> = stylesheet
        .pseudo_rules
        .iter()
        .filter(|rule| rule.kind == kind && rule.selector.matches(element))
        .collect();
    if matched.is_empty() {
        return None;
    }
    matched.sort_by_key(|rule| (rule.specificity, rule.order));

    let mut declarations: Vec<(u8, (u32, u32, u32), usize, usize, String, String)> = Vec::new();
    let mut sequence = 0usize;
    for rule in matched {
        for declaration in &rule.declarations {
            declarations.push((
                if declaration.important { 1 } else { 0 },
                rule.specificity,
                rule.order,
                sequence,
                declaration.property.clone(),
                declaration.value.clone(),
            ));
            sequence += 1;
        }
    }
    declarations.sort_by(|a, b| (a.0, a.1, a.2, a.3).cmp(&(b.0, b.1, b.2, b.3)));

    let mut content: Option<String> = None;
    for (_, _, _, _, property, value) in &declarations {
        if property == "content" {
            let value = resolved_value(value, &element_style.custom_properties);
            content = parse_pseudo_content(&value);
        }
    }
    let content = content?;
    if content.is_empty() {
        return None;
    }

    let mut style = ComputedStyle::inherit_from(element_style);
    let mut pseudo_font_size = element_style.font_size;
    for (_, _, _, _, property, value) in &declarations {
        let value = resolved_value(value, &element_style.custom_properties);
        if property == "font-size" {
            if let Some(size) = parse_font_size(&value, element_style.font_size, root_font_size) {
                pseudo_font_size = size;
            }
        } else if property == "font" {
            if let Some(update) =
                parse_font_shorthand(&value, element_style.font_size, root_font_size)
            {
                if let Some(size) = update.size {
                    pseudo_font_size = size;
                }
            }
        }
    }
    style.font_size = pseudo_font_size.max(1.0);
    let base_font_size = style.font_size;
    for (_, _, _, _, property, value) in &declarations {
        if property == "content" || property.starts_with("--") || property == "font-size" {
            continue;
        }
        let value = resolved_value(value, &element_style.custom_properties);
        apply_declaration(&mut style, property, &value, base_font_size, root_font_size);
    }
    if style.display == Display::None {
        return None;
    }
    Some(Box::new(PseudoStyle {
        content,
        style: Box::new(style),
    }))
}

/// Parse a CSS `content` value: concatenated string literals, `open-quote` /
/// `close-quote` keywords, or `none` / `normal`.
fn parse_pseudo_content(value: &str) -> Option<String> {
    let trimmed = value.trim();
    let lower = trimmed.to_ascii_lowercase();
    if trimmed.is_empty() || lower == "none" || lower == "normal" {
        return None;
    }
    let mut out = String::new();
    let bytes = trimmed.as_bytes();
    let mut index = 0usize;
    let mut any = false;
    while index < bytes.len() {
        match bytes[index] {
            b'"' | b'\'' => {
                let quote = bytes[index];
                index += 1;
                while index < bytes.len() && bytes[index] != quote {
                    if bytes[index] == b'\\' && index + 1 < bytes.len() {
                        index += 1;
                        let escaped = bytes[index];
                        let simple = match escaped {
                            b'n' => Some('\n'),
                            b't' => Some('\t'),
                            b'"' => Some('"'),
                            b'\'' => Some('\''),
                            b'\\' => Some('\\'),
                            _ => None,
                        };
                        if let Some(ch) = simple {
                            out.push(ch);
                            index += 1;
                            continue;
                        }
                        let hex_start = index;
                        let mut hex_end = index;
                        while hex_end < bytes.len()
                            && hex_end - hex_start < 6
                            && bytes[hex_end].is_ascii_hexdigit()
                        {
                            hex_end += 1;
                        }
                        if hex_end > hex_start {
                            let code = u32::from_str_radix(&trimmed[hex_start..hex_end], 16)
                                .unwrap_or(0);
                            if let Some(ch) = char::from_u32(code) {
                                out.push(ch);
                            }
                            index = hex_end;
                        } else {
                            let ch = trimmed[index..].chars().next().unwrap();
                            out.push(ch);
                            index += ch.len_utf8();
                        }
                        continue;
                    }
                    let ch = trimmed[index..].chars().next().unwrap();
                    out.push(ch);
                    index += ch.len_utf8();
                }
                if index < bytes.len() {
                    index += 1;
                }
                any = true;
            }
            b'o' | b'O' => {
                if trimmed[index..].to_ascii_lowercase().starts_with("open-quote") {
                    out.push('“');
                    any = true;
                    index += "open-quote".len();
                } else {
                    index += 1;
                }
            }
            b'c' | b'C' => {
                if trimmed[index..].to_ascii_lowercase().starts_with("close-quote") {
                    out.push('”');
                    any = true;
                    index += "close-quote".len();
                } else {
                    index += 1;
                }
            }
            _ => {
                let ch = trimmed[index..].chars().next().unwrap();
                index += ch.len_utf8();
            }
        }
    }
    if any {
        Some(out)
    } else {
        None
    }
}

fn ua_default_declarations(tag: &str) -> &'static [(&'static str, &'static str)] {
    const HIDDEN: &[(&str, &str)] = &[
        ("display", "none"),
    ];
    const BLOCK: &[(&str, &str)] = &[("display", "block")];
    const INLINE_BOLD: &[(&str, &str)] = &[
        ("display", "inline"),
        ("font-weight", "bold"),
    ];
    const INLINE_ITALIC: &[(&str, &str)] = &[
        ("display", "inline"),
        ("font-style", "italic"),
    ];

    match tag {
        "head" | "style" | "script" | "title" | "meta" | "link" | "base" | "noscript"
        | "template" => HIDDEN,
        "html" | "body" => &[("display", "block"), ("margin", "0")],
        "div" | "section" | "article" | "header" | "footer" | "nav" | "main" | "aside"
        | "figure" | "figcaption" | "address" | "form" | "fieldset" | "dl" | "dt" | "dd"
        | "details" | "summary" | "blockquote" | "center" => {
            if tag == "blockquote" {
                &[("display", "block"), ("margin", "1em 40px")]
            } else if tag == "center" {
                &[("display", "block"), ("text-align", "center")]
            } else if tag == "figure" {
                &[("display", "block"), ("margin", "1em 40px")]
            } else if tag == "dt" {
                &[("display", "block"), ("font-weight", "bold")]
            } else if tag == "dd" {
                &[("display", "block"), ("margin", "0 0 0 40px")]
            } else {
                BLOCK
            }
        }
        "p" => &[("display", "block"), ("margin", "1em 0")],
        "h1" => &[
            ("display", "block"),
            ("font-size", "2em"),
            ("font-weight", "bold"),
            ("margin", "0.67em 0"),
        ],
        "h2" => &[
            ("display", "block"),
            ("font-size", "1.5em"),
            ("font-weight", "bold"),
            ("margin", "0.83em 0"),
        ],
        "h3" => &[
            ("display", "block"),
            ("font-size", "1.17em"),
            ("font-weight", "bold"),
            ("margin", "1em 0"),
        ],
        "h4" => &[
            ("display", "block"),
            ("font-size", "1em"),
            ("font-weight", "bold"),
            ("margin", "1.33em 0"),
        ],
        "h5" => &[
            ("display", "block"),
            ("font-size", "0.83em"),
            ("font-weight", "bold"),
            ("margin", "1.67em 0"),
        ],
        "h6" => &[
            ("display", "block"),
            ("font-size", "0.67em"),
            ("font-weight", "bold"),
            ("margin", "2.33em 0"),
        ],
        "ul" => &[
            ("display", "block"),
            ("margin", "1em 0"),
            ("padding-left", "40px"),
            ("list-style-type", "disc"),
        ],
        "ol" => &[
            ("display", "block"),
            ("margin", "1em 0"),
            ("padding-left", "40px"),
            ("list-style-type", "decimal"),
        ],
        "li" => &[("display", "list-item")],
        "table" => &[("display", "table")],
        "thead" => &[("display", "table-header-group")],
        "tbody" => &[("display", "table-row-group")],
        "tfoot" => &[("display", "table-footer-group")],
        "tr" => &[("display", "table-row")],
        "td" => &[
            ("display", "table-cell"),
            ("padding", "1px"),
            ("vertical-align", "middle"),
        ],
        "th" => &[
            ("display", "table-cell"),
            ("padding", "1px"),
            ("vertical-align", "middle"),
            ("font-weight", "bold"),
            ("text-align", "center"),
        ],
        "caption" => &[("display", "block"), ("text-align", "center")],
        "pre" => &[
            ("display", "block"),
            ("white-space", "pre"),
            ("font-family", "monospace"),
            ("margin", "1em 0"),
        ],
        "code" | "kbd" | "samp" | "tt" => &[("display", "inline"), ("font-family", "monospace")],
        "b" | "strong" => INLINE_BOLD,
        "i" | "em" | "cite" | "var" | "dfn" => INLINE_ITALIC,
        "u" | "ins" => &[("display", "inline"), ("text-decoration", "underline")],
        "s" | "strike" | "del" => &[("display", "inline"), ("text-decoration", "line-through")],
        "small" => &[("display", "inline"), ("font-size", "0.83em")],
        "big" => &[("display", "inline"), ("font-size", "1.17em")],
        "sub" | "sup" => &[("display", "inline"), ("font-size", "0.75em")],
        "a" => &[
            ("display", "inline"),
            ("color", "#0000ee"),
            ("text-decoration", "underline"),
        ],
        "span" | "label" | "abbr" | "q" | "mark" | "time" | "data" | "bdi" | "bdo" => &[
            ("display", "inline"),
        ],
        "br" | "wbr" => &[("display", "inline")],
        "img" => &[("display", "inline")],
        "hr" => &[
            ("display", "block"),
            ("margin", "0.5em 0"),
            ("border-top", "1px solid #999999"),
            ("height", "0px"),
        ],
        "input" | "button" | "select" | "textarea" => &[("display", "inline-block")],
        _ => &[("display", "inline")],
    }
}

fn attribute_hints(element: &ElementRef<'_>, tag: &str) -> Vec<(String, String)> {
    let mut hints = Vec::new();
    let value = |name: &str| element.value().attr(name);

    if let Some(align) = value("align") {
        let aligned = align.trim().to_ascii_lowercase();
        if matches!(
            tag,
            "p" | "div" | "h1" | "h2" | "h3" | "h4" | "h5" | "h6" | "td" | "th" | "tr" | "table"
        ) && matches!(aligned.as_str(), "left" | "center" | "right" | "justify")
        {
            hints.push(("text-align".to_string(), aligned));
        }
    }

    if matches!(tag, "body" | "table" | "tr" | "td" | "th") {
        if let Some(bgcolor) = value("bgcolor") {
            let bgcolor = bgcolor.trim();
            if Color::parse(bgcolor).is_some() || bgcolor.eq_ignore_ascii_case("transparent") {
                hints.push(("background-color".to_string(), bgcolor.to_string()));
            }
        }
    }

    if matches!(tag, "table" | "td" | "th" | "img" | "iframe" | "object") {
        for attr in ["width", "height"] {
            if let Some(raw) = value(attr) {
                let raw = raw.trim();
                if raw.is_empty() {
                    continue;
                }
                let css_value = if raw.ends_with('%')
                    || raw.ends_with("px")
                    || raw.ends_with("pt")
                    || raw.ends_with("em")
                {
                    raw.to_string()
                } else if let Ok(number) = raw.parse::<f32>() {
                    format!("{}px", number)
                } else {
                    continue;
                };
                hints.push((attr.to_string(), css_value));
            }
        }
    }

    if tag == "font" {
        if let Some(color) = value("color") {
            if Color::parse(color).is_some() {
                hints.push(("color".to_string(), color.to_string()));
            }
        }
        if let Some(face) = value("face") {
            hints.push(("font-family".to_string(), face.to_string()));
        }
        if let Some(size) = value("size") {
            let px = match size.trim() {
                "1" => Some(10.0),
                "2" => Some(13.0),
                "3" => Some(16.0),
                "4" => Some(18.0),
                "5" => Some(24.0),
                "6" => Some(32.0),
                "7" => Some(48.0),
                _ => None,
            };
            if let Some(px) = px {
                hints.push(("font-size".to_string(), format!("{}px", px)));
            }
        }
    }

    if tag == "table" || tag == "td" || tag == "th" {
        if let Some(border) = value("border") {
            if border.trim().parse::<f32>().is_ok() {
                // Handled by the table layout as a presentational hint.
            }
        }
    }

    hints
}

struct FontShorthand {
    size: Option<f32>,
    line_height: Option<LineHeight>,
    weight: Option<u16>,
    style: Option<FontStyle>,
    family: Option<Vec<String>>,
}

fn parse_font_shorthand(
    value: &str,
    parent_font_size: f32,
    root_font_size: f32,
) -> Option<FontShorthand> {
    let tokens = split_whitespace_tokens(value);
    let mut update = FontShorthand {
        size: None,
        line_height: None,
        weight: None,
        style: None,
        family: None,
    };
    let mut index = 0usize;

    while index < tokens.len() {
        let token = tokens[index];
        let lower = token.to_ascii_lowercase();
        match lower.as_str() {
            "italic" | "oblique" => {
                update.style = Some(FontStyle::Italic);
                index += 1;
                continue;
            }
            "bold" | "bolder" => {
                update.weight = Some(700);
                index += 1;
                continue;
            }
            "lighter" => {
                update.weight = Some(300);
                index += 1;
                continue;
            }
            "normal" | "small-caps" => {
                index += 1;
                continue;
            }
            _ => {}
        }
        if let Ok(weight) = lower.parse::<u16>() {
            if (100..=900).contains(&weight) && weight % 100 == 0 {
                update.weight = Some(weight);
                index += 1;
                continue;
            }
        }

        // Expect the font-size[/line-height] token here.
        let (size_token, line_height_token) = match token.split_once('/') {
            Some((size, line_height)) => (size, Some(line_height)),
            None => (token, None),
        };
        if let Some(size) = parse_font_size(size_token, parent_font_size, root_font_size) {
            update.size = Some(size);
            if let Some(line_height) = line_height_token {
                update.line_height = parse_line_height(line_height, size, root_font_size);
            } else if index + 1 < tokens.len() && tokens[index + 1].starts_with('/') {
                let lh = tokens[index + 1].trim_start_matches('/');
                update.line_height = parse_line_height(lh, size, root_font_size);
                index += 1;
            }
            index += 1;
            if index < tokens.len() {
                let families: Vec<String> = tokens[index..]
                    .iter()
                    .map(|token| token.trim().trim_matches(|c| c == '"' || c == '\'').to_string())
                    .filter(|name| !name.is_empty())
                    .collect();
                if !families.is_empty() {
                    update.family = Some(families);
                }
            }
            break;
        }
        index += 1;
    }

    if update.size.is_none() && update.family.is_none() {
        return None;
    }
    Some(update)
}

fn parse_line_height(value: &str, font_size: f32, root_font_size: f32) -> Option<LineHeight> {
    let value = value.trim().to_ascii_lowercase();
    if value == "normal" {
        return Some(LineHeight::Normal);
    }
    if let Some(percent) = value.strip_suffix('%') {
        let number = percent.trim().parse::<f32>().ok()?;
        return Some(LineHeight::Px(font_size * number / 100.0));
    }
    if let Ok(number) = value.parse::<f32>() {
        if !value.ends_with("px") && !value.ends_with("pt") {
            return Some(LineHeight::Px(font_size * number));
        }
    }
    parse_length_px(&value, font_size, root_font_size).map(LineHeight::Px)
}

fn parse_font_size(value: &str, parent_font_size: f32, root_font_size: f32) -> Option<f32> {
    let value = value.trim().to_ascii_lowercase();
    let keyword = match value.as_str() {
        "xx-small" => Some(9.0),
        "x-small" => Some(10.0),
        "small" => Some(13.0),
        "medium" => Some(16.0),
        "large" => Some(18.0),
        "x-large" => Some(24.0),
        "xx-large" => Some(32.0),
        "xxx-large" => Some(48.0),
        "smaller" => Some(parent_font_size * 0.833),
        "larger" => Some(parent_font_size * 1.2),
        _ => None,
    };
    if keyword.is_some() {
        return keyword;
    }
    if let Some(percent) = value.strip_suffix('%') {
        let number = percent.trim().parse::<f32>().ok()?;
        return Some(parent_font_size * number / 100.0);
    }
    if let Some(number) = value.strip_suffix("rem") {
        let number = number.trim().parse::<f32>().ok()?;
        return Some(root_font_size * number);
    }
    if let Some(number) = value.strip_suffix("em") {
        let number = number.trim().parse::<f32>().ok()?;
        return Some(parent_font_size * number);
    }
    if let Some((percent, px)) = parse_calc(&value, parent_font_size, root_font_size) {
        return Some((px + parent_font_size * percent / 100.0).max(0.0));
    }
    parse_length_px(&value, parent_font_size, root_font_size)
}

/// Parse an absolute CSS length into pixels. Percentages are rejected.
pub fn parse_length_px(value: &str, em_base: f32, root_font_size: f32) -> Option<f32> {
    let value = value.trim().to_ascii_lowercase();
    if value == "0" {
        return Some(0.0);
    }
    let units: &[(&str, f32)] = &[
        ("px", 1.0),
        ("pt", 96.0 / 72.0),
        ("pc", 16.0),
        ("in", 96.0),
        ("cm", 96.0 / 2.54),
        ("mm", 96.0 / 25.4),
        ("q", 96.0 / 101.6),
    ];
    for (suffix, factor) in units {
        if let Some(number) = value.strip_suffix(suffix) {
            let number = number.trim().parse::<f32>().ok()?;
            return Some(number * factor);
        }
    }
    if let Some(number) = value.strip_suffix("rem") {
        let number = number.trim().parse::<f32>().ok()?;
        return Some(number * root_font_size);
    }
    if let Some(number) = value.strip_suffix("em") {
        let number = number.trim().parse::<f32>().ok()?;
        return Some(number * em_base);
    }
    None
}

fn parse_dimension(value: &str, em_base: f32, root_font_size: f32) -> Option<Dimension> {
    let value = value.trim().to_ascii_lowercase();
    if value == "auto" || value == "initial" || value == "unset" {
        return Some(Dimension::Auto);
    }
    if let Some(percent) = value.strip_suffix('%') {
        let number = percent.trim().parse::<f32>().ok()?;
        return Some(Dimension::Percent(number));
    }
    if let Some((percent, px)) = parse_calc(&value, em_base, root_font_size) {
        return Some(if percent.abs() < 1e-4 {
            Dimension::Px(px)
        } else {
            Dimension::Calc { percent, px }
        });
    }
    parse_length_px(&value, em_base, root_font_size).map(Dimension::Px)
}

fn parse_edge_value(value: &str, em_base: f32, root_font_size: f32) -> Option<EdgeValue> {
    let value = value.trim().to_ascii_lowercase();
    if value == "auto" {
        return Some(EdgeValue::Auto);
    }
    if let Some(percent) = value.strip_suffix('%') {
        let number = percent.trim().parse::<f32>().ok()?;
        return Some(EdgeValue::Percent(number));
    }
    if let Some((percent, px)) = parse_calc(&value, em_base, root_font_size) {
        return Some(if percent.abs() < 1e-4 {
            EdgeValue::Px(px)
        } else {
            EdgeValue::Calc { percent, px }
        });
    }
    parse_length_px(&value, em_base, root_font_size).map(EdgeValue::Px)
}

/// Parse a CSS `calc(...)` expression into `(percent_coefficient, px_constant)`.
///
/// Supports `+`, `-`, parentheses and the usual length units (no `*` / `/`).
fn parse_calc(value: &str, em_base: f32, root_font_size: f32) -> Option<(f32, f32)> {
    let trimmed = value.trim();
    let lower = trimmed.to_ascii_lowercase();
    if !lower.starts_with("calc(") || !trimmed.ends_with(')') {
        return None;
    }
    let inner = &trimmed[5..trimmed.len() - 1];
    let mut parser = CalcParser {
        input: inner,
        pos: 0,
        em_base,
        root_font_size,
    };
    let result = parser.parse_expr()?;
    parser.skip_spaces();
    if parser.pos != parser.input.len() {
        return None;
    }
    Some(result)
}

struct CalcParser<'a> {
    input: &'a str,
    pos: usize,
    em_base: f32,
    root_font_size: f32,
}

impl<'a> CalcParser<'a> {
    fn skip_spaces(&mut self) {
        while self.pos < self.input.len() {
            let ch = self.input[self.pos..].chars().next().unwrap();
            if ch.is_whitespace() {
                self.pos += ch.len_utf8();
            } else {
                break;
            }
        }
    }

    fn peek(&mut self) -> Option<char> {
        self.skip_spaces();
        self.input[self.pos..].chars().next()
    }

    fn parse_expr(&mut self) -> Option<(f32, f32)> {
        let mut left = self.parse_factor()?;
        loop {
            match self.peek() {
                Some('+') => {
                    self.pos += 1;
                    let right = self.parse_factor()?;
                    left = (left.0 + right.0, left.1 + right.1);
                }
                Some('-') => {
                    self.pos += 1;
                    let right = self.parse_factor()?;
                    left = (left.0 - right.0, left.1 - right.1);
                }
                _ => break,
            }
        }
        Some(left)
    }

    fn parse_factor(&mut self) -> Option<(f32, f32)> {
        self.skip_spaces();
        match self.peek()? {
            '(' => {
                self.pos += 1;
                let value = self.parse_expr()?;
                if self.peek() != Some(')') {
                    return None;
                }
                self.pos += 1;
                Some(value)
            }
            '-' => {
                self.pos += 1;
                let value = self.parse_factor()?;
                Some((-value.0, -value.1))
            }
            '+' => {
                self.pos += 1;
                self.parse_factor()
            }
            _ => self.parse_number_value(),
        }
    }

    fn parse_number_value(&mut self) -> Option<(f32, f32)> {
        self.skip_spaces();
        let start = self.pos;
        while self.pos < self.input.len() {
            let ch = self.input[self.pos..].chars().next().unwrap();
            if ch.is_ascii_digit() || ch == '.' {
                self.pos += ch.len_utf8();
            } else {
                break;
            }
        }
        if self.pos == start {
            return None;
        }
        let number: f32 = self.input[start..self.pos].parse().ok()?;
        let unit_start = self.pos;
        while self.pos < self.input.len() {
            let ch = self.input[self.pos..].chars().next().unwrap();
            if ch.is_ascii_alphabetic() || ch == '%' {
                self.pos += ch.len_utf8();
            } else {
                break;
            }
        }
        let unit = self.input[unit_start..self.pos].to_ascii_lowercase();
        match unit.as_str() {
            "%" => Some((number, 0.0)),
            "" | "px" => Some((0.0, number)),
            "pt" => Some((0.0, number * 96.0 / 72.0)),
            "pc" => Some((0.0, number * 16.0)),
            "in" => Some((0.0, number * 96.0)),
            "cm" => Some((0.0, number * 96.0 / 2.54)),
            "mm" => Some((0.0, number * 96.0 / 25.4)),
            "em" => Some((0.0, number * self.em_base)),
            "rem" => Some((0.0, number * self.root_font_size)),
            _ => None,
        }
    }
}

fn parse_display(value: &str) -> Option<Display> {
    match value.trim().to_ascii_lowercase().as_str() {
        "block" | "grid" | "flow-root" => Some(Display::Block),
        "flex" => Some(Display::FlexRow),
        "inline" | "contents" => Some(Display::Inline),
        "inline-block" | "inline-flex" | "inline-grid" => Some(Display::InlineBlock),
        "list-item" => Some(Display::ListItem),
        "table" | "inline-table" => Some(Display::Table),
        "table-row-group" => Some(Display::TableRowGroup),
        "table-header-group" => Some(Display::TableHeaderGroup),
        "table-footer-group" => Some(Display::TableFooterGroup),
        "table-row" => Some(Display::TableRow),
        "table-cell" => Some(Display::TableCell),
        "none" => Some(Display::None),
        _ => None,
    }
}

fn parse_border_style(value: &str) -> Option<BorderStyle> {
    match value.trim().to_ascii_lowercase().as_str() {
        "none" | "hidden" => Some(BorderStyle::None),
        "solid" | "groove" | "ridge" | "inset" | "outset" | "double" => Some(BorderStyle::Solid),
        "dashed" => Some(BorderStyle::Dashed),
        "dotted" => Some(BorderStyle::Dotted),
        _ => None,
    }
}

fn parse_border_width_token(value: &str, em_base: f32, root_font_size: f32) -> Option<f32> {
    match value.trim().to_ascii_lowercase().as_str() {
        "thin" => Some(1.0),
        "medium" => Some(3.0),
        "thick" => Some(5.0),
        _ => parse_length_px(value, em_base, root_font_size),
    }
}

fn expand_four<T: Copy>(values: &[T]) -> Option<[T; 4]> {
    match values.len() {
        1 => Some([values[0], values[0], values[0], values[0]]),
        2 => Some([values[0], values[1], values[0], values[1]]),
        3 => Some([values[0], values[1], values[2], values[1]]),
        4 => Some([values[0], values[1], values[2], values[3]]),
        _ => None,
    }
}

fn resolve_color_token(token: &str, current: Color) -> Option<Color> {
    if token.eq_ignore_ascii_case("currentcolor") {
        return Some(current);
    }
    Color::parse(token)
}

fn apply_declaration(
    style: &mut ComputedStyle,
    property: &str,
    value: &str,
    font_size: f32,
    root_font_size: f32,
) {
    let raw = value.trim();
    if raw.is_empty() {
        return;
    }
    let lower = raw.to_ascii_lowercase();
    if lower == "inherit" {
        return;
    }
    let tokens = split_whitespace_tokens(raw);

    match property {
        "display" => {
            if let Some(display) = parse_display(raw) {
                style.display = display;
            }
        }
        "width" => {
            if let Some(dimension) = parse_dimension(raw, font_size, root_font_size) {
                style.width = dimension;
            }
        }
        "height" => {
            if let Some(dimension) = parse_dimension(raw, font_size, root_font_size) {
                style.height = dimension;
            }
        }
        "max-width" => {
            if let Some(dimension) = parse_dimension(raw, font_size, root_font_size) {
                style.max_width = dimension;
            }
        }
        "margin" => {
            let parsed: Vec<EdgeValue> = tokens
                .iter()
                .filter_map(|token| parse_edge_value(token, font_size, root_font_size))
                .collect();
            if parsed.len() == tokens.len() {
                if let Some(edges) = expand_four(&parsed) {
                    style.margin = edges;
                }
            }
        }
        "margin-top" | "margin-right" | "margin-bottom" | "margin-left" => {
            if let Some(edge) = parse_edge_value(raw, font_size, root_font_size) {
                let index = match property {
                    "margin-top" => 0,
                    "margin-right" => 1,
                    "margin-bottom" => 2,
                    _ => 3,
                };
                style.margin[index] = edge;
            }
        }
        "padding" => {
            let parsed: Vec<EdgeValue> = tokens
                .iter()
                .filter_map(|token| {
                    parse_edge_value(token, font_size, root_font_size).map(|edge| match edge {
                        EdgeValue::Auto => EdgeValue::Px(0.0),
                        other => other,
                    })
                })
                .collect();
            if parsed.len() == tokens.len() {
                if let Some(edges) = expand_four(&parsed) {
                    style.padding = edges;
                }
            }
        }
        "padding-top" | "padding-right" | "padding-bottom" | "padding-left" => {
            if let Some(edge) = parse_edge_value(raw, font_size, root_font_size) {
                let edge = match edge {
                    EdgeValue::Auto => EdgeValue::Px(0.0),
                    other => other,
                };
                let index = match property {
                    "padding-top" => 0,
                    "padding-right" => 1,
                    "padding-bottom" => 2,
                    _ => 3,
                };
                style.padding[index] = edge;
            }
        }
        "border" => {
            let (width, border_style, color) = parse_border_shorthand(raw, font_size, root_font_size);
            let border_style = border_style.unwrap_or(BorderStyle::None);
            let width = width.unwrap_or(if border_style == BorderStyle::None { 0.0 } else { 3.0 });
            let color = color.unwrap_or(style.color);
            for side in style.border.iter_mut() {
                *side = BorderSide {
                    width: if border_style == BorderStyle::None { 0.0 } else { width },
                    style: border_style,
                    color,
                };
            }
        }
        "border-top" | "border-right" | "border-bottom" | "border-left" => {
            let (width, border_style, color) = parse_border_shorthand(raw, font_size, root_font_size);
            let border_style = border_style.unwrap_or(BorderStyle::None);
            let width = width.unwrap_or(if border_style == BorderStyle::None { 0.0 } else { 3.0 });
            let color = color.unwrap_or(style.color);
            let index = match property {
                "border-top" => 0,
                "border-right" => 1,
                "border-bottom" => 2,
                _ => 3,
            };
            style.border[index] = BorderSide {
                width: if border_style == BorderStyle::None { 0.0 } else { width },
                style: border_style,
                color,
            };
        }
        "border-width" => {
            let parsed: Vec<f32> = tokens
                .iter()
                .filter_map(|token| parse_border_width_token(token, font_size, root_font_size))
                .collect();
            if parsed.len() == tokens.len() {
                if let Some(widths) = expand_four(&parsed) {
                    for (side, width) in style.border.iter_mut().zip(widths.iter()) {
                        side.width = if side.style == BorderStyle::None { 0.0 } else { *width };
                        if side.style == BorderStyle::None {
                            side.width = *width;
                        }
                    }
                }
            }
        }
        "border-style" => {
            let parsed: Vec<BorderStyle> = tokens
                .iter()
                .filter_map(|token| parse_border_style(token))
                .collect();
            if parsed.len() == tokens.len() {
                if let Some(styles) = expand_four(&parsed) {
                    for (side, border_style) in style.border.iter_mut().zip(styles.iter()) {
                        side.style = *border_style;
                        if *border_style == BorderStyle::None {
                            side.width = 0.0;
                        } else if side.width <= 0.0 {
                            side.width = 3.0;
                        }
                    }
                }
            }
        }
        "border-color" => {
            let parsed: Vec<Color> = tokens
                .iter()
                .filter_map(|token| resolve_color_token(token, style.color))
                .collect();
            if parsed.len() == tokens.len() {
                if let Some(colors) = expand_four(&parsed) {
                    for (side, color) in style.border.iter_mut().zip(colors.iter()) {
                        side.color = *color;
                    }
                }
            }
        }
        "border-top-color" | "border-right-color" | "border-bottom-color" | "border-left-color" => {
            if let Some(color) = resolve_color_token(raw, style.color) {
                let index = match property {
                    "border-top-color" => 0,
                    "border-right-color" => 1,
                    "border-bottom-color" => 2,
                    _ => 3,
                };
                style.border[index].color = color;
            }
        }
        "border-top-width" | "border-right-width" | "border-bottom-width"
        | "border-left-width" => {
            if let Some(width) = parse_border_width_token(raw, font_size, root_font_size) {
                let index = match property {
                    "border-top-width" => 0,
                    "border-right-width" => 1,
                    "border-bottom-width" => 2,
                    _ => 3,
                };
                style.border[index].width = width;
                if style.border[index].style == BorderStyle::None {
                    style.border[index].style = BorderStyle::Solid;
                }
            }
        }
        "border-top-style" | "border-right-style" | "border-bottom-style"
        | "border-left-style" => {
            if let Some(border_style) = parse_border_style(raw) {
                let index = match property {
                    "border-top-style" => 0,
                    "border-right-style" => 1,
                    "border-bottom-style" => 2,
                    _ => 3,
                };
                style.border[index].style = border_style;
                if border_style == BorderStyle::None {
                    style.border[index].width = 0.0;
                } else if style.border[index].width <= 0.0 {
                    style.border[index].width = 3.0;
                }
            }
        }
        "box-sizing" => {
            style.box_sizing_border = lower == "border-box";
        }
        "color" => {
            if let Some(color) = resolve_color_token(raw, style.color) {
                style.color = color;
            }
        }
        "background-color" => {
            if lower == "transparent" {
                style.background = Color::TRANSPARENT;
            } else if let Some(color) = resolve_color_token(raw, style.color) {
                style.background = color;
            }
        }
        "background" => {
            apply_background_shorthand(style, raw, font_size, root_font_size);
        }
        "font-family" => {
            let families: Vec<String> = split_top_level(raw, ',')
                .into_iter()
                .map(|part| {
                    part.trim()
                        .trim_matches(|c| c == '"' || c == '\'')
                        .to_string()
                })
                .filter(|part| !part.is_empty())
                .collect();
            if !families.is_empty() {
                style.font_family = families;
            }
        }
        "font-weight" => {
            let weight = match lower.as_str() {
                "normal" => Some(400),
                "bold" => Some(700),
                "bolder" => Some(if style.font_weight >= 600 { 900 } else { 700 }),
                "lighter" => Some(if style.font_weight <= 400 { 300 } else { 400 }),
                other => other.parse::<u16>().ok(),
            };
            if let Some(weight) = weight {
                style.font_weight = weight;
            }
        }
        "font-style" => {
            style.font_style = if lower.starts_with("italic") || lower.starts_with("oblique") {
                FontStyle::Italic
            } else {
                FontStyle::Normal
            };
        }
        "font" => {
            if let Some(update) = parse_font_shorthand(raw, font_size, root_font_size) {
                if let Some(size) = update.size {
                    style.font_size = size;
                }
                if let Some(weight) = update.weight {
                    style.font_weight = weight;
                }
                if let Some(font_style) = update.style {
                    style.font_style = font_style;
                }
                if let Some(line_height) = update.line_height {
                    style.line_height = line_height;
                }
                if let Some(family) = update.family {
                    style.font_family = family;
                }
            }
        }
        "line-height" => {
            if let Some(line_height) = parse_line_height(raw, style.font_size, root_font_size) {
                style.line_height = line_height;
            }
        }
        "text-align" => {
            style.text_align = match lower.as_str() {
                "center" => TextAlign::Center,
                "right" | "end" => TextAlign::Right,
                "justify" => TextAlign::Justify,
                _ => TextAlign::Left,
            };
        }
        "text-indent" => {
            if let Some(value) = parse_length_px(raw, font_size, root_font_size) {
                style.text_indent = value;
            } else if let Some((_, px)) = parse_calc(raw, font_size, root_font_size) {
                style.text_indent = px;
            } else if let Some(percent) = lower.strip_suffix('%') {
                if let Ok(number) = percent.trim().parse::<f32>() {
                    style.text_indent = number;
                }
            }
        }
        "text-decoration" | "text-decoration-line" => {
            if lower.contains("none") {
                style.underline = false;
                style.strike = false;
            } else {
                style.underline = tokens
                    .iter()
                    .any(|token| token.eq_ignore_ascii_case("underline"));
                style.strike = tokens
                    .iter()
                    .any(|token| token.eq_ignore_ascii_case("line-through"));
            }
        }
        "text-transform" => {
            style.text_transform = match lower.as_str() {
                "uppercase" => TextTransform::Uppercase,
                "lowercase" => TextTransform::Lowercase,
                "capitalize" => TextTransform::Capitalize,
                _ => TextTransform::None,
            };
        }
        "white-space" => {
            style.white_space = match lower.as_str() {
                "nowrap" => WhiteSpace::NoWrap,
                "pre" => WhiteSpace::Pre,
                "pre-wrap" => WhiteSpace::PreWrap,
                "pre-line" => WhiteSpace::PreLine,
                _ => WhiteSpace::Normal,
            };
        }
        "page-break-before" | "break-before" => {
            style.page_break_before = if matches!(lower.as_str(), "always" | "page" | "left" | "right") {
                PageBreak::Always
            } else {
                PageBreak::Auto
            };
        }
        "page-break-after" | "break-after" => {
            style.page_break_after = if matches!(lower.as_str(), "always" | "page" | "left" | "right") {
                PageBreak::Always
            } else {
                PageBreak::Auto
            };
        }
        "list-style-type" => {
            style.list_style_type = parse_list_style_type(&lower);
        }
        "list-style" => {
            if lower == "none" {
                style.list_style_none = true;
                style.list_style_type = ListStyleType::None;
            } else {
                for token in &tokens {
                    let candidate = parse_list_style_type(&token.to_ascii_lowercase());
                    if !matches!(candidate, ListStyleType::Disc)
                        || token.eq_ignore_ascii_case("disc")
                    {
                        if matches!(
                            token.to_ascii_lowercase().as_str(),
                            "disc" | "circle" | "square" | "decimal" | "lower-alpha"
                                | "upper-alpha" | "lower-roman" | "upper-roman" | "none"
                        ) {
                            style.list_style_type = candidate;
                            style.list_style_none = candidate == ListStyleType::None;
                            break;
                        }
                    }
                }
            }
        }
        "vertical-align" => {
            style.vertical_align = match lower.as_str() {
                "middle" => VerticalAlign::Middle,
                "bottom" | "text-bottom" => VerticalAlign::Bottom,
                _ => VerticalAlign::Top,
            };
        }
        "border-collapse" => {
            style.border_collapse = lower == "collapse";
        }
        "break-inside" | "page-break-inside" => {
            style.break_inside_avoid =
                matches!(lower.as_str(), "avoid" | "avoid-page" | "avoid-column");
        }
        "background-image" => {
            if lower == "none" {
                style.background_image = None;
                style.background_gradient = None;
            } else if let Some(gradient) = parse_gradient_value(raw, font_size, root_font_size) {
                style.background_gradient = Some(gradient);
            } else if let Some(url) = extract_css_url(raw) {
                style.background_image = Some(url);
            } else {
                let candidate = raw.trim().trim_matches(|ch| ch == '"' || ch == '\'');
                style.background_image = if candidate.is_empty()
                    || candidate.eq_ignore_ascii_case("none")
                {
                    None
                } else {
                    Some(candidate.to_string())
                };
            }
        }
        "background-repeat" => {
            style.background_repeat = match lower.as_str() {
                "repeat-x" => BackgroundRepeat::RepeatX,
                "repeat-y" => BackgroundRepeat::RepeatY,
                "no-repeat" => BackgroundRepeat::NoRepeat,
                "repeat" | "space" | "round" => BackgroundRepeat::Repeat,
                _ => style.background_repeat,
            };
        }
        "background-size" => {
            if let Some(size) = parse_background_size(raw, font_size, root_font_size) {
                style.background_size = size;
            }
        }
        "background-position" => {
            if let Some(position) = parse_background_position(raw, font_size, root_font_size) {
                style.background_position = position;
            }
        }
        "flex-wrap" => {
            style.flex_wrap = matches!(lower.as_str(), "wrap" | "wrap-reverse");
        }
        "justify-content" => {
            style.justify_content = match lower.as_str() {
                "center" => JustifyContent::Center,
                "flex-end" | "end" | "right" => JustifyContent::FlexEnd,
                "space-between" => JustifyContent::SpaceBetween,
                "space-around" => JustifyContent::SpaceAround,
                "space-evenly" => JustifyContent::SpaceEvenly,
                _ => JustifyContent::FlexStart,
            };
        }
        "align-items" => {
            style.align_items = match lower.as_str() {
                "center" => AlignItems::Center,
                "flex-end" | "end" => AlignItems::FlexEnd,
                "flex-start" | "start" | "baseline" => AlignItems::FlexStart,
                _ => AlignItems::Stretch,
            };
        }
        "gap" => {
            let parsed: Vec<f32> = tokens
                .iter()
                .filter_map(|token| parse_length_px(token, font_size, root_font_size))
                .collect();
            match parsed.len() {
                1 => {
                    style.row_gap = parsed[0];
                    style.column_gap = parsed[0];
                }
                2.. => {
                    style.row_gap = parsed[0];
                    style.column_gap = parsed[1];
                }
                _ => {}
            }
        }
        "row-gap" => {
            if let Some(value) = parse_length_px(raw, font_size, root_font_size) {
                style.row_gap = value;
            }
        }
        "column-gap" => {
            if let Some(value) = parse_length_px(raw, font_size, root_font_size) {
                style.column_gap = value;
            }
        }
        "orphans" => {
            if let Ok(count) = lower.parse::<u32>() {
                style.orphans = count.clamp(1, 10);
            }
        }
        "widows" => {
            if let Ok(count) = lower.parse::<u32>() {
                style.widows = count.clamp(1, 10);
            }
        }
        "float" => {
            style.float = match lower.as_str() {
                "left" => Float::Left,
                "right" => Float::Right,
                _ => Float::None,
            };
        }
        "clear" => {
            style.clear = match lower.as_str() {
                "left" => Clear::Left,
                "right" => Clear::Right,
                "both" => Clear::Both,
                _ => Clear::None,
            };
        }
        "position" => {
            style.position = match lower.as_str() {
                "relative" => Position::Relative,
                "absolute" => Position::Absolute,
                "fixed" => Position::Fixed,
                _ => Position::Static,
            };
        }
        "top" | "right" | "bottom" | "left" => {
            let index = match property {
                "top" => 0,
                "right" => 1,
                "bottom" => 2,
                _ => 3,
            };
            if let Some(edge) = parse_edge_value(raw, font_size, root_font_size) {
                if !edge.is_auto() {
                    style.insets[index] = Some(edge);
                }
            }
        }
        "opacity" => {
            let value = if let Some(percent) = lower.strip_suffix('%') {
                percent.trim().parse::<f32>().ok().map(|v| v / 100.0)
            } else {
                lower.parse::<f32>().ok()
            };
            if let Some(value) = value {
                style.opacity = value.clamp(0.0, 1.0);
            }
        }
        "border-radius" => {
            let parts = split_top_level(raw, '/');
            let main = parts.first().copied().unwrap_or(raw).trim();
            let parsed: Vec<EdgeValue> = split_whitespace_tokens(main)
                .iter()
                .filter_map(|token| {
                    let edge = parse_edge_value(token, font_size, root_font_size)?;
                    Some(match edge {
                        EdgeValue::Auto => EdgeValue::Px(0.0),
                        other => other,
                    })
                })
                .collect();
            if let Some(radii) = expand_four(&parsed) {
                style.border_radius = radii;
            }
        }
        "transform" => {
            if lower == "none" {
                style.transform = Transform::None;
            } else if let Some(transform) = parse_transform_value(raw, font_size, root_font_size) {
                style.transform = transform;
            }
        }
        "transform-origin" => {
            if let Some(origin) = parse_transform_origin(raw, font_size, root_font_size) {
                style.transform_origin = origin;
            }
        }
        "box-shadow" => {
            if lower == "none" {
                style.box_shadow.clear();
            } else {
                let shadows: Vec<BoxShadow> = split_top_level(raw, ',')
                    .into_iter()
                    .filter_map(|part| parse_box_shadow(part, font_size, root_font_size, style.color))
                    .collect();
                if !shadows.is_empty() {
                    style.box_shadow = shadows;
                }
            }
        }
        "text-shadow" => {
            if lower == "none" {
                style.text_shadow.clear();
            } else {
                let shadows: Vec<TextShadow> = split_top_level(raw, ',')
                    .into_iter()
                    .filter_map(|part| parse_text_shadow(part, font_size, root_font_size, style.color))
                    .collect();
                if !shadows.is_empty() {
                    style.text_shadow = shadows;
                }
            }
        }
        "letter-spacing" | "word-spacing" | "overflow" | "z-index" | "visibility"
        | "transition" | "cursor" | "outline" | "min-width" | "min-height" | "max-height" => {}
        _ => {}
    }
}

/// Parse a CSS `transform` value into a single 2D matrix.
fn parse_transform_value(raw: &str, font_size: f32, root_font_size: f32) -> Option<Transform> {
    let mut matrix = Transform::IDENTITY;
    let mut found = false;
    let bytes = raw.as_bytes();
    let mut index = 0usize;
    while index < bytes.len() {
        while index < bytes.len() && bytes[index].is_ascii_whitespace() {
            index += 1;
        }
        if index >= bytes.len() {
            break;
        }
        let name_start = index;
        while index < bytes.len() && (bytes[index].is_ascii_alphanumeric() || bytes[index] == b'-') {
            index += 1;
        }
        let name = raw[name_start..index].to_ascii_lowercase();
        while index < bytes.len() && bytes[index].is_ascii_whitespace() {
            index += 1;
        }
        if index >= bytes.len() || bytes[index] != b'(' {
            return None;
        }
        let args_start = index + 1;
        let mut depth = 1i32;
        index += 1;
        while index < bytes.len() && depth > 0 {
            match bytes[index] {
                b'(' => depth += 1,
                b')' => depth -= 1,
                _ => {}
            }
            index += 1;
        }
        if depth != 0 {
            return None;
        }
        let args = &raw[args_start..index - 1];
        let args: Vec<&str> = split_top_level(args, ',')
            .into_iter()
            .map(str::trim)
            .filter(|part| !part.is_empty())
            .collect();
        let matrix_fn = match name.as_str() {
            "translate" | "translatex" | "translatey" => {
                let x = args
                    .first()
                    .and_then(|token| parse_length_px(token, font_size, root_font_size))
                    .unwrap_or(0.0);
                let y = if name == "translatey" {
                    x
                } else if name == "translatex" {
                    0.0
                } else {
                    args.get(1)
                        .and_then(|token| parse_length_px(token, font_size, root_font_size))
                        .unwrap_or(0.0)
                };
                [1.0, 0.0, 0.0, 1.0, x, y]
            }
            "scale" | "scalex" | "scaley" => {
                let x = args
                    .first()
                    .and_then(|token| parse_number_or_percent(token))
                    .unwrap_or(1.0);
                let y = if name == "scaley" {
                    x
                } else if name == "scalex" {
                    1.0
                } else {
                    args.get(1)
                        .and_then(|token| parse_number_or_percent(token))
                        .unwrap_or(x)
                };
                [x, 0.0, 0.0, y, 0.0, 0.0]
            }
            "rotate" => {
                let degrees = args.first().and_then(|token| parse_angle_deg(token))?;
                let radians = degrees.to_radians();
                let (sin, cos) = radians.sin_cos();
                [cos, sin, -sin, cos, 0.0, 0.0]
            }
            "skew" | "skewx" | "skewy" => {
                let ax = if name == "skewy" {
                    0.0
                } else {
                    args.first().and_then(|token| parse_angle_deg(token)).unwrap_or(0.0)
                };
                let ay = if name == "skewx" {
                    0.0
                } else if name == "skewy" {
                    args.first().and_then(|token| parse_angle_deg(token)).unwrap_or(0.0)
                } else {
                    args.get(1).and_then(|token| parse_angle_deg(token)).unwrap_or(0.0)
                };
                [1.0, ay.to_radians().tan(), ax.to_radians().tan(), 1.0, 0.0, 0.0]
            }
            "matrix" => {
                if args.len() < 6 {
                    return None;
                }
                let mut values = [0.0f32; 6];
                for (slot, token) in values.iter_mut().zip(args.iter()) {
                    *slot = token.trim().parse::<f32>().ok()?;
                }
                values
            }
            _ => return None,
        };
        matrix = multiply_transform(matrix, matrix_fn);
        found = true;
    }
    if !found {
        return None;
    }
    Some(if matrix == Transform::IDENTITY {
        Transform::None
    } else {
        Transform::Matrix(matrix)
    })
}

fn parse_number_or_percent(token: &str) -> Option<f32> {
    let token = token.trim();
    if let Some(percent) = token.strip_suffix('%') {
        return percent.trim().parse::<f32>().ok().map(|value| value / 100.0);
    }
    token.parse::<f32>().ok()
}

fn parse_angle_deg(token: &str) -> Option<f32> {
    let token = token.trim().to_ascii_lowercase();
    if let Some(value) = token.strip_suffix("deg") {
        return value.trim().parse::<f32>().ok();
    }
    if let Some(value) = token.strip_suffix("rad") {
        return value.trim().parse::<f32>().ok().map(f32::to_degrees);
    }
    if let Some(value) = token.strip_suffix("grad") {
        return value.trim().parse::<f32>().ok().map(|v| v * 0.9);
    }
    if let Some(value) = token.strip_suffix("turn") {
        return value.trim().parse::<f32>().ok().map(|v| v * 360.0);
    }
    None
}

/// Post-multiply `m` by `next` (CSS transform functions apply right-to-left).
fn multiply_transform(m: [f32; 6], next: [f32; 6]) -> [f32; 6] {
    let [a1, b1, c1, d1, e1, f1] = m;
    let [a2, b2, c2, d2, e2, f2] = next;
    [
        a1 * a2 + c1 * b2,
        b1 * a2 + d1 * b2,
        a1 * c2 + c1 * d2,
        b1 * c2 + d1 * d2,
        a1 * e2 + c1 * f2 + e1,
        b1 * e2 + d1 * f2 + f1,
    ]
}

fn parse_transform_origin(
    raw: &str,
    font_size: f32,
    root_font_size: f32,
) -> Option<[EdgeValue; 2]> {
    let tokens = split_whitespace_tokens(raw);
    if tokens.is_empty() {
        return None;
    }
    let mut x: Option<EdgeValue> = None;
    let mut y: Option<EdgeValue> = None;
    for token in &tokens {
        let lower = token.trim().to_ascii_lowercase();
        let (axis, value) = match lower.as_str() {
            "left" => (0usize, EdgeValue::Percent(0.0)),
            "right" => (0usize, EdgeValue::Percent(100.0)),
            "top" => (1usize, EdgeValue::Percent(0.0)),
            "bottom" => (1usize, EdgeValue::Percent(100.0)),
            "center" => (if x.is_none() { 0 } else { 1 }, EdgeValue::Percent(50.0)),
            _ => {
                let edge = parse_edge_value(&lower, font_size, root_font_size)?;
                (if x.is_none() { 0 } else { 1 }, edge)
            }
        };
        if axis == 0 && x.is_none() {
            x = Some(value);
        } else if y.is_none() {
            y = Some(value);
        }
    }
    Some([
        x.unwrap_or(EdgeValue::Percent(50.0)),
        y.unwrap_or(EdgeValue::Percent(50.0)),
    ])
}

/// Collect the lengths, color and `inset` flag of one shadow layer.
fn parse_shadow_layer(
    raw: &str,
    font_size: f32,
    root_font_size: f32,
    current_color: Color,
) -> Option<(Vec<f32>, Color, bool)> {
    let mut lengths: Vec<f32> = Vec::new();
    let mut color: Option<Color> = None;
    let mut inset = false;
    for token in split_whitespace_tokens(raw) {
        let lower = token.trim().to_ascii_lowercase();
        if lower == "inset" {
            inset = true;
            continue;
        }
        if lower == "none" {
            continue;
        }
        if let Some(parsed) = resolve_color_token(token, current_color) {
            color = Some(parsed);
            continue;
        }
        if let Some(parsed) = Color::parse(token) {
            color = Some(parsed);
            continue;
        }
        if let Some(value) = parse_length_px(token, font_size, root_font_size) {
            lengths.push(value);
            continue;
        }
    }
    if lengths.len() < 2 {
        return None;
    }
    Some((lengths, color.unwrap_or(current_color), inset))
}

fn parse_box_shadow(
    raw: &str,
    font_size: f32,
    root_font_size: f32,
    current_color: Color,
) -> Option<BoxShadow> {
    let (lengths, color, inset) = parse_shadow_layer(raw, font_size, root_font_size, current_color)?;
    Some(BoxShadow {
        offset_x: lengths[0],
        offset_y: lengths[1],
        blur: lengths.get(2).copied().unwrap_or(0.0).max(0.0),
        spread: lengths.get(3).copied().unwrap_or(0.0),
        color,
        inset,
    })
}

fn parse_text_shadow(
    raw: &str,
    font_size: f32,
    root_font_size: f32,
    current_color: Color,
) -> Option<TextShadow> {
    let (lengths, color, inset) = parse_shadow_layer(raw, font_size, root_font_size, current_color)?;
    if inset {
        return None;
    }
    Some(TextShadow {
        offset_x: lengths[0],
        offset_y: lengths[1],
        blur: lengths.get(2).copied().unwrap_or(0.0).max(0.0),
        color,
    })
}

/// Parse a `linear-gradient()` / `radial-gradient()` value.
fn parse_gradient_value(raw: &str, font_size: f32, root_font_size: f32) -> Option<Gradient> {
    let trimmed = raw.trim();
    let lower = trimmed.to_ascii_lowercase();
    let (is_linear, start) = if lower.starts_with("linear-gradient(") {
        (true, "linear-gradient(".len())
    } else if lower.starts_with("radial-gradient(") {
        (false, "radial-gradient(".len())
    } else if lower.starts_with("repeating-linear-gradient(") {
        (true, "repeating-linear-gradient(".len())
    } else if lower.starts_with("repeating-radial-gradient(") {
        (false, "repeating-radial-gradient(".len())
    } else {
        return None;
    };
    if !trimmed.ends_with(')') {
        return None;
    }
    let inner = &trimmed[start..trimmed.len() - 1];
    let parts = split_top_level(inner, ',');
    let mut index = 0usize;
    let mut kind = if is_linear {
        GradientKind::Linear { angle_deg: 180.0 }
    } else {
        GradientKind::Radial {
            center: [50.0, 50.0],
        }
    };

    if let Some(first) = parts.first().map(|part| part.trim()) {
        if is_linear {
            if let Some(angle) = parse_linear_direction(first) {
                kind = GradientKind::Linear { angle_deg: angle };
                index = 1;
            }
        } else {
            let lower_first = first.to_ascii_lowercase();
            if lower_first == "circle"
                || lower_first == "ellipse"
                || lower_first.starts_with("circle ")
                || lower_first.starts_with("ellipse ")
                || lower_first.starts_with("at ")
                || lower_first.contains(" at ")
            {
                if let Some(center) = parse_radial_center(first) {
                    kind = GradientKind::Radial { center };
                }
                index = 1;
            }
        }
    }

    let mut stops: Vec<GradientStop> = Vec::new();
    for part in parts.into_iter().skip(index) {
        let part = part.trim();
        if part.is_empty() {
            continue;
        }
        if let Some(stop) = parse_gradient_stop(part, font_size, root_font_size) {
            stops.push(stop);
        }
    }
    if stops.is_empty() {
        return None;
    }
    if stops.len() == 1 {
        let duplicate = stops[0].clone();
        stops.push(GradientStop {
            position: Some(1.0),
            color: duplicate.color,
        });
    }
    Some(Gradient { kind, stops })
}

fn parse_linear_direction(part: &str) -> Option<f32> {
    let lower = part.trim().to_ascii_lowercase();
    if matches!(lower.as_str(), "to top" | "top") {
        return Some(0.0);
    }
    if matches!(lower.as_str(), "to right" | "right") {
        return Some(90.0);
    }
    if matches!(lower.as_str(), "to bottom" | "bottom") {
        return Some(180.0);
    }
    if matches!(lower.as_str(), "to left" | "left") {
        return Some(270.0);
    }
    if let Some(rest) = lower.strip_prefix("to ") {
        let mut dx = 0.0f32;
        let mut dy = 0.0f32;
        for word in rest.split_whitespace() {
            match word {
                "right" => dx += 1.0,
                "left" => dx -= 1.0,
                "bottom" => dy += 1.0,
                "top" => dy -= 1.0,
                _ => return None,
            }
        }
        if dx != 0.0 || dy != 0.0 {
            // CSS angle: 0deg points up, 90deg points right.
            let angle = dx.atan2(-dy).to_degrees();
            let angle = if angle < 0.0 { angle + 360.0 } else { angle };
            return Some(angle);
        }
        return None;
    }
    // Only treat as direction when it clearly carries an angle unit.
    if lower.ends_with("deg")
        || lower.ends_with("rad")
        || lower.ends_with("grad")
        || lower.ends_with("turn")
    {
        return parse_angle_deg(&lower);
    }
    None
}

fn parse_radial_center(part: &str) -> Option<[f32; 2]> {
    let lower = part.trim().to_ascii_lowercase();
    let Some((_, after_at)) = lower.split_once("at ") else {
        return Some([50.0, 50.0]);
    };
    let tokens = split_whitespace_tokens(after_at.trim());
    let mut cx: Option<f32> = None;
    let mut cy: Option<f32> = None;
    for token in tokens {
        let token = token.trim();
        let (axis, value) = match token {
            "left" => (0usize, 0.0),
            "right" => (0usize, 100.0),
            "top" => (1usize, 0.0),
            "bottom" => (1usize, 100.0),
            "center" => (if cx.is_none() { 0 } else { 1 }, 50.0),
            _ => {
                if let Some(percent) = token.strip_suffix('%') {
                    let value = percent.trim().parse::<f32>().ok()?;
                    (if cx.is_none() { 0 } else { 1 }, value)
                } else {
                    // Absolute length: approximate as percentage of a 100px box.
                    let value = parse_length_px(token, 16.0, 16.0)?;
                    (if cx.is_none() { 0 } else { 1 }, value.clamp(0.0, 100.0))
                }
            }
        };
        if axis == 0 && cx.is_none() {
            cx = Some(value);
        } else if cy.is_none() {
            cy = Some(value);
        }
    }
    Some([cx.unwrap_or(50.0), cy.unwrap_or(50.0)])
}

fn parse_gradient_stop(part: &str, font_size: f32, root_font_size: f32) -> Option<GradientStop> {
    let tokens = split_whitespace_tokens(part);
    if tokens.is_empty() {
        return None;
    }
    let mut color: Option<Color> = None;
    let mut position: Option<f32> = None;
    for token in tokens {
        let token = token.trim();
        if let Some(percent) = token.strip_suffix('%') {
            if let Ok(value) = percent.trim().parse::<f32>() {
                position = Some((value / 100.0).clamp(0.0, 1.0));
                continue;
            }
        }
        if let Some(parsed) = Color::parse(token) {
            color = Some(parsed);
            continue;
        }
        if let Some(px) = parse_length_px(token, font_size, root_font_size) {
            // Length stops are approximated relative to a 100px gradient box.
            position = Some((px / 100.0).clamp(0.0, 1.0));
        }
    }
    let color = color?;
    Some(GradientStop { position, color })
}

fn parse_list_style_type(value: &str) -> ListStyleType {
    match value.trim() {
        "none" => ListStyleType::None,
        "circle" => ListStyleType::Circle,
        "square" => ListStyleType::Square,
        "decimal" => ListStyleType::Decimal,
        "lower-alpha" | "lower-latin" => ListStyleType::LowerAlpha,
        "upper-alpha" | "upper-latin" => ListStyleType::UpperAlpha,
        _ => ListStyleType::Disc,
    }
}

fn parse_border_shorthand(
    value: &str,
    font_size: f32,
    root_font_size: f32,
) -> (Option<f32>, Option<BorderStyle>, Option<Color>) {
    let mut width = None;
    let mut border_style = None;
    let mut color = None;

    for token in split_whitespace_tokens(value) {
        let lower = token.to_ascii_lowercase();
        if lower == "thin" || lower == "medium" || lower == "thick" {
            width = parse_border_width_token(token, font_size, root_font_size);
            continue;
        }
        if let Some(style) = parse_border_style(token) {
            border_style = Some(style);
            continue;
        }
        if let Some(parsed_color) = Color::parse(token) {
            color = Some(parsed_color);
            continue;
        }
        if let Some(parsed_width) = parse_length_px(token, font_size, root_font_size) {
            width = Some(parsed_width);
        }
    }

    (width, border_style, color)
}

/// Helper used by page setup parsing: convert any CSS length (incl. %) to points.
pub fn css_length_to_pt(value: &str, em_base: f32) -> Option<f32> {
    let px = parse_length_px(value, em_base, em_base)?;
    Some(px * 0.75)
}

/// Text for a declaration (used in tests to validate cascade results).
pub fn declaration_summary(declaration: &Declaration) -> String {
    format!("{}: {}", declaration.property, declaration.value)
}

// ---------------------------------------------------------------------------
// Background shorthand / size / position helpers
// ---------------------------------------------------------------------------

fn apply_background_shorthand(
    style: &mut ComputedStyle,
    raw: &str,
    font_size: f32,
    root_font_size: f32,
) {
    let lower = raw.trim().to_ascii_lowercase();
    if lower == "none" {
        style.background = Color::TRANSPARENT;
        style.background_image = None;
        style.background_gradient = None;
        return;
    }
    if lower == "transparent" {
        style.background = Color::TRANSPARENT;
        return;
    }

    let parts = split_top_level(raw, '/');
    let main = parts.first().copied().unwrap_or(raw).trim();
    if let Some(size_part) = parts.get(1) {
        if let Some(size) = parse_background_size(size_part.trim(), font_size, root_font_size) {
            style.background_size = size;
        }
    }

    let tokens = split_whitespace_tokens(main);
    let mut position_tokens: Vec<String> = Vec::new();
    let mut color_found: Option<Color> = None;
    let mut index = 0usize;
    while index < tokens.len() {
        let token = &tokens[index];
        let lower_token = token.to_ascii_lowercase();
        if lower_token.starts_with("url(") {
            let mut combined = token.to_string();
            while !combined.contains(')') && index + 1 < tokens.len() {
                index += 1;
                combined.push(' ');
                combined.push_str(tokens[index]);
            }
            if let Some(url) = extract_css_url(&combined) {
                style.background_image = Some(url);
                style.background_gradient = None;
            }
            index += 1;
            continue;
        }
        if lower_token.starts_with("linear-gradient(")
            || lower_token.starts_with("radial-gradient(")
            || lower_token.starts_with("repeating-linear-gradient(")
            || lower_token.starts_with("repeating-radial-gradient(")
        {
            let mut combined = token.to_string();
            let mut depth = combined.matches('(').count() as i32 - combined.matches(')').count() as i32;
            while depth > 0 && index + 1 < tokens.len() {
                index += 1;
                combined.push(' ');
                combined.push_str(tokens[index]);
                depth += tokens[index].matches('(').count() as i32
                    - tokens[index].matches(')').count() as i32;
            }
            if let Some(gradient) = parse_gradient_value(&combined, font_size, root_font_size) {
                style.background_gradient = Some(gradient);
                style.background_image = None;
            }
            index += 1;
            continue;
        }
        match lower_token.as_str() {
            "repeat" => style.background_repeat = BackgroundRepeat::Repeat,
            "repeat-x" => style.background_repeat = BackgroundRepeat::RepeatX,
            "repeat-y" => style.background_repeat = BackgroundRepeat::RepeatY,
            "no-repeat" => style.background_repeat = BackgroundRepeat::NoRepeat,
            "left" | "right" | "top" | "bottom" | "center" => {
                position_tokens.push(lower_token.clone());
            }
            _ => {
                if let Some(color) = resolve_color_token(token, style.color) {
                    color_found = Some(color);
                } else if is_position_length(token) {
                    position_tokens.push(token.to_string());
                }
            }
        }
        index += 1;
    }

    if let Some(color) = color_found {
        style.background = color;
    }
    if !position_tokens.is_empty() {
        let joined = position_tokens.join(" ");
        if let Some(position) = parse_background_position(&joined, font_size, root_font_size) {
            style.background_position = position;
        }
    }
}

fn is_position_length(token: &str) -> bool {
    let lower = token.trim().to_ascii_lowercase();
    if lower == "0" {
        return true;
    }
    if lower.ends_with('%') {
        return lower.trim_end_matches('%').parse::<f32>().is_ok();
    }
    ["px", "pt", "pc", "in", "cm", "mm", "em", "rem"]
        .iter()
        .any(|suffix| {
            lower.ends_with(suffix)
                && lower
                    .trim_end_matches(suffix)
                    .trim()
                    .parse::<f32>()
                    .is_ok()
        })
}

fn parse_background_size(
    raw: &str,
    font_size: f32,
    root_font_size: f32,
) -> Option<BackgroundSize> {
    let lower = raw.trim().to_ascii_lowercase();
    match lower.as_str() {
        "cover" => return Some(BackgroundSize::Cover),
        "contain" => return Some(BackgroundSize::Contain),
        "auto" => return Some(BackgroundSize::Auto),
        _ => {}
    }
    let tokens = split_whitespace_tokens(raw);
    if tokens.is_empty() {
        return None;
    }
    let parse_dimension = |token: &str| -> Option<Dimension> {
        let token = token.trim();
        if token.eq_ignore_ascii_case("auto") {
            return Some(Dimension::Auto);
        }
        if let Some(percent) = token.strip_suffix('%') {
            return percent
                .trim()
                .parse::<f32>()
                .ok()
                .map(Dimension::Percent);
        }
        parse_length_px(token, font_size, root_font_size).map(Dimension::Px)
    };
    let width = parse_dimension(&tokens[0])?;
    let height = if tokens.len() > 1 {
        parse_dimension(&tokens[1]).unwrap_or(Dimension::Auto)
    } else {
        Dimension::Auto
    };
    Some(BackgroundSize::Explicit(width, height))
}

fn parse_background_position(
    raw: &str,
    font_size: f32,
    root_font_size: f32,
) -> Option<[BackgroundOffset; 2]> {
    let tokens = split_whitespace_tokens(raw);
    if tokens.is_empty() {
        return None;
    }
    let mut x: Option<BackgroundOffset> = None;
    let mut y: Option<BackgroundOffset> = None;
    for token in &tokens {
        let lower = token.to_ascii_lowercase();
        let (axis, offset) = match lower.as_str() {
            "left" => (0usize, BackgroundOffset::Percent(0.0)),
            "right" => (0usize, BackgroundOffset::Percent(100.0)),
            "top" => (1usize, BackgroundOffset::Percent(0.0)),
            "bottom" => (1usize, BackgroundOffset::Percent(100.0)),
            "center" => (if x.is_none() { 0 } else { 1 }, BackgroundOffset::Percent(50.0)),
            _ => {
                let offset = if let Some(percent) = lower.strip_suffix('%') {
                    BackgroundOffset::Percent(percent.trim().parse::<f32>().ok()?)
                } else {
                    BackgroundOffset::Px(parse_length_px(&lower, font_size, root_font_size)?)
                };
                (if x.is_none() { 0 } else { 1 }, offset)
            }
        };
        if axis == 0 {
            if x.is_none() {
                x = Some(offset);
            } else if y.is_none() {
                y = Some(offset);
            }
        } else if y.is_none() {
            y = Some(offset);
        } else if x.is_none() {
            x = Some(offset);
        }
    }
    // A single axis keyword (`top`, `bottom`) centers the other axis.
    let x = x.unwrap_or(BackgroundOffset::Percent(50.0));
    let y = y.unwrap_or(BackgroundOffset::Percent(50.0));
    Some([x, y])
}
