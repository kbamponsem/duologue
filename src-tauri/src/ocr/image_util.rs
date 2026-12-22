//! Image decoding, orientation, thumbnails and resizing helpers.

use base64::engine::general_purpose::STANDARD as BASE64;
use base64::Engine as _;
use image::imageops::{resize, FilterType};
use image::{DynamicImage, RgbImage};
use std::io::Cursor;

pub fn decode_bytes(data: &str) -> Result<Vec<u8>, String> {
    let payload = data
        .split_once("base64,")
        .map(|(_, rest)| rest)
        .unwrap_or(data);
    let bytes = BASE64
        .decode(payload.trim())
        .map_err(|e| format!("invalid image payload: {e}"))?;
    if bytes.is_empty() {
        return Err("the image is empty".into());
    }
    Ok(bytes)
}

/// Decodes a data URL with `image`, applying the camera's EXIF orientation
/// before OCR sees the pixels.
pub fn decode_dynamic(data: &str) -> Result<DynamicImage, String> {
    let bytes = decode_bytes(data)?;
    let reader = image::ImageReader::new(Cursor::new(bytes))
        .with_guessed_format()
        .map_err(|e| format!("the image could not be read: {e}"))?;
    let mut decoder = reader
        .into_decoder()
        .map_err(|e| format!("the image could not be decoded: {e}"))?;
    let orientation = image::ImageDecoder::orientation(&mut decoder)
        .unwrap_or(image::metadata::Orientation::NoTransforms);
    let mut image = DynamicImage::from_decoder(decoder)
        .map_err(|e| format!("the image could not be decoded: {e}"))?;
    image.apply_orientation(orientation);
    Ok(image)
}

/// Smaller side of a captured page photo, used for the stored thumbnail.
pub fn thumbnail_data_url(bytes: &[u8]) -> Option<String> {
    let reader = image::ImageReader::new(Cursor::new(bytes.to_vec()))
        .with_guessed_format()
        .ok()?;
    let mut decoder = reader.into_decoder().ok()?;
    let orientation = image::ImageDecoder::orientation(&mut decoder)
        .unwrap_or(image::metadata::Orientation::NoTransforms);
    let mut image = DynamicImage::from_decoder(decoder).ok()?;
    image.apply_orientation(orientation);
    let rgb = image.to_rgb8();
    let (w, h) = rgb.dimensions();
    if w == 0 || h == 0 {
        return None;
    }
    let scale = (360.0 / w.max(h) as f32).min(1.0);
    let thumb = if scale < 0.999 {
        resize(
            &rgb,
            ((w as f32 * scale).round() as u32).max(1),
            ((h as f32 * scale).round() as u32).max(1),
            FilterType::CatmullRom,
        )
    } else {
        rgb
    };
    let mut out = Vec::new();
    let mut encoder = image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, 72);
    encoder.encode_image(&DynamicImage::ImageRgb8(thumb)).ok()?;
    Some(format!("data:image/jpeg;base64,{}", BASE64.encode(out)))
}

/// Resizes an image for GLM-OCR (max side) and encodes it as JPEG.
pub fn resize_for_glm(data_url: &str, max_side: u32) -> Result<Vec<u8>, String> {
    let source = decode_dynamic(data_url)?.to_rgb8();
    let (width, height) = source.dimensions();
    let longest = width.max(height);
    let resized: RgbImage = if longest > max_side {
        let scale = max_side as f32 / longest as f32;
        resize(
            &source,
            ((width as f32 * scale).round() as u32).max(1),
            ((height as f32 * scale).round() as u32).max(1),
            FilterType::Triangle,
        )
    } else {
        source
    };
    let mut out = Vec::new();
    let mut encoder = image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, 88);
    encoder
        .encode_image(&DynamicImage::ImageRgb8(resized))
        .map_err(|e| format!("could not encode OCR image: {e}"))?;
    Ok(out)
}
