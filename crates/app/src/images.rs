use std::{
    collections::HashMap,
    io::Cursor,
    sync::{Arc, RwLock},
};

use safe_writing_core::AppCore;

pub type ImageCache = Arc<RwLock<HashMap<String, Arc<gpui::Image>>>>;

pub fn to_png_bytes(bytes: &[u8]) -> Option<Vec<u8>> {
    let img = image::load_from_memory(bytes).ok()?;
    let mut out = Vec::new();
    img.write_to(&mut Cursor::new(&mut out), image::ImageFormat::Png)
        .ok()?;
    Some(out)
}

pub fn cache_png_image(cache: &ImageCache, digest: &str, png_bytes: &[u8]) {
    let image = Arc::new(gpui::Image::from_bytes(
        gpui::ImageFormat::Png,
        png_bytes.to_vec(),
    ));
    if let Ok(mut map) = cache.write() {
        map.insert(digest.to_string(), image);
    }
}

pub fn rebuild_image_cache(core: &AppCore, cache: &ImageCache) {
    let mut next = HashMap::new();
    if let Some(session) = &core.current_session {
        for (digest, index) in &session.image_digests {
            if let Some(raw) = session.plaintext.images().get(*index)
                && let Some(png) = to_png_bytes(raw)
            {
                next.insert(
                    digest.clone(),
                    Arc::new(gpui::Image::from_bytes(gpui::ImageFormat::Png, png)),
                );
            }
        }
    }
    if let Ok(mut map) = cache.write() {
        *map = next;
    }
}

pub fn fallback_image() -> Arc<gpui::Image> {
    let rgba = image::RgbaImage::from_pixel(1, 1, image::Rgba([0, 0, 0, 0]));
    let mut bytes = Vec::new();
    let _ = image::DynamicImage::ImageRgba8(rgba)
        .write_to(&mut Cursor::new(&mut bytes), image::ImageFormat::Png);
    Arc::new(gpui::Image::from_bytes(gpui::ImageFormat::Png, bytes))
}

pub fn sample_illustration_png() -> Vec<u8> {
    let mut buf = image::RgbImage::new(360, 160);
    for (x, y, pixel) in buf.enumerate_pixels_mut() {
        let band = ((x / 30) % 2 == (y / 30) % 2) as u8 * 35;
        *pixel = image::Rgb([
            70 + band,
            90 + (x * 50 / 360) as u8,
            170 + (y * 50 / 160) as u8 - band / 2,
        ]);
    }
    let mut out = Vec::new();
    let _ = image::DynamicImage::ImageRgb8(buf)
        .write_to(&mut Cursor::new(&mut out), image::ImageFormat::Png);
    out
}

pub fn distinct_sample_png() -> Vec<u8> {
    let mut buf = image::RgbaImage::new(80, 60);
    for (x, y, p) in buf.enumerate_pixels_mut() {
        *p = image::Rgba([(x * 3) as u8, (y * 4) as u8, 200, 255]);
    }
    let mut out = Vec::new();
    let _ = image::DynamicImage::ImageRgba8(buf)
        .write_to(&mut Cursor::new(&mut out), image::ImageFormat::Png);
    out
}

pub fn resolve_cached_image(
    cache: &ImageCache,
    fallback: &Arc<gpui::Image>,
    uri: &str,
) -> gpui::ImageSource {
    let key = uri
        .trim()
        .strip_prefix("digest:")
        .unwrap_or(uri.trim())
        .trim_matches('<')
        .trim_matches('>')
        .to_string();
    let found = cache.read().ok().and_then(|map| map.get(&key).cloned());
    gpui::ImageSource::Image(found.unwrap_or_else(|| fallback.clone()))
}
