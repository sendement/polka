//! Pictures read from files, whatever shows them.

use std::path::Path;

pub const EXTS: &[&str] = &["png", "jpg", "jpeg", "jpe", "gif", "webp", "bmp", "tif", "tiff", "ico", "svg", "svgz", "heic", "heif", "hif", "avif", "jxl"];

/// Read through an outside tool (iPhone's HEIC and the like).
const BY_TOOL: &[&str] = &["heic", "heif", "hif", "avif", "jxl"];

/// A picture by name, or an X cursor (no extension) by its content.
pub fn is_picture(path: &Path, name: &str) -> bool {
    is_image(name) || crate::xcursor::is_cursor(path)
}

pub fn is_image(name: &str) -> bool {
    let lower = name.to_lowercase();
    lower.rsplit_once('.').is_some_and(|(_, e)| EXTS.contains(&e))
}

pub struct Decoded {
    pub image: image::RgbaImage,
    /// Size of the original (after rotation), before any scaling down.
    pub full: [usize; 2],
}

/// The picture upright, no side over `max_side`.
pub fn decode(path: &Path, max_side: usize) -> Result<Decoded, String> {
    use image::ImageDecoder;
    let ext = path.extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default();
    let mut img = if BY_TOOL.contains(&ext.as_str()) {
        crate::convert::decode(path)?
    } else {
        let reader = image::ImageReader::open(path).map_err(|e| e.to_string())?.with_guessed_format().map_err(|e| e.to_string())?;
        let mut dec = reader.into_decoder().map_err(|e| e.to_string())?;
        let orientation = dec.orientation().unwrap_or(image::metadata::Orientation::NoTransforms);
        let mut img = image::DynamicImage::from_decoder(dec).map_err(|e| e.to_string())?;
        img.apply_orientation(orientation);
        img
    };
    let full = [img.width() as usize, img.height() as usize];
    if img.width().max(img.height()) as usize > max_side {
        img = img.resize(max_side as u32, max_side as u32, image::imageops::FilterType::Triangle);
    }
    let rgba = img.to_rgba8();
    Ok(Decoded { image: rgba, full })
}
