use std::{
    collections::HashMap,
    fs,
    path::{Path, PathBuf},
};

use base64::Engine;
use image::DynamicImage;

/// Original JPEG payload kept for `/DCTDecode` passthrough.
#[derive(Debug, Clone)]
pub struct JpegImage {
    pub bytes: Vec<u8>,
    /// Number of components from the SOF marker (1 = gray, 3 = RGB, 4 = CMYK).
    pub components: u8,
    pub bits_per_component: u8,
}

/// Decoded image kept in memory until the PDF is written.
#[derive(Debug, Clone)]
pub struct StoredImage {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
    pub jpeg: Option<JpegImage>,
}

impl StoredImage {
    pub fn to_rgb_and_alpha(&self) -> (Vec<u8>, Option<Vec<u8>>) {
        let pixel_count = self.width as usize * self.height as usize;
        let mut rgb = Vec::with_capacity(pixel_count * 3);
        let mut alpha = Vec::with_capacity(pixel_count);
        let mut has_alpha = false;
        for px in self.rgba.chunks_exact(4) {
            rgb.extend_from_slice(&px[..3]);
            alpha.push(px[3]);
            has_alpha |= px[3] < 255;
        }
        (rgb, has_alpha.then_some(alpha))
    }
}

/// Resolves and decodes `<img src="...">` resources.
#[derive(Default)]
pub struct ImageStore {
    images: Vec<StoredImage>,
    cache: HashMap<String, Option<usize>>,
}

impl ImageStore {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn get(&self, index: usize) -> Option<&StoredImage> {
        self.images.get(index)
    }

    pub fn len(&self) -> usize {
        self.images.len()
    }

    pub fn is_empty(&self) -> bool {
        self.images.is_empty()
    }

    /// Load an image source (data URI, local path, file:// URL). Network URLs are skipped.
    pub fn load(&mut self, src: &str, base_path: Option<&Path>) -> Option<usize> {
        let key = format!("{}\u{1}{:?}", src.trim(), base_path);
        if let Some(cached) = self.cache.get(&key) {
            return *cached;
        }
        let loaded = self.load_inner(src.trim(), base_path);
        if loaded.is_none() {
            tracing::warn!("unable to load image resource: {}", src.trim());
        }
        self.cache.insert(key, loaded);
        loaded
    }

    fn load_inner(&mut self, src: &str, base_path: Option<&Path>) -> Option<usize> {
        if src.is_empty() {
            return None;
        }
        let (bytes, declared_svg) = if let Some(rest) = src.strip_prefix("data:") {
            let (meta, payload) = rest.split_once(',')?;
            let meta_lower = meta.to_ascii_lowercase();
            let bytes = if meta_lower.contains(";base64") {
                base64::engine::general_purpose::STANDARD
                    .decode(payload.trim())
                    .ok()?
            } else {
                percent_decode(payload).into_bytes()
            };
            (bytes, meta_lower.contains("image/svg+xml"))
        } else if src.starts_with("http://")
            || src.starts_with("https://")
            || src.starts_with("//")
        {
            // Network fetching is intentionally not performed in the renderer.
            return None;
        } else {
            let path = resolve_path(src, base_path)?;
            let is_svg = path
                .extension()
                .and_then(|ext| ext.to_str())
                .is_some_and(|ext| ext.eq_ignore_ascii_case("svg"));
            (fs::read(path).ok()?, is_svg)
        };

        if declared_svg || looks_like_svg(&bytes) {
            return self.load_svg(&bytes);
        }

        if bytes.starts_with(&[0xFF, 0xD8]) {
            if let Some(info) = jpeg_info(&bytes) {
                let image = image::load_from_memory(&bytes).ok()?;
                let rgba = image.to_rgba8();
                let index = self.images.len();
                self.images.push(StoredImage {
                    width: info.width,
                    height: info.height,
                    rgba: rgba.into_raw(),
                    jpeg: Some(JpegImage {
                        bytes,
                        components: info.components,
                        bits_per_component: info.bits_per_component,
                    }),
                });
                return Some(index);
            }
        }

        let image = image::load_from_memory(&bytes).ok()?;
        let rgba = image.to_rgba8();
        let (width, height) = (rgba.width(), rgba.height());
        let index = self.images.len();
        self.images.push(StoredImage {
            width,
            height,
            rgba: rgba.into_raw(),
            jpeg: None,
        });
        Some(index)
    }

    fn load_svg(&mut self, bytes: &[u8]) -> Option<usize> {
        #[cfg(feature = "svg")]
        {
            let (width, height, rgba) = rasterize_svg(bytes)?;
            let index = self.images.len();
            self.images.push(StoredImage {
                width,
                height,
                rgba,
                jpeg: None,
            });
            return Some(index);
        }
        #[cfg(not(feature = "svg"))]
        {
            let _ = bytes;
            tracing::warn!("SVG image encountered but the `svg` feature is disabled");
            None
        }
    }

    pub fn push(&mut self, image: DynamicImage) -> usize {
        let rgba = image.to_rgba8();
        let (width, height) = (rgba.width(), rgba.height());
        let index = self.images.len();
        self.images.push(StoredImage {
            width,
            height,
            rgba: rgba.into_raw(),
            jpeg: None,
        });
        index
    }

    /// Insert an already decoded RGBA buffer (used by SVG rasterization / tests).
    pub fn push_rgba(&mut self, width: u32, height: u32, rgba: Vec<u8>) -> usize {
        let index = self.images.len();
        self.images.push(StoredImage {
            width,
            height,
            rgba,
            jpeg: None,
        });
        index
    }

    pub fn images(&self) -> &[StoredImage] {
        &self.images
    }
}

#[derive(Clone, Copy)]
struct JpegInfo {
    width: u32,
    height: u32,
    components: u8,
    bits_per_component: u8,
}

/// Parse the JPEG SOF marker to obtain dimensions and component count without decoding.
fn jpeg_info(data: &[u8]) -> Option<JpegInfo> {
    if data.len() < 4 || data[0] != 0xFF || data[1] != 0xD8 {
        return None;
    }
    let mut i = 2usize;
    while i + 3 < data.len() {
        if data[i] != 0xFF {
            i += 1;
            continue;
        }
        let marker = data[i + 1];
        if marker == 0xFF {
            i += 1;
            continue;
        }
        if marker == 0xD8 || marker == 0x01 || (0xD0..=0xD7).contains(&marker) {
            i += 2;
            continue;
        }
        let length = usize::from(u16::from_be_bytes([data[i + 2], data[i + 3]]));
        if length < 2 {
            return None;
        }
        let is_sof = matches!(
            marker,
            0xC0 | 0xC1 | 0xC2 | 0xC3 | 0xC5 | 0xC6 | 0xC7 | 0xC9 | 0xCA | 0xCB | 0xCD | 0xCE
                | 0xCF
        );
        if is_sof && i + 9 < data.len() {
            let bits = data[i + 4];
            let height = u32::from(u16::from_be_bytes([data[i + 5], data[i + 6]]));
            let width = u32::from(u16::from_be_bytes([data[i + 7], data[i + 8]]));
            let components = data[i + 9];
            return Some(JpegInfo {
                width,
                height,
                components,
                bits_per_component: bits,
            });
        }
        i += 2 + length;
    }
    None
}

fn looks_like_svg(bytes: &[u8]) -> bool {
    let head = &bytes[..bytes.len().min(512)];
    let text = String::from_utf8_lossy(head);
    let trimmed = text.trim_start();
    (trimmed.starts_with("<svg") || trimmed.starts_with("<?xml"))
        && text.to_ascii_lowercase().contains("<svg")
}

#[cfg(feature = "svg")]
fn rasterize_svg(data: &[u8]) -> Option<(u32, u32, Vec<u8>)> {
    use resvg::tiny_skia;

    let options = usvg::Options::default();
    let tree = usvg::Tree::from_data(data, &options).ok()?;
    let size = tree.size();
    let mut width = size.width();
    let mut height = size.height();
    if !width.is_finite() || !height.is_finite() || width <= 0.0 || height <= 0.0 {
        width = 300.0;
        height = 150.0;
    }
    let max_dim = width.max(height);
    let scale = if max_dim > 2048.0 {
        2048.0 / max_dim
    } else {
        2.0
    };
    let out_width = (width * scale).round().max(1.0) as u32;
    let out_height = (height * scale).round().max(1.0) as u32;
    let mut pixmap = tiny_skia::Pixmap::new(out_width, out_height)?;
    resvg::render(
        &tree,
        tiny_skia::Transform::from_scale(scale, scale),
        &mut pixmap.as_mut(),
    );
    let rgba = unpremultiply_rgba(pixmap.data());
    Some((out_width, out_height, rgba))
}

/// tiny-skia pixmaps are premultiplied; convert to straight RGBA.
#[cfg(feature = "svg")]
fn unpremultiply_rgba(data: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(data.len());
    for px in data.chunks_exact(4) {
        let alpha = px[3];
        if alpha == 0 || alpha == 255 {
            out.extend_from_slice(px);
        } else {
            let div = u32::from(alpha);
            for channel in &px[..3] {
                let value = (u32::from(*channel) * 255 + div / 2) / div;
                out.push(value.min(255) as u8);
            }
            out.push(alpha);
        }
    }
    out
}

fn resolve_path(src: &str, base_path: Option<&Path>) -> Option<PathBuf> {
    let src = src.trim();
    let stripped = src.strip_prefix("file://").unwrap_or(src);
    let path = Path::new(stripped);
    if path.is_absolute() {
        return Some(path.to_path_buf());
    }
    let base = base_path?;
    Some(base.join(path))
}

fn percent_decode(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut output = Vec::with_capacity(bytes.len());
    let mut i = 0usize;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            if let Ok(value) = u8::from_str_radix(&input[i + 1..i + 3], 16) {
                output.push(value);
                i += 3;
                continue;
            }
        }
        output.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&output).into_owned()
}
