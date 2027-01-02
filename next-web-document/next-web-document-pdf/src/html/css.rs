use std::collections::HashMap;

use scraper::{ElementRef, Selector};

use crate::html::color::Color;

/// A single `property: value` pair from a CSS block.
#[derive(Debug, Clone)]
pub struct Declaration {
    pub property: String,
    pub value: String,
    pub important: bool,
}

/// A selector + declarations rule from an author stylesheet.
#[derive(Debug, Clone)]
pub struct StyleRule {
    pub selector: Selector,
    pub specificity: (u32, u32, u32),
    pub order: usize,
    pub declarations: Vec<Declaration>,
}

impl StyleRule {
    pub fn matches(&self, element: &ElementRef<'_>) -> bool {
        self.selector.matches(element)
    }
}

/// Declarations for one `@page` margin box (`@top-center { ... }`).
#[derive(Debug, Clone)]
pub struct MarginBoxRule {
    /// Margin box name without `@`: `top-left`, `top-center`, `bottom-right`, ...
    pub position: String,
    pub declarations: Vec<Declaration>,
}

/// Declarations collected from one `@page` rule.
#[derive(Debug, Clone, Default)]
pub struct PageRule {
    /// `None` applies to every page; `Some("first" | "left" | "right")` targets
    /// pseudo pages.
    pub selector: Option<String>,
    pub declarations: Vec<Declaration>,
    pub margin_boxes: Vec<MarginBoxRule>,
}

/// Declarations collected from one `@font-face` rule.
#[derive(Debug, Clone, Default)]
pub struct FontFaceRule {
    pub declarations: Vec<Declaration>,
}

#[derive(Debug, Clone, Default)]
pub struct StyleSheet {
    pub rules: Vec<StyleRule>,
    pub page_rules: Vec<PageRule>,
    pub font_faces: Vec<FontFaceRule>,
    pub pseudo_rules: Vec<PseudoRule>,
}

impl StyleSheet {
    pub fn parse(css: &str) -> Self {
        let mut sheet = Self::default();
        let mut order = 0usize;
        let cleaned = strip_comments(css);
        parse_rule_list(&cleaned, &mut sheet, &mut order);
        sheet
    }

    pub fn extend(&mut self, css: &str, order: &mut usize) {
        let cleaned = strip_comments(css);
        parse_rule_list(&cleaned, self, order);
    }
}

fn parse_rule_list(css: &str, sheet: &mut StyleSheet, order: &mut usize) {
    let bytes = css.as_bytes();
    let len = bytes.len();
    let mut i = 0usize;

    while i < len {
        // Skip whitespace.
        while i < len && bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        if i >= len {
            break;
        }

        if bytes[i] == b'@' {
            let name_start = i + 1;
            let mut j = name_start;
            while j < len && (bytes[j].is_ascii_alphanumeric() || bytes[j] == b'-') {
                j += 1;
            }
            let name = css[name_start..j].to_ascii_lowercase();
            let mut k = j;
            while k < len && bytes[k].is_ascii_whitespace() {
                k += 1;
            }
            let prelude_start = k;
            let mut quote: Option<u8> = None;
            while k < len {
                let b = bytes[k];
                if let Some(q) = quote {
                    if b == q {
                        quote = None;
                    }
                } else if b == b'"' || b == b'\'' {
                    quote = Some(b);
                } else if b == b'{' || b == b';' {
                    break;
                }
                k += 1;
            }
            if k >= len {
                break;
            }
            let prelude = css[prelude_start..k].trim();
            if bytes[k] == b';' {
                i = k + 1;
                continue;
            }

            let Some(close) = find_matching_brace(css, k) else {
                break;
            };
            let body = &css[k + 1..close];
            match name.as_str() {
                "media" => {
                    let lower = prelude.to_ascii_lowercase();
                    // Screen-only media blocks are ignored; print and all are applied.
                    let applies = lower.is_empty()
                        || lower.contains("print")
                        || lower.contains("all");
                    if applies && !lower.contains("screen") {
                        parse_rule_list(body, sheet, order);
                    }
                }
                "page" => {
                    let selector = parse_page_selector(prelude);
                    let (declarations, margin_boxes) = parse_page_body(body);
                    if !declarations.is_empty() || !margin_boxes.is_empty() {
                        sheet.page_rules.push(PageRule {
                            selector,
                            declarations,
                            margin_boxes,
                        });
                    }
                }
                "font-face" => {
                    let declarations = parse_declarations(body);
                    if !declarations.is_empty() {
                        sheet.font_faces.push(FontFaceRule { declarations });
                    }
                }
                _ => {}
            }
            i = close + 1;
            continue;
        }

        // Regular rule: selector prelude followed by a declaration block.
        let selector_start = i;
        let mut k = i;
        let mut quote: Option<u8> = None;
        while k < len {
            let b = bytes[k];
            if let Some(q) = quote {
                if b == q {
                    quote = None;
                }
            } else if b == b'"' || b == b'\'' {
                quote = Some(b);
            } else if b == b'{' {
                break;
            } else if b == b'}' {
                // Stray closing brace; skip it.
                k += 1;
                break;
            }
            k += 1;
        }
        if k >= len {
            break;
        }
        if bytes[k] == b'}' {
            i = k;
            continue;
        }
        let selector_text = &css[selector_start..k];
        let Some(close) = find_matching_brace(css, k) else {
            break;
        };
        let body = &css[k + 1..close];
        let declarations = parse_declarations(body);
        if !declarations.is_empty() {
            for part in split_top_level(selector_text, ',') {
                let part = part.trim();
                if part.is_empty() {
                    continue;
                }
                let (base, pseudo) = split_pseudo_element(part);
                if let Some(kind) = pseudo {
                    if let Ok(selector) = Selector::parse(base) {
                        sheet.pseudo_rules.push(PseudoRule {
                            selector,
                            kind,
                            specificity: compute_specificity(base),
                            order: *order,
                            declarations: declarations.clone(),
                        });
                        *order += 1;
                    }
                    continue;
                }
                if let Ok(selector) = Selector::parse(part) {
                    sheet.rules.push(StyleRule {
                        selector,
                        specificity: compute_specificity(part),
                        order: *order,
                        declarations: declarations.clone(),
                    });
                    *order += 1;
                }
            }
        }
        i = close + 1;
    }
}

/// `::before` / `::after` pseudo element kind.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PseudoElement {
    Before,
    After,
}

/// A style rule whose selector targets a `::before` / `::after` pseudo element.
#[derive(Debug, Clone)]
pub struct PseudoRule {
    pub selector: Selector,
    pub kind: PseudoElement,
    pub specificity: (u32, u32, u32),
    pub order: usize,
    pub declarations: Vec<Declaration>,
}

/// Split a selector ending with `::before` / `::after` (or the legacy
/// `:before` / `:after` form) into its base selector and pseudo element kind.
fn split_pseudo_element(selector: &str) -> (&str, Option<PseudoElement>) {
    let trimmed = selector.trim();
    let lower = trimmed.to_ascii_lowercase();
    let candidates = [
        ("::before", PseudoElement::Before),
        ("::after", PseudoElement::After),
        (":before", PseudoElement::Before),
        (":after", PseudoElement::After),
    ];
    for (suffix, kind) in candidates {
        if lower.ends_with(suffix) {
            let base = trimmed[..trimmed.len() - suffix.len()].trim();
            let base = if base.is_empty() { "*" } else { base };
            return (base, Some(kind));
        }
    }
    (trimmed, None)
}

/// Parse the prelude of an `@page` rule: `""`, `":first"`, `"invoice:left"`, ...
fn parse_page_selector(prelude: &str) -> Option<String> {
    let trimmed = prelude.trim();
    if trimmed.is_empty() {
        return None;
    }
    if let Some((_, pseudo)) = trimmed.split_once(':') {
        let name = pseudo
            .trim()
            .chars()
            .take_while(|ch| ch.is_ascii_alphabetic())
            .collect::<String>()
            .to_ascii_lowercase();
        if !name.is_empty() {
            return Some(name);
        }
    }
    // Named pages are treated as default pages.
    None
}

fn is_margin_box(name: &str) -> bool {
    matches!(
        name,
        "top-left-corner"
            | "top-left"
            | "top-center"
            | "top-right"
            | "top-right-corner"
            | "bottom-left-corner"
            | "bottom-left"
            | "bottom-center"
            | "bottom-right"
            | "bottom-right-corner"
            | "left-top"
            | "left-middle"
            | "left-bottom"
            | "right-top"
            | "right-middle"
            | "right-bottom"
    )
}

/// Split the body of an `@page` rule into top-level declarations and nested
/// margin-box at-rules (`@top-center { ... }`).
fn parse_page_body(body: &str) -> (Vec<Declaration>, Vec<MarginBoxRule>) {
    let bytes = body.as_bytes();
    let len = bytes.len();
    let mut declarations_text = String::new();
    let mut margin_boxes = Vec::new();
    let mut i = 0usize;
    let mut quote: Option<u8> = None;

    while i < len {
        let byte = bytes[i];
        if let Some(q) = quote {
            if byte == b'\\' && i + 1 < len {
                let ch = body[i..].chars().next().unwrap();
                declarations_text.push(ch);
                i += ch.len_utf8();
                let next = body[i..].chars().next().unwrap();
                declarations_text.push(next);
                i += next.len_utf8();
                continue;
            }
            if byte == q {
                quote = None;
            }
            let ch = body[i..].chars().next().unwrap();
            declarations_text.push(ch);
            i += ch.len_utf8();
            continue;
        }
        match byte {
            b'"' | b'\'' => {
                quote = Some(byte);
                let ch = body[i..].chars().next().unwrap();
                declarations_text.push(ch);
                i += ch.len_utf8();
            }
            b'@' => {
                let name_start = i + 1;
                let mut j = name_start;
                while j < len && (bytes[j].is_ascii_alphanumeric() || bytes[j] == b'-') {
                    j += 1;
                }
                let name = body[name_start..j].to_ascii_lowercase();
                let mut k = j;
                while k < len && bytes[k].is_ascii_whitespace() {
                    k += 1;
                }
                if k < len && bytes[k] == b'{' {
                    if let Some(close) = find_matching_brace(body, k) {
                        if is_margin_box(&name) {
                            let declarations =
                                parse_declarations(&body[k + 1..close]);
                            if !declarations.is_empty() {
                                margin_boxes.push(MarginBoxRule {
                                    position: name,
                                    declarations,
                                });
                            }
                        }
                        i = close + 1;
                        continue;
                    }
                }
                // Unknown at-rule without a block: skip the `@name` token.
                i = j;
            }
            _ => {
                let ch = body[i..].chars().next().unwrap();
                declarations_text.push(ch);
                i += ch.len_utf8();
            }
        }
    }

    (parse_declarations(&declarations_text), margin_boxes)
}

/// Remove CSS comments while preserving string literals.
fn strip_comments(css: &str) -> String {
    let mut output = String::with_capacity(css.len());
    let bytes = css.as_bytes();
    let len = bytes.len();
    let mut i = 0usize;
    let mut quote: Option<u8> = None;

    while i < len {
        let b = bytes[i];
        if let Some(q) = quote {
            output.push(b as char);
            if b == q {
                quote = None;
            }
            i += 1;
            continue;
        }
        if b == b'"' || b == b'\'' {
            quote = Some(b);
            output.push(b as char);
            i += 1;
            continue;
        }
        if b == b'/' && i + 1 < len && bytes[i + 1] == b'*' {
            i += 2;
            while i + 1 < len && !(bytes[i] == b'*' && bytes[i + 1] == b'/') {
                i += 1;
            }
            i = (i + 2).min(len);
            continue;
        }
        // Push the whole UTF-8 character when not ASCII.
        if b.is_ascii() {
            output.push(b as char);
            i += 1;
        } else {
            let ch = css[i..].chars().next().unwrap();
            output.push(ch);
            i += ch.len_utf8();
        }
    }

    output
}

fn find_matching_brace(css: &str, open_index: usize) -> Option<usize> {
    let bytes = css.as_bytes();
    let len = bytes.len();
    let mut depth = 0usize;
    let mut i = open_index;
    let mut quote: Option<u8> = None;

    while i < len {
        let b = bytes[i];
        if let Some(q) = quote {
            if b == b'\\' && i + 1 < len {
                i += 2;
                continue;
            }
            if b == q {
                quote = None;
            }
        } else if b == b'"' || b == b'\'' {
            quote = Some(b);
        } else if b == b'{' {
            depth += 1;
        } else if b == b'}' {
            depth -= 1;
            if depth == 0 {
                return Some(i);
            }
        }
        i += 1;
    }

    None
}

/// Parse declarations from the inside of a CSS block (without surrounding braces).
pub fn parse_declarations(input: &str) -> Vec<Declaration> {
    let mut declarations = Vec::new();
    for segment in split_top_level(input, ';') {
        let segment = segment.trim();
        if segment.is_empty() {
            continue;
        }
        let Some(colon) = find_top_level_char(segment, ':') else {
            continue;
        };
        let property = segment[..colon].trim().to_ascii_lowercase();
        if property.is_empty() {
            continue;
        }
        let mut value = segment[colon + 1..].trim().to_string();
        let mut important = false;

        if let Some(bang) = find_important_marker(&value) {
            let rest = value[bang + 1..].trim().to_ascii_lowercase();
            if rest == "important" {
                important = true;
                value = value[..bang].trim_end().to_string();
            }
        }
        if value.is_empty() {
            continue;
        }
        declarations.push(Declaration {
            property,
            value,
            important,
        });
    }
    declarations
}

fn find_important_marker(value: &str) -> Option<usize> {
    let bytes = value.as_bytes();
    let mut quote: Option<u8> = None;
    let mut depth = 0usize;
    let mut i = 0usize;
    while i < bytes.len() {
        let b = bytes[i];
        if let Some(q) = quote {
            if b == q {
                quote = None;
            }
        } else {
            match b {
                b'"' | b'\'' => quote = Some(b),
                b'(' => depth += 1,
                b')' => depth = depth.saturating_sub(1),
                b'!' if depth == 0 => return Some(i),
                _ => {}
            }
        }
        i += 1;
    }
    None
}

fn find_top_level_char(input: &str, target: char) -> Option<usize> {
    let bytes = input.as_bytes();
    let mut quote: Option<u8> = None;
    let mut depth = 0usize;
    let mut i = 0usize;
    while i < bytes.len() {
        let b = bytes[i];
        if let Some(q) = quote {
            if b == q {
                quote = None;
            }
        } else {
            match b {
                b'"' | b'\'' => quote = Some(b),
                b'(' | b'[' => depth += 1,
                b')' | b']' => depth = depth.saturating_sub(1),
                _ if b == target as u8 && depth == 0 => return Some(i),
                _ => {}
            }
        }
        i += 1;
    }
    None
}

/// Split on a single-character separator, ignoring separators in strings/parentheses.
pub(crate) fn split_top_level(input: &str, separator: char) -> Vec<&str> {
    let mut parts = Vec::new();
    let bytes = input.as_bytes();
    let sep = separator as u8;
    let mut quote: Option<u8> = None;
    let mut depth = 0usize;
    let mut start = 0usize;
    let mut i = 0usize;

    while i < bytes.len() {
        let b = bytes[i];
        if let Some(q) = quote {
            if b == q {
                quote = None;
            }
        } else {
            match b {
                b'"' | b'\'' => quote = Some(b),
                b'(' | b'[' => depth += 1,
                b')' | b']' => depth = depth.saturating_sub(1),
                _ if b == sep && depth == 0 => {
                    parts.push(&input[start..i]);
                    start = i + 1;
                }
                _ => {}
            }
        }
        i += 1;
    }
    parts.push(&input[start..]);
    parts
}

/// Split a CSS value into whitespace separated tokens, keeping function arguments intact.
pub(crate) fn split_whitespace_tokens(input: &str) -> Vec<&str> {
    let mut tokens = Vec::new();
    let bytes = input.as_bytes();
    let mut quote: Option<u8> = None;
    let mut depth = 0usize;
    let mut start: Option<usize> = None;
    let mut i = 0usize;

    while i < bytes.len() {
        let b = bytes[i];
        if let Some(q) = quote {
            if b == q {
                quote = None;
            }
            i += 1;
            continue;
        }
        match b {
            b'"' | b'\'' => {
                quote = Some(b);
                if start.is_none() {
                    start = Some(i);
                }
            }
            b'(' => {
                depth += 1;
                if start.is_none() {
                    start = Some(i);
                }
            }
            b')' => {
                depth = depth.saturating_sub(1);
                if start.is_none() {
                    start = Some(i);
                }
            }
            b if b.is_ascii_whitespace() && depth == 0 => {
                if let Some(s) = start.take() {
                    tokens.push(&input[s..i]);
                }
            }
            _ => {
                if start.is_none() {
                    start = Some(i);
                }
            }
        }
        i += 1;
    }
    if let Some(s) = start {
        tokens.push(&input[s..]);
    }
    tokens
}

/// Compute an approximate CSS specificity `(id, class/attr/pseudo-class, element)`.
pub fn compute_specificity(selector: &str) -> (u32, u32, u32) {
    let mut ids = 0u32;
    let mut classes = 0u32;
    let mut elements = 0u32;

    // Strip functional pseudo class arguments to avoid counting their inner tokens twice.
    let mut cleaned = String::with_capacity(selector.len());
    let mut chars = selector.chars().peekable();
    while let Some(ch) = chars.next() {
        cleaned.push(ch);
        if ch == '(' {
            let mut depth = 1usize;
            while let Some(inner) = chars.next() {
                if inner == '(' {
                    depth += 1;
                } else if inner == ')' {
                    depth -= 1;
                    if depth == 0 {
                        cleaned.push(')');
                        break;
                    }
                }
            }
        }
    }
    let cleaned = cleaned.as_str();
    let bytes = cleaned.as_bytes();
    let len = bytes.len();
    let mut i = 0usize;
    let mut expecting_element = true;

    while i < len {
        let b = bytes[i];
        match b {
            b'#' => {
                ids += 1;
                expecting_element = false;
                i += 1;
                while i < len && is_ident_char(bytes[i]) {
                    i += 1;
                }
            }
            b'.' => {
                classes += 1;
                expecting_element = false;
                i += 1;
                while i < len && is_ident_char(bytes[i]) {
                    i += 1;
                }
            }
            b'[' => {
                classes += 1;
                expecting_element = false;
                let mut depth = 1usize;
                i += 1;
                while i < len && depth > 0 {
                    if bytes[i] == b'[' {
                        depth += 1;
                    } else if bytes[i] == b']' {
                        depth -= 1;
                    }
                    i += 1;
                }
            }
            b':' => {
                let is_pseudo_element = i + 1 < len && bytes[i + 1] == b':';
                if is_pseudo_element {
                    elements += 1;
                    i += 2;
                } else {
                    classes += 1;
                    i += 1;
                }
                expecting_element = false;
                while i < len && is_ident_char(bytes[i]) {
                    i += 1;
                }
            }
            b' ' | b'\t' | b'\n' | b'\r' | b'>' | b'+' | b'~' | b',' | b'*' => {
                expecting_element = b == b' ' || b == b'>' || b == b'+' || b == b'~';
                i += 1;
            }
            _ if is_ident_start(b) => {
                if expecting_element {
                    elements += 1;
                }
                expecting_element = false;
                while i < len && is_ident_char(bytes[i]) {
                    i += 1;
                }
            }
            _ => {
                i += 1;
            }
        }
    }

    (ids, classes, elements)
}

fn is_ident_start(b: u8) -> bool {
    b.is_ascii_alphabetic() || b == b'_' || b >= 0x80
}

fn is_ident_char(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'_' || b == b'-' || b >= 0x80
}

/// Inline `style="..."` attribute parser.
pub fn parse_inline_style(style: &str) -> Vec<Declaration> {
    parse_declarations(style)
}

/// Parse a CSS color keyword/value into a `Color`.
pub fn parse_color(value: &str) -> Option<Color> {
    Color::parse(value)
}

/// Small helper to index declarations by property (last wins), useful for tests/tools.
pub fn declarations_map(declarations: &[Declaration]) -> HashMap<String, String> {
    let mut map = HashMap::new();
    for declaration in declarations {
        map.insert(declaration.property.clone(), declaration.value.clone());
    }
    map
}
