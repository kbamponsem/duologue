//! Native (Rust) OCR preprocessing and post-processing.
//!
//! Tesseract itself still runs in the frontend WebAssembly worker, but the
//! heavy pixel work and the French text repairs happen here at native speed
//! using the `image` crate plus `unicode-normalization` and `regex`:
//! * `preprocess_page` – 2x upscale when small, grayscale, auto-contrast,
//!   light denoise and Otsu threshold for book pages.
//! * `cover_variants` – crop/scale a cover and build the five OCR variants
//!   (colour, saturation mask, redness+saturation mask, Otsu, adaptive).
//! * `postprocess_page_text` / `postprocess_cover_lines` – Unicode NFC,
//!   whitespace cleanup and French diacritic/elision restoration.

use base64::engine::general_purpose::STANDARD as BASE64;
use base64::Engine as _;
use image::imageops::{resize, FilterType};
use image::{DynamicImage, GrayImage, ImageFormat, RgbImage};
use regex::Regex;
use serde::Serialize;
use std::collections::{HashMap, HashSet};
use std::io::Cursor;
use std::sync::OnceLock;
use unicode_normalization::UnicodeNormalization;

const PAGE_UPSCALE_THRESHOLD: u32 = 1500;
const COVER_TARGET_SIDE: f32 = 2100.0;
const COVER_MAX_UPSCALE: f32 = 2.0;

static DIACRITICS: OnceLock<HashMap<&'static str, &'static str>> = OnceLock::new();
static COMMON_UNACCENTED: OnceLock<HashSet<&'static str>> = OnceLock::new();
static DIACRITICS_DATA: &str = include_str!("../resources/ocr/french-diacritics.tsv");
static COMMON_UNACCENTED_DATA: &str =
    include_str!("../resources/ocr/french-common-unaccented.txt");

#[derive(Debug, Clone, Serialize)]
pub struct OcrVariantImage {
    pub name: String,
    pub data_url: String,
}

fn diacritics() -> &'static HashMap<&'static str, &'static str> {
    DIACRITICS.get_or_init(|| {
        DIACRITICS_DATA
            .lines()
            .filter_map(|line| line.split_once('\t'))
            .map(|(plain, accented)| (plain.trim(), accented.trim()))
            .filter(|(plain, accented)| !plain.is_empty() && !accented.is_empty())
            .collect()
    })
}

fn common_unaccented() -> &'static HashSet<&'static str> {
    COMMON_UNACCENTED.get_or_init(|| {
        COMMON_UNACCENTED_DATA
            .lines()
            .map(str::trim)
            .filter(|line| !line.is_empty())
            .collect()
    })
}

fn decode_data_url(data: &str) -> Result<Vec<u8>, String> {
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

fn encode_data_url(image: &DynamicImage) -> Result<String, String> {
    let mut buffer = Vec::new();
    image
        .write_to(&mut Cursor::new(&mut buffer), ImageFormat::Png)
        .map_err(|e| format!("could not encode OCR image: {e}"))?;
    Ok(format!("data:image/png;base64,{}", BASE64.encode(buffer)))
}

fn decode_rgb(data: &str) -> Result<RgbImage, String> {
    let bytes = decode_data_url(data)?;
    // Phone camera JPEGs usually carry an EXIF orientation (often 90°).
    // `load_from_memory` ignores EXIF and would feed Tesseract a sideways
    // photo (terrible "French recognition"); decode through ImageReader so the
    // orientation can be applied before any OCR preprocessing.
    let reader = image::ImageReader::new(Cursor::new(bytes))
        .with_guessed_format()
        .map_err(|e| format!("the image could not be read: {e}"))?;
    let mut decoder = reader
        .into_decoder()
        .map_err(|e| format!("the image could not be decoded: {e}"))?;
    let orientation =
        image::ImageDecoder::orientation(&mut decoder).unwrap_or(image::metadata::Orientation::NoTransforms);
    let mut image = DynamicImage::from_decoder(decoder)
        .map_err(|e| format!("the image could not be decoded: {e}"))?;
    image.apply_orientation(orientation);
    Ok(image.to_rgb8())
}

#[inline]
fn luma(r: u8, g: u8, b: u8) -> f32 {
    0.299 * r as f32 + 0.587 * g as f32 + 0.114 * b as f32
}

/// Auto-contrast lookup table between the 2nd and 98th luminance percentiles.
fn contrast_lut(gray: &[f32]) -> [f32; 256] {
    let mut histogram = [0u32; 256];
    for value in gray {
        histogram[(*value).round().clamp(0.0, 255.0) as usize] += 1;
    }
    let total = gray.len() as f32;
    let mut low = 0usize;
    let mut seen = 0u32;
    for (v, count) in histogram.iter().enumerate() {
        seen += *count;
        if seen as f32 > total * 0.02 {
            low = v;
            break;
        }
    }
    let mut high = 255usize;
    seen = 0;
    for (v, count) in histogram.iter().enumerate().rev() {
        seen += *count;
        if seen as f32 > total * 0.02 {
            high = v;
            break;
        }
    }
    let range = (high.saturating_sub(low)).max(1) as f32;
    let mut lut = [0f32; 256];
    for (v, slot) in lut.iter_mut().enumerate() {
        *slot = if v <= low {
            0.0
        } else if v >= high {
            255.0
        } else {
            (v - low) as f32 * 255.0 / range
        };
    }
    lut
}

/// Separable 3x3 box blur (light denoise, same strength as the former JS path).
fn box_blur_3x3(values: &[f32], width: usize, height: usize) -> Vec<f32> {
    let mut temp = vec![0f32; values.len()];
    let mut out = vec![0f32; values.len()];
    for y in 0..height {
        let row = y * width;
        for x in 0..width {
            let left = values[row + x.saturating_sub(1)];
            let centre = values[row + x];
            let right = values[row + (x + 1).min(width - 1)];
            temp[row + x] = (left + centre + right) / 3.0;
        }
    }
    for y in 0..height {
        let up = y.saturating_sub(1) * width;
        let row = y * width;
        let down = (y + 1).min(height - 1) * width;
        for x in 0..width {
            out[row + x] = (temp[up + x] + temp[row + x] + temp[down + x]) / 3.0;
        }
    }
    out
}

/// Otsu threshold over a 0..255 image; returns the level (pixels > level = 255).
fn otsu_level(values: &[f32]) -> u8 {
    let mut histogram = [0u32; 256];
    for value in values {
        histogram[(*value).round().clamp(0.0, 255.0) as usize] += 1;
    }
    let total: f64 = values.len() as f64;
    let sum_all: f64 = histogram.iter().enumerate().map(|(v, c)| v as f64 * *c as f64).sum();
    let mut sum_b = 0.0;
    let mut weight_b = 0.0;
    let mut best_variance = -1.0;
    let mut threshold = 128u8;
    for (v, count) in histogram.iter().enumerate() {
        weight_b += *count as f64;
        if weight_b == 0.0 {
            continue;
        }
        let weight_f = total - weight_b;
        if weight_f <= 0.0 {
            break;
        }
        sum_b += v as f64 * *count as f64;
        let mean_b = sum_b / weight_b;
        let mean_f = (sum_all - sum_b) / weight_f;
        let variance = weight_b * weight_f * (mean_b - mean_f) * (mean_b - mean_f);
        if variance > best_variance {
            best_variance = variance;
            threshold = v as u8;
        }
    }
    threshold
}

fn to_gray_image(values: &[u8], width: u32, height: u32) -> Result<GrayImage, String> {
    let mut output = GrayImage::new(width, height);
    output
        .as_mut()
        .copy_from_slice(values);
    Ok(output)
}

/* ------------------------------------------------------------------ pages */

/// Page preprocessing: 2x upscale when the shorter side is below 1500 px,
/// grayscale, 2–98 % auto-contrast, light 3x3 denoise and Otsu threshold.
pub fn preprocess_page(data_url: &str) -> Result<String, String> {
    let source = decode_rgb(data_url)?;
    let (width, height) = source.dimensions();
    if width == 0 || height == 0 {
        return Err("the image has no pixels".into());
    }
    let scaled = if width.min(height) < PAGE_UPSCALE_THRESHOLD {
        resize(&source, width * 2, height * 2, FilterType::CatmullRom)
    } else {
        source
    };
    let (w, h) = scaled.dimensions();
    let (w_usize, h_usize) = (w as usize, h as usize);
    let count = w_usize * h_usize;
    let pixels = scaled.as_raw();
    let mut gray = Vec::with_capacity(count);
    for chunk in pixels.chunks_exact(3) {
        gray.push(luma(chunk[0], chunk[1], chunk[2]));
    }
    let lut = contrast_lut(&gray);
    for value in &mut gray {
        *value = lut[(*value).round().clamp(0.0, 255.0) as usize];
    }
    let blurred = box_blur_3x3(&gray, w_usize, h_usize);
    let threshold = otsu_level(&blurred);
    let binary: Vec<u8> = blurred
        .iter()
        .map(|value| if *value > threshold as f32 { 255 } else { 0 })
        .collect();
    let image = DynamicImage::ImageLuma8(to_gray_image(&binary, w, h)?);
    encode_data_url(&image)
}

/* ----------------------------------------------------------------- covers */

/// Builds the five OCR preprocessing variants for a cover. `region` is an
/// optional normalised crop [x, y, width, height] (0..1) from the book
/// detector; without it the whole image is used.
pub fn cover_variants(
    data_url: &str,
    region: Option<[f64; 4]>,
) -> Result<Vec<OcrVariantImage>, String> {
    let source = decode_rgb(data_url)?;
    let (width, height) = source.dimensions();
    if width == 0 || height == 0 {
        return Err("the image has no pixels".into());
    }
    let cropped = if let Some([rx, ry, rw, rh]) = region {
        let x = (rx.clamp(0.0, 1.0) * width as f64).floor() as u32;
        let y = (ry.clamp(0.0, 1.0) * height as f64).floor() as u32;
        let w = ((rw.clamp(0.0, 1.0) * width as f64).round() as u32).max(1).min(width - x);
        let h = ((rh.clamp(0.0, 1.0) * height as f64).round() as u32).max(1).min(height - y);
        image::imageops::crop_imm(&source, x, y, w, h).to_image()
    } else {
        source
    };
    let (cw, ch) = cropped.dimensions();
    let scale = (COVER_TARGET_SIDE / cw.max(ch) as f32).min(COVER_MAX_UPSCALE);
    let working = if (scale - 1.0).abs() < 0.02 {
        cropped
    } else {
        let nw = ((cw as f32 * scale).round() as u32).max(1);
        let nh = ((ch as f32 * scale).round() as u32).max(1);
        let filter = if scale > 1.0 { FilterType::CatmullRom } else { FilterType::Triangle };
        resize(&cropped, nw, nh, filter)
    };
    let (w, h) = working.dimensions();
    let (w_usize, h_usize) = (w as usize, h as usize);
    let count = w_usize * h_usize;
    let pixels = working.as_raw();
    let mut gray = Vec::with_capacity(count);
    let mut saturation_mask = vec![0u8; count];
    let mut red_mask = vec![0u8; count];
    for (index, chunk) in pixels.chunks_exact(3).enumerate() {
        let (r, g, b) = (chunk[0] as f32, chunk[1] as f32, chunk[2] as f32);
        let max = r.max(g).max(b);
        let min = r.min(g).min(b);
        let saturation = if max == 0.0 { 0.0 } else { (max - min) / max * 255.0 };
        let sat_mask = 255.0 - saturation;
        let redness = (r - (g + b) / 2.0).max(0.0);
        let inverse_red = 255.0 - redness;
        saturation_mask[index] = sat_mask.round().clamp(0.0, 255.0) as u8;
        red_mask[index] = (0.5 * inverse_red + 0.5 * sat_mask)
            .round()
            .clamp(0.0, 255.0) as u8;
        gray.push(luma(chunk[0], chunk[1], chunk[2]));
    }

    // Grayscale branch: auto-contrast -> denoise -> Otsu and adaptive threshold.
    let lut = contrast_lut(&gray);
    for value in &mut gray {
        *value = lut[(*value).round().clamp(0.0, 255.0) as usize];
    }
    let blurred = box_blur_3x3(&gray, w_usize, h_usize);
    let threshold = otsu_level(&blurred);
    let otsu: Vec<u8> = blurred
        .iter()
        .map(|value| if *value > threshold as f32 { 255 } else { 0 })
        .collect();

    // Gaussian-style adaptive threshold via an integral image (window 101, C 12).
    let stride = w_usize + 1;
    let mut integral = vec![0f64; (w_usize + 1) * (h_usize + 1)];
    for y in 0..h_usize {
        let mut row_sum = 0.0;
        let row = y * w_usize;
        let i_row = (y + 1) * stride;
        let i_prev = y * stride;
        for x in 0..w_usize {
            row_sum += blurred[row + x] as f64;
            integral[i_row + x + 1] = integral[i_prev + x + 1] + row_sum;
        }
    }
    let mut adaptive = vec![0u8; count];
    let half = 50usize;
    let bias = 12.0f64;
    for y in 0..h_usize {
        let y0 = y.saturating_sub(half);
        let y1 = (y + half).min(h_usize - 1);
        let row = y * w_usize;
        for x in 0..w_usize {
            let x0 = x.saturating_sub(half);
            let x1 = (x + half).min(w_usize - 1);
            let area = ((x1 - x0 + 1) * (y1 - y0 + 1)) as f64;
            let sum = integral[(y1 + 1) * stride + (x1 + 1)]
                - integral[y0 * stride + (x1 + 1)]
                - integral[(y1 + 1) * stride + x0]
                + integral[y0 * stride + x0];
            let mean = sum / area;
            adaptive[row + x] = if blurred[row + x] as f64 > mean - bias {
                255
            } else {
                0
            };
        }
    }

    let mut variants = Vec::with_capacity(5);
    variants.push(OcrVariantImage {
        name: "color".into(),
        data_url: encode_data_url(&DynamicImage::ImageRgb8(working))?,
    });
    for (name, values) in [
        ("saturation_mask", &saturation_mask),
        ("red_mask", &red_mask),
        ("gray_otsu", &otsu),
        ("gray_adaptive", &adaptive),
    ] {
        let image = DynamicImage::ImageLuma8(to_gray_image(values, w, h)?);
        variants.push(OcrVariantImage {
            name: name.into(),
            data_url: encode_data_url(&image)?,
        });
    }
    Ok(variants)
}

/* ------------------------------------------------------- French post rules */

fn apply_case(original: &str, replacement: &str) -> String {
    let letters: Vec<char> = original.chars().filter(|c| c.is_alphabetic()).collect();
    if letters.len() > 1
        && letters
            .iter()
            .all(|c| c.is_uppercase() && c.to_lowercase().next() != Some(*c))
    {
        return replacement.to_uppercase();
    }
    let mut chars = replacement.chars();
    match (original.chars().next(), chars.next()) {
        (Some(first), Some(replacement_first)) if first.is_uppercase() => {
            replacement_first.to_uppercase().chain(chars).collect()
        }
        _ => replacement.to_string(),
    }
}

fn fix_french_token(token: &str) -> String {
    // Keep leading/trailing punctuation ("pale.", "s'arreta;") outside the
    // word so it does not hide the word from the accent lexicon.
    let chars: Vec<char> = token.chars().collect();
    let Some(first) = chars.iter().position(|c| c.is_alphabetic()) else {
        return token.to_string();
    };
    let last = chars.iter().rposition(|c| c.is_alphabetic()).unwrap_or(first);
    let prefix: String = chars[..first].iter().collect();
    let suffix: String = chars[last + 1..].iter().collect();
    let core: String = chars[first..=last].iter().collect();
    format!("{prefix}{}{suffix}", fix_french_core(&core))
}

fn fix_french_core(value: &str) -> String {
    let mut value = value.to_string();
    // Common OCR digit/symbol confusions inside words ("RAC0NTÉ").
    if value
        .chars()
        .any(|c| c.is_ascii_digit() || matches!(c, '|' | '_' | '~'))
    {
        let letters = value.chars().filter(|c| c.is_alphabetic()).count();
        if letters >= 2 {
            let fixed: String = value
                .chars()
                .map(|c| match c {
                    '0' => 'O',
                    '1' => 'I',
                    '5' => 'S',
                    '8' => 'B',
                    '|' | '_' | '~' => '\0',
                    other => other,
                })
                .filter(|c| *c != '\0')
                .collect();
            if fixed.chars().count() >= 2
                && fixed
                    .chars()
                    .all(|c| c.is_alphabetic() || matches!(c, '\'' | '-'))
            {
                value = fixed;
            }
        }
    }
    // Elided forms ("l'ecole", "s'arreta", "qu'il"): restore the tail only.
    if let Some((prefix, rest)) = value.split_once('\'') {
        let prefix_lower = prefix.to_lowercase();
        if matches!(
            prefix_lower.as_str(),
            "l" | "d" | "j" | "n" | "s" | "c" | "m" | "t" | "qu" | "jusqu" | "lorsqu" | "puisqu"
        ) && !rest.is_empty()
            && rest.chars().all(|c| c.is_alphabetic())
        {
            let fixed_rest = fix_french_core(rest);
            return format!("{prefix}'{fixed_rest}");
        }
    }
    let lower = value.to_lowercase();
    if lower.chars().any(|c| matches!(c, 'é' | 'è' | 'ê' | 'ë' | 'à' | 'â' | 'ä' | 'î' | 'ï' | 'ô' | 'ö' | 'ù' | 'û' | 'ü' | 'ç' | 'œ')) {
        return value;
    }
    if common_unaccented().contains(lower.as_str()) {
        return value;
    }
    if let Some(accented) = diacritics().get(lower.as_str()) {
        return apply_case(&value, accented);
    }
    value
}

fn french_fix_line(text: &str) -> String {
    static ELISION: OnceLock<Regex> = OnceLock::new();
    static STANDALONE_A: OnceLock<Regex> = OnceLock::new();
    static A_BEFORE_INFINITIVE: OnceLock<Regex> = OnceLock::new();
    let elision = ELISION.get_or_init(|| {
        Regex::new(r"(?i)\b([ldsjcmnt])\s+([aeiouyhéèêàâîôûç]\w*)").expect("elision regex")
    });
    let standalone_a = STANDALONE_A.get_or_init(|| {
        Regex::new(r"(?i)\b(a)\s+(ma|mon|mes|ton|ta|tes|son|sa|ses|le|la|les|un|une|des|du|au|aux|ce|cet|cette|ces|qui|quoi|que|pas|plus|moins|travers|partir|propos|fait|bien|nouveau|peine|côté|cote|tout|tous)\b").expect("standalone a regex")
    });
    let a_infinitive = A_BEFORE_INFINITIVE.get_or_init(|| {
        Regex::new(r"(?i)\b(a)\s+(connaître|connaitre|interroger|être|avoir|faire|dire|voir|partir|travers|propos|savoir|vivre|aimer|lire|écrire|ecrire|comprendre|découvrir|decouvrir|raconter|trouver|donner|prendre|venir|aller|passer|rester|penser|parler|finir|choisir|chercher|porter|montrer|expliquer|défendre|defendre|protéger|proteger|changer|créer|creer|publier|relire)\b").expect("a infinitive regex")
    });
    let uppercase_a = |matched: &str| -> &'static str {
        if matched.chars().next().map(|c| c.is_uppercase()).unwrap_or(false) {
            "À"
        } else {
            "à"
        }
    };
    let mut out = text.to_string();
    // Elision: "L ESCLAVAGE" -> "L'ESCLAVAGE".
    out = elision
        .replace_all(&out, |caps: &regex::Captures| format!("{}'{}", &caps[1], &caps[2]))
        .into_owned();
    // Standalone "A" before possessives / function words -> "À".
    out = standalone_a
        .replace_all(&out, |caps: &regex::Captures| {
            format!("{} {}", uppercase_a(&caps[1]), &caps[2])
        })
        .into_owned();
    // Lowercase "a" before an infinitive -> "à".
    out = a_infinitive
        .replace_all(&out, |caps: &regex::Captures| {
            format!("{} {}", uppercase_a(&caps[1]), &caps[2])
        })
        .into_owned();
    let tokens: Vec<String> = out
        .split_whitespace()
        .flat_map(|token| {
            let fixed = fix_french_token(token);
            let lower = fixed.to_lowercase();
            // Tesseract sometimes merges "à" with the following infinitive.
            let mut chars = lower.chars();
            if let (Some(first), Some(rest)) = (chars.next(), Some(chars.as_str())) {
                if first == 'à' && rest.chars().count() >= 4 && rest.chars().all(|c| c.is_alphabetic()) {
                    let original_rest: String = fixed.chars().skip(1).collect();
                    return vec!["à".to_string(), fix_french_token(&original_rest)];
                }
            }
            vec![fixed]
        })
        .collect();
    tokens.join(" ")
}

fn strip_edge_nonletters(text: &str) -> String {
    let mut tokens: Vec<&str> = text.split_whitespace().collect();
    while let Some(first) = tokens.first() {
        if first.chars().any(|c| c.is_alphabetic()) {
            break;
        }
        tokens.remove(0);
    }
    while let Some(last) = tokens.last() {
        if last.chars().any(|c| c.is_alphabetic()) {
            break;
        }
        tokens.pop();
    }
    tokens.join(" ")
}

/* ---------------------------------------------------------- post-process */

fn normalize_nfc(text: &str) -> String {
    text.nfc().collect()
}

/// Page text post-processing: Unicode NFC and whitespace cleanup always;
/// French diacritic/elision restoration when the book language is French.
pub fn postprocess_page_text(text: &str, source_lang: &str) -> String {
    let normalized = normalize_nfc(text).replace("\r\n", "\n").replace('\r', "\n");
    let french = source_lang.split(['-', '_']).next().unwrap_or(source_lang).eq_ignore_ascii_case("fr");
    normalized
        .split("\n\n")
        .map(|block| {
            block
                .lines()
                .map(|line| {
                    let spaced = line.split_whitespace().collect::<Vec<_>>().join(" ");
                    if french {
                        french_fix_line(&spaced)
                    } else {
                        spaced
                    }
                })
                .filter(|line| !line.is_empty())
                .collect::<Vec<_>>()
                .join("\n")
        })
        .filter(|block| !block.is_empty())
        .collect::<Vec<_>>()
        .join("\n\n")
        .trim()
        .to_string()
}

/// Cover line post-processing: NFC, edge symbol cleanup, French repairs and
/// coordinated infinitives. Returns one entry per input line; `None` means
/// the line was only OCR garbage and should be dropped.
pub fn postprocess_cover_lines(lines: Vec<String>, source_lang: &str) -> Vec<Option<String>> {
    let french = source_lang.split(['-', '_']).next().unwrap_or(source_lang).eq_ignore_ascii_case("fr");
    let mut output: Vec<Option<String>> = Vec::with_capacity(lines.len());
    for line in lines {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            output.push(None);
            continue;
        }
        let spaced = normalize_nfc(trimmed)
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ");
        let stripped = strip_edge_nonletters(&spaced);
        let fixed = if french {
            french_fix_line(&stripped)
        } else {
            stripped
        };
        let fixed = strip_edge_nonletters(&fixed);
        if fixed.is_empty() {
            output.push(None);
            continue;
        }
        output.push(Some(fixed));
    }
    // Coordinated infinitives across consecutive lines:
    // "à connaître et" + "interroger" -> "à connaître et à interroger".
    if french {
        let mut last_some: Option<usize> = None;
        for index in 0..output.len() {
            let current = match &output[index] {
                Some(text) => text.clone(),
                None => continue,
            };
            let lower = current.to_lowercase();
            let looks_infinitive = (lower.ends_with("er") || lower.ends_with("ir") || lower.ends_with("re"))
                && lower.chars().all(|c| c.is_alphabetic())
                && !lower.starts_with("à ")
                && !lower.starts_with("de ")
                && !lower.starts_with("pour ");
            if let Some(prev_index) = last_some {
                if looks_infinitive {
                    if let Some(prev) = &output[prev_index] {
                        let prev_lower = prev.to_lowercase();
                        if prev_lower.starts_with("à ") && prev_lower.ends_with(" et") {
                            output[index] = Some(format!("à {current}"));
                        }
                    }
                }
            }
            last_some = Some(index);
        }
    }
    output
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn french_page_post_processing_restores_diacritics_and_elisions() {
        let fixed = postprocess_page_text(
            "La montagne se reveillait sous un ciel encore pale.\n\nLe guide s'arreta; a connaitre et a interroger l'ecole.",
            "fr",
        );
        assert!(fixed.contains("réveillait"), "{fixed}");
        assert!(fixed.contains("arrêta"), "{fixed}");
        assert!(fixed.contains("à connaître"), "{fixed}");
        assert!(fixed.contains("à interroger"), "{fixed}");
        assert!(fixed.contains("l'école"), "{fixed}");
        let folded = postprocess_page_text("L histoire est longue.\n\nA MA FILLE", "fr");
        assert!(folded.contains("L'histoire"), "{folded}");
        assert!(folded.contains("À MA FILLE"), "{folded}");
    }

    #[test]
    fn non_french_pages_only_get_nfc_and_whitespace_cleanup() {
        let text = postprocess_page_text("  L histoire   est longue.  \n\n\n  A connaitre. ", "en");
        assert_eq!(text, "L histoire est longue.\n\nA connaitre.");
    }

    #[test]
    fn cover_lines_drop_symbol_garbage_and_fix_french() {
        let lines: Vec<String> = vec![
            "L'ESCLAVAGE".into(),
            "RACONTE".into(),
            "À MA FILLE".into(),
            "a connaitre et".into(),
            "interroger".into(),
            "‘4".into(),
            "Une histoire “".into(),
        ];
        let processed = postprocess_cover_lines(lines, "fr");
        assert_eq!(processed[0].as_deref(), Some("L'ESCLAVAGE"));
        assert_eq!(processed[1].as_deref(), Some("RACONTE"));
        assert_eq!(processed[3].as_deref(), Some("à connaître et"));
        assert_eq!(processed[4].as_deref(), Some("à interroger"));
        assert_eq!(processed[5], None);
        assert_eq!(processed[6].as_deref(), Some("Une histoire"));
    }

    #[test]
    fn jpeg_exif_orientation_is_applied_before_ocr() {
        // 16x32 JPEG with EXIF orientation 6 (rotate 90° clockwise).
        let mut jpeg = Vec::new();
        let img = RgbImage::from_pixel(16, 32, image::Rgb([200, 180, 160]));
        image::codecs::jpeg::JpegEncoder::new(&mut jpeg)
            .encode_image(&DynamicImage::ImageRgb8(img))
            .unwrap();
        let payload: [u8; 32] = [
            b'E', b'x', b'i', b'f', 0, 0, b'I', b'I', 42, 0, 8, 0, 0, 0, 1, 0,
            0x12, 0x01, 3, 0, 1, 0, 0, 0, 6, 0, 0, 0, 0, 0, 0, 0,
        ];
        let mut oriented = Vec::with_capacity(jpeg.len() + payload.len() + 4);
        oriented.extend_from_slice(&jpeg[..2]); // SOI
        oriented.extend_from_slice(&[0xFF, 0xE1]); // APP1
        oriented.extend_from_slice(&((payload.len() + 2) as u16).to_be_bytes());
        oriented.extend_from_slice(&payload);
        oriented.extend_from_slice(&jpeg[2..]);
        let data_url = format!("data:image/jpeg;base64,{}", BASE64.encode(&oriented));
        let decoded = decode_rgb(&data_url).expect("EXIF-oriented JPEG should decode");
        assert_eq!((decoded.width(), decoded.height()), (32, 16));
        let _ = &mut jpeg;
    }

    #[test]
    fn native_page_ocr_reads_french_page_with_accents() {
        let dir = std::env::temp_dir().join(format!("brt-ocr-page-{}-{}", std::process::id(), std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos()));
        std::fs::create_dir_all(&dir).unwrap();
        let bytes = include_bytes!("../tests/fixtures/ocr-page.png");
        let data_url = format!("data:image/png;base64,{}", BASE64.encode(bytes));
        let result = ocr_page(&dir, &data_url, "fr").expect("native page OCR");
        assert!(result.text.contains("montagne"), "{}", result.text);
        assert!(result.text.contains("réveillait"), "{}", result.text);
        assert!(result.text.contains("pâle"), "{}", result.text);
        assert!(result.confidence > 60.0, "confidence {}", result.confidence);
        assert_eq!(result.psm, 3);
        std::fs::remove_dir_all(dir).ok();
    }

    #[test]
    #[ignore = "needs OCR_COVER_PATH pointing at a cover photo"]
    fn native_cover_ocr_probe() {
        let path = std::env::var("OCR_COVER_PATH").expect("OCR_COVER_PATH");
        let bytes = std::fs::read(&path).unwrap();
        let mime = if path.to_lowercase().ends_with(".png") { "image/png" } else { "image/jpeg" };
        let data_url = format!("data:{mime};base64,{}", BASE64.encode(bytes));
        let dir = std::env::temp_dir().join(format!("brt-ocr-cover-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let started = std::time::Instant::now();
        let result = ocr_cover(&dir, &data_url, "fr").expect("native cover OCR");
        eprintln!("cover OCR in {} ms: variant={} psm={} title={:?} subtitle={:?}\n{}", started.elapsed().as_millis(), result.variant, result.psm, result.title, result.subtitle, result.text);
        assert!(!result.title.is_empty());
        std::fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn page_preprocessing_upscales_small_pages_and_thresholds() {
        let bytes = include_bytes!("../tests/fixtures/ocr-page.png");
        let data_url = format!("data:image/png;base64,{}", BASE64.encode(bytes));
        let result = preprocess_page(&data_url).expect("page preprocessing");
        assert!(result.starts_with("data:image/png;base64,"));
        let decoded = BASE64
            .decode(result.split_once("base64,").unwrap().1)
            .unwrap();
        let image = image::load_from_memory(&decoded).unwrap().to_luma8();
        let source = image::load_from_memory(bytes).unwrap();
        let (dw, dh) = image.dimensions();
        if source.width().min(source.height()) < PAGE_UPSCALE_THRESHOLD {
            assert_eq!((dw, dh), (source.width() * 2, source.height() * 2));
        }
        let distinct: HashSet<u8> = image.as_raw().iter().copied().collect();
        assert!(distinct.len() <= 2, "Otsu output should be binary: {distinct:?}");
    }

    #[test]
    fn cover_variants_build_five_images_with_expected_size() {
        let bytes = include_bytes!("../tests/fixtures/ocr-page.png");
        let data_url = format!("data:image/png;base64,{}", BASE64.encode(bytes));
        let variants = cover_variants(&data_url, Some([0.1, 0.1, 0.8, 0.8])).expect("cover variants");
        let names: Vec<&str> = variants.iter().map(|v| v.name.as_str()).collect();
        assert_eq!(
            names,
            vec!["color", "saturation_mask", "red_mask", "gray_otsu", "gray_adaptive"]
        );
        let first = BASE64
            .decode(variants[0].data_url.split_once("base64,").unwrap().1)
            .unwrap();
        let image = image::load_from_memory(&first).unwrap();
        assert!(image.width().max(image.height()) <= COVER_TARGET_SIDE as u32 + 2);
        assert!(image.width().max(image.height()) >= 1000);
    }
}

/* ==========================================================================
 * Native Tesseract OCR (tesseract-rs bundles Tesseract 5 + Leptonica)
 * ========================================================================== */

use std::path::{Path, PathBuf};
use std::sync::Mutex;
use tesseract_rs::{TessPageSegMode, TesseractAPI};

static FRA_TRAINEDDATA: &[u8] = include_bytes!("../resources/ocr/tessdata/fra.traineddata");
static ENG_TRAINEDDATA: &[u8] = include_bytes!("../resources/ocr/tessdata/eng.traineddata");
static ENGINE: OnceLock<Mutex<Option<TesseractAPI>>> = OnceLock::new();

#[derive(Debug, Clone, serde::Serialize)]
pub struct OcrLine {
    pub text: String,
    pub confidence: f64,
    pub bbox: [i32; 4],
}

#[derive(Debug, Clone, serde::Serialize)]
pub struct PageOcrResult {
    pub text: String,
    pub confidence: f64,
    pub psm: u8,
}

#[derive(Debug, Clone, serde::Serialize)]
pub struct CoverOcrResult {
    pub title: String,
    pub subtitle: String,
    pub text: String,
    pub lines: Vec<OcrLine>,
    pub variant: String,
    pub psm: u8,
    pub confidence: f64,
    pub roi: String,
}

/// Writes the bundled accent-aware French + English Tesseract models into the
/// app's data directory once and returns the tessdata folder.
fn ensure_tessdata(data_dir: &Path) -> Result<PathBuf, String> {
    let dir = data_dir.join("tessdata");
    std::fs::create_dir_all(&dir).map_err(|e| format!("could not create tessdata folder: {e}"))?;
    for (name, bytes) in [("fra.traineddata", FRA_TRAINEDDATA), ("eng.traineddata", ENG_TRAINEDDATA)] {
        let path = dir.join(name);
        let existing = std::fs::metadata(&path).map(|m| m.len()).unwrap_or(0);
        if existing != bytes.len() as u64 {
            std::fs::write(&path, bytes).map_err(|e| format!("could not write {name}: {e}"))?;
        }
    }
    Ok(dir)
}

fn engine(data_dir: &Path) -> Result<&'static Mutex<Option<TesseractAPI>>, String> {
    let slot = ENGINE.get_or_init(|| Mutex::new(None));
    let mut guard = slot.lock().unwrap_or_else(|p| p.into_inner());
    if guard.is_none() {
        let tessdata = ensure_tessdata(data_dir)?;
        let api = TesseractAPI::new();
        api.init(&tessdata, "fra+eng")
            .map_err(|e| format!("could not initialise Tesseract with fra+eng: {e}"))?;
        let _ = api.set_source_resolution(300);
        let _ = api.set_variable("user_defined_dpi", "300");
        let _ = api.set_variable("preserve_interword_spaces", "0");
        *guard = Some(api);
    }
    drop(guard);
    Ok(slot)
}

fn tesseract_lines(
    data_dir: &Path,
    image: &DynamicImage,
    psm: TessPageSegMode,
) -> Result<(Vec<OcrLine>, f64), String> {
    let slot = engine(data_dir)?;
    let mut guard = slot.lock().unwrap_or_else(|p| p.into_inner());
    let api = guard.as_ref().ok_or_else(|| "Tesseract engine is not initialised".to_string())?;
    let rgba = image.to_rgba8();
    let (width, height) = rgba.dimensions();
    if width == 0 || height == 0 {
        return Err("the image has no pixels".into());
    }
    api.set_page_seg_mode(psm).map_err(|e| format!("Tesseract PSM failed: {e}"))?;
    api.set_image(
        rgba.as_raw(),
        width as i32,
        height as i32,
        4,
        (width * 4) as i32,
    )
    .map_err(|e| format!("Tesseract could not load the image: {e}"))?;
    api.recognize().map_err(|e| format!("Tesseract recognition failed: {e}"))?;
    let tsv = api.get_tsv_text(0).map_err(|e| format!("Tesseract TSV output failed: {e}"))?;
    let mean_conf = api.mean_text_conf().unwrap_or(-1);
    drop(guard);
    Ok(parse_tsv_lines(&tsv, mean_conf))
}

fn parse_tsv_lines(tsv: &str, mean_conf: i32) -> (Vec<OcrLine>, f64) {
    use std::collections::BTreeMap;
    struct Acc {
        words: Vec<String>,
        confl: Vec<f64>,
        bbox: [i32; 4],
    }
    let mut lines: BTreeMap<(i32, i32, i32), Acc> = BTreeMap::new();
    let mut word_confs: Vec<f64> = Vec::new();
    for row in tsv.lines().skip(1) {
        let cols: Vec<&str> = row.splitn(12, '\t').collect();
        if cols.len() < 12 {
            continue;
        }
        let level: i32 = match cols[0].parse() {
            Ok(v) => v,
            Err(_) => continue,
        };
        if level != 5 {
            continue;
        }
        let text = cols[11].trim();
        if text.is_empty() {
            continue;
        }
        let block: i32 = cols[2].parse().unwrap_or(0);
        let par: i32 = cols[3].parse().unwrap_or(0);
        let line: i32 = cols[4].parse().unwrap_or(0);
        let left: i32 = cols[6].parse().unwrap_or(0);
        let top: i32 = cols[7].parse().unwrap_or(0);
        let width: i32 = cols[8].parse().unwrap_or(0);
        let height: i32 = cols[9].parse().unwrap_or(0);
        let conf: f64 = cols[10].parse().unwrap_or(0.0);
        word_confs.push(conf);
        let entry = lines.entry((block, par, line)).or_insert(Acc {
            words: Vec::new(),
            confl: Vec::new(),
            bbox: [i32::MAX, i32::MAX, i32::MIN, i32::MIN],
        });
        entry.words.push(text.to_string());
        entry.confl.push(conf);
        entry.bbox[0] = entry.bbox[0].min(left);
        entry.bbox[1] = entry.bbox[1].min(top);
        entry.bbox[2] = entry.bbox[2].max(left + width);
        entry.bbox[3] = entry.bbox[3].max(top + height);
    }
    let out: Vec<OcrLine> = lines
        .into_values()
        .map(|acc| OcrLine {
            text: acc.words.join(" "),
            confidence: (acc.confl.iter().sum::<f64>() / acc.confl.len().max(1) as f64 * 10.0).round() / 10.0,
            bbox: acc.bbox,
        })
        .collect();
    let confidence = if mean_conf >= 0 {
        mean_conf as f64
    } else if word_confs.is_empty() {
        0.0
    } else {
        word_confs.iter().sum::<f64>() / word_confs.len() as f64
    };
    (out, confidence)
}

/* ---------------------------------------------------------- page pipeline */

/// Up to `max_side`, returns the decoded + preprocessed page. 2x upscale is
/// applied inside `preprocess_page_image` when the shorter side is < 1500 px.
fn preprocess_page_image(data_url: &str) -> Result<GrayImage, String> {
    let source = decode_rgb(data_url)?;
    let (width, height) = source.dimensions();
    if width == 0 || height == 0 {
        return Err("the image has no pixels".into());
    }
    let scaled = if width.min(height) < PAGE_UPSCALE_THRESHOLD {
        resize(&source, width * 2, height * 2, FilterType::CatmullRom)
    } else {
        source
    };
    let (w, h) = scaled.dimensions();
    let (w_usize, h_usize) = (w as usize, h as usize);
    let pixels = scaled.as_raw();
    let mut gray = Vec::with_capacity(w_usize * h_usize);
    for chunk in pixels.chunks_exact(3) {
        gray.push(luma(chunk[0], chunk[1], chunk[2]));
    }
    let lut = contrast_lut(&gray);
    for value in &mut gray {
        *value = lut[(*value).round().clamp(0.0, 255.0) as usize];
    }
    let blurred = box_blur_3x3(&gray, w_usize, h_usize);
    let threshold = otsu_level(&blurred);
    let binary: Vec<u8> = blurred
        .iter()
        .map(|value| if *value > threshold as f32 { 255 } else { 0 })
        .collect();
    to_gray_image(&binary, w, h)
}

fn group_page_paragraphs(lines: &[OcrLine]) -> Vec<(String, i32, i32)> {
    // TSV lines are already grouped block/paragraph/line in order; rebuild
    // paragraphs by splitting when the vertical gap is unusually large vs the
    // previous line height (a blank-line paragraph break).
    let mut paragraphs: Vec<(String, i32, i32)> = Vec::new();
    let mut current: Vec<&OcrLine> = Vec::new();
    let mut last_bottom: Option<i32> = None;
    let mut last_height: i32 = 0;
    let flush = |current: &mut Vec<&OcrLine>, paragraphs: &mut Vec<(String, i32, i32)>| {
        if current.is_empty() {
            return;
        }
        let text = current.iter().map(|l| l.text.as_str()).collect::<Vec<_>>().join(" ");
        let top = current.iter().map(|l| l.bbox[1]).min().unwrap_or(0);
        let left = current.iter().map(|l| l.bbox[0]).min().unwrap_or(0);
        paragraphs.push((text, top, left));
        current.clear();
    };
    for line in lines {
        if let Some(bottom) = last_bottom {
            let height = (line.bbox[3] - line.bbox[1]).max(1);
            let gap = line.bbox[1] - bottom;
            if gap > (last_height.max(height) as f32 * 0.9).max(18.0) as i32 {
                flush(&mut current, &mut paragraphs);
            }
        }
        current.push(line);
        last_bottom = Some(line.bbox[3]);
        last_height = (line.bbox[3] - line.bbox[1]).max(1);
    }
    flush(&mut current, &mut paragraphs);
    // Reading order: top to bottom, then left to right.
    paragraphs.sort_by(|a, b| {
        if (a.1 - b.1).abs() > 24 {
            a.1.cmp(&b.1)
        } else {
            a.2.cmp(&b.2)
        }
    });
    paragraphs
}

/// Full native page OCR: Rust preprocessing -> Tesseract PSM 3 (retry PSM 4
/// when confidence < 60, keep higher) -> Rust NFC/French post-processing.
pub fn ocr_page(data_dir: &Path, data_url: &str, source_lang: &str) -> Result<PageOcrResult, String> {
    let page = preprocess_page_image(data_url)?;
    let image = DynamicImage::ImageLuma8(page);
    let run = |psm: TessPageSegMode| -> Result<(String, f64, u8), String> {
        let (lines, confidence) = tesseract_lines(data_dir, &image, psm)?;
        let paragraphs = group_page_paragraphs(&lines);
        let raw = if paragraphs.is_empty() {
            String::new()
        } else {
            paragraphs
                .into_iter()
                .map(|(text, _, _)| text)
                .collect::<Vec<_>>()
                .join("\n\n")
        };
        let text = postprocess_page_text(&raw, source_lang);
        Ok((text, confidence, psm as u8))
    };
    let first = run(TessPageSegMode::PSM_AUTO)?;
    let mut best = first;
    if best.1 < 60.0 {
        let second = run(TessPageSegMode::PSM_SINGLE_COLUMN)?;
        if second.1 > best.1 {
            best = second;
        }
    }
    Ok(PageOcrResult {
        text: best.0,
        confidence: (best.1 * 10.0).round() / 10.0,
        psm: best.2,
    })
}

pub fn ocr_page_from_text(raw_text: &str, source_lang: &str) -> PageOcrResult {
    PageOcrResult {
        text: postprocess_page_text(raw_text, source_lang),
        confidence: 100.0,
        psm: 0,
    }
}

/* --------------------------------------------------------- cover pipeline */

fn cover_variant_images(
    data_url: &str,
    region: Option<[f64; 4]>,
) -> Result<Vec<(String, DynamicImage)>, String> {
    let source = decode_rgb(data_url)?;
    let (width, height) = source.dimensions();
    if width == 0 || height == 0 {
        return Err("the image has no pixels".into());
    }
    let cropped = if let Some([rx, ry, rw, rh]) = region {
        let x = (rx.clamp(0.0, 1.0) * width as f64).floor() as u32;
        let y = (ry.clamp(0.0, 1.0) * height as f64).floor() as u32;
        let w = ((rw.clamp(0.0, 1.0) * width as f64).round() as u32).max(1).min(width - x);
        let h = ((rh.clamp(0.0, 1.0) * height as f64).round() as u32).max(1).min(height - y);
        image::imageops::crop_imm(&source, x, y, w, h).to_image()
    } else {
        source
    };
    let (cw, ch) = cropped.dimensions();
    let scale = (COVER_TARGET_SIDE / cw.max(ch) as f32).min(COVER_MAX_UPSCALE);
    let working = if (scale - 1.0).abs() < 0.02 {
        cropped
    } else {
        let nw = ((cw as f32 * scale).round() as u32).max(1);
        let nh = ((ch as f32 * scale).round() as u32).max(1);
        let filter = if scale > 1.0 { FilterType::CatmullRom } else { FilterType::Triangle };
        resize(&cropped, nw, nh, filter)
    };
    let (w, h) = working.dimensions();
    let (w_usize, h_usize) = (w as usize, h as usize);
    let count = w_usize * h_usize;
    let pixels = working.as_raw();
    let mut gray = Vec::with_capacity(count);
    let mut saturation_mask = vec![0u8; count];
    let mut red_mask = vec![0u8; count];
    for (index, chunk) in pixels.chunks_exact(3).enumerate() {
        let (r, g, b) = (chunk[0] as f32, chunk[1] as f32, chunk[2] as f32);
        let max = r.max(g).max(b);
        let min = r.min(g).min(b);
        let saturation = if max == 0.0 { 0.0 } else { (max - min) / max * 255.0 };
        let sat_mask = 255.0 - saturation;
        let redness = (r - (g + b) / 2.0).max(0.0);
        let inverse_red = 255.0 - redness;
        saturation_mask[index] = sat_mask.round().clamp(0.0, 255.0) as u8;
        red_mask[index] = (0.5 * inverse_red + 0.5 * sat_mask)
            .round()
            .clamp(0.0, 255.0) as u8;
        gray.push(luma(chunk[0], chunk[1], chunk[2]));
    }
    let lut = contrast_lut(&gray);
    for value in &mut gray {
        *value = lut[(*value).round().clamp(0.0, 255.0) as usize];
    }
    let blurred = box_blur_3x3(&gray, w_usize, h_usize);
    let threshold = otsu_level(&blurred);
    let otsu: Vec<u8> = blurred
        .iter()
        .map(|value| if *value > threshold as f32 { 255 } else { 0 })
        .collect();
    let stride = w_usize + 1;
    let mut integral = vec![0f64; (w_usize + 1) * (h_usize + 1)];
    for y in 0..h_usize {
        let mut row_sum = 0.0;
        let row = y * w_usize;
        let i_row = (y + 1) * stride;
        let i_prev = y * stride;
        for x in 0..w_usize {
            row_sum += blurred[row + x] as f64;
            integral[i_row + x + 1] = integral[i_prev + x + 1] + row_sum;
        }
    }
    let mut adaptive = vec![0u8; count];
    let half = 50usize;
    let bias = 12.0f64;
    for y in 0..h_usize {
        let y0 = y.saturating_sub(half);
        let y1 = (y + half).min(h_usize - 1);
        let row = y * w_usize;
        for x in 0..w_usize {
            let x0 = x.saturating_sub(half);
            let x1 = (x + half).min(w_usize - 1);
            let area = ((x1 - x0 + 1) * (y1 - y0 + 1)) as f64;
            let sum = integral[(y1 + 1) * stride + (x1 + 1)]
                - integral[y0 * stride + (x1 + 1)]
                - integral[(y1 + 1) * stride + x0]
                + integral[y0 * stride + x0];
            let mean = sum / area;
            adaptive[row + x] = if blurred[row + x] as f64 > mean - bias { 255 } else { 0 };
        }
    }
    let mut variants = Vec::with_capacity(5);
    variants.push(("color".to_string(), DynamicImage::ImageRgb8(working)));
    for (name, values) in [
        ("saturation_mask", &saturation_mask),
        ("red_mask", &red_mask),
        ("gray_otsu", &otsu),
        ("gray_adaptive", &adaptive),
    ] {
        variants.push((
            name.to_string(),
            DynamicImage::ImageLuma8(to_gray_image(values, w, h)?),
        ));
    }
    Ok(variants)
}

const COVER_SHORT_WORDS: &[&str] = &[
    "a", "à", "au", "aux", "ce", "ces", "de", "des", "du", "en", "et", "il", "je", "la", "le",
    "les", "ma", "me", "mes", "mon", "ne", "ni", "on", "or", "ou", "où", "par", "pas", "sa", "se",
    "ses", "si", "son", "sur", "ta", "te", "tes", "tu", "un", "une", "vos", "ton", "est", "sont",
    "ont", "été", "être", "qui", "que", "quoi", "dont", "car", "mais", "donc", "plus", "moins",
    "très", "page", "lui", "leur", "nous", "vous", "tous", "tout", "toute", "toutes", "c'est",
    "l'on", "d'un", "d'une", "l'un", "l'une", "À", "MA", "FILLE", "UNE", "HISTOIRE", "ET",
];

fn cover_token_plausible(token: &str) -> bool {
    let clean: String = token.trim_matches(|c: char| !c.is_alphabetic()).to_lowercase();
    if clean.is_empty() {
        return false;
    }
    if COVER_SHORT_WORDS.contains(&clean.as_str()) {
        return true;
    }
    if COVER_SHORT_WORDS.contains(&clean.replace('’', "'").as_str()) {
        return true;
    }
    let chars: Vec<char> = clean.chars().collect();
    if chars.len() < 3 {
        return false;
    }
    let vowels = "aeiouyàâäéèêëîïôöùûüœ";
    let consonants = "bcdfghjklmnpqrstvwxzç";
    let has_vowel = clean.chars().any(|c| vowels.contains(c));
    let has_consonant = clean.chars().any(|c| consonants.contains(c));
    let mut run = 0usize;
    let mut max_run = 0usize;
    for c in clean.chars() {
        if consonants.contains(c) {
            run += 1;
            max_run = max_run.max(run);
        } else {
            run = 0;
        }
    }
    has_vowel && has_consonant && max_run < 5
}

fn cover_line_quality(text: &str) -> f64 {
    if text.is_empty() {
        return 0.0;
    }
    let letters = text.chars().filter(|c| c.is_alphabetic()).count();
    let ratio = letters as f64 / text.chars().count().max(1) as f64;
    let tokens: Vec<&str> = text.split_whitespace().collect();
    if tokens.is_empty() {
        return 0.0;
    }
    let plausible = tokens.iter().filter(|t| cover_token_plausible(t)).count() as f64 / tokens.len() as f64;
    let tiny = tokens
        .iter()
        .filter(|token| {
            let clean = token.trim_matches(|c: char| !c.is_alphabetic()).to_lowercase();
            if COVER_SHORT_WORDS.contains(&clean.as_str()) || COVER_SHORT_WORDS.contains(&clean.replace('’', "'").as_str()) {
                return false;
            }
            clean.chars().count() <= 1
        })
        .count() as f64
        / tokens.len() as f64;
    ratio * (0.35 + 0.65 * plausible) * (1.0 - 0.4 * tiny)
}

fn cover_line_meaningful(line: &OcrLine) -> bool {
    let letters = line.text.chars().filter(|c| c.is_alphabetic()).count();
    letters >= 2 && line.confidence >= 35.0 && letters as f64 / line.text.chars().count().max(1) as f64 >= 0.55
}

fn score_cover_candidate(lines: &[OcrLine]) -> f64 {
    if lines.is_empty() {
        return 0.0;
    }
    let good: Vec<&OcrLine> = lines
        .iter()
        .filter(|l| cover_line_meaningful(l) && cover_line_quality(&l.text) >= 0.7)
        .collect();
    let junk = lines.len() - good.len();
    if good.is_empty() {
        return 0.0;
    }
    let mean = good.iter().map(|l| l.confidence).sum::<f64>() / good.len() as f64;
    let weighted = good.iter().map(|l| l.confidence * cover_line_quality(&l.text)).sum::<f64>()
        / good.len() as f64;
    let letters: usize = good.iter().map(|l| l.text.chars().filter(|c| c.is_alphabetic()).count()).sum();
    0.66 * weighted + 0.34 * mean + (letters as f64 * 0.5).min(45.0) - 12.0 * junk as f64
}

/// Cover title/subtitle parser (port of the TypeScript `parseCoverText`).
pub fn parse_cover_text(text: &str) -> (String, String) {
    let lines: Vec<String> = text
        .replace('\r', "")
        .split('\n')
        .map(|line| line.split_whitespace().collect::<Vec<_>>().join(" "))
        .filter(|line| !line.is_empty())
        .collect();
    if lines.is_empty() {
        return (String::new(), String::new());
    }
    let is_upper = |line: &str| -> bool {
        let letters: Vec<char> = line.chars().filter(|c| c.is_alphabetic()).collect();
        if letters.len() < 2 {
            return false;
        }
        let upper = letters
            .iter()
            .filter(|c| c.is_uppercase() && c.to_lowercase().next() != Some(**c))
            .count();
        upper as f64 / letters.len() as f64 >= 0.8
    };
    let counts = |part: &str| -> (usize, usize) {
        (part.split_whitespace().count(), part.chars().filter(|c| c.is_alphabetic()).count())
    };
    let mut runs: Vec<(usize, usize)> = Vec::new();
    let mut start: Option<usize> = None;
    for index in 0..=lines.len() {
        let upper = index < lines.len() && is_upper(&lines[index]);
        if upper && start.is_none() {
            start = Some(index);
        }
        if !upper {
            if let Some(s) = start {
                runs.push((s, index - 1));
                start = None;
            }
        }
    }
    let mut candidates: Vec<(usize, usize, String, usize)> = runs
        .into_iter()
        .filter_map(|(s, e)| {
            let joined = lines[s..=e].join(" ");
            let (words, letters) = counts(&joined);
            if letters >= 5 && words >= 2 {
                Some((s, e, joined, letters))
            } else {
                None
            }
        })
        .collect();
    candidates.sort_by(|a, b| b.3.cmp(&a.3));
    if let Some((_, end, joined, _)) = candidates.first() {
        let title: String = joined.chars().take(110).collect();
        let mut after: Vec<&str> = lines[end + 1..].iter().map(|s| s.as_str()).collect();
        if let Some(last) = after.last() {
            let (words, _) = counts(last);
            if words == 1 && is_upper(last) {
                after.pop();
            }
        }
        let subtitle: String = after.join(" ").chars().take(160).collect();
        let allowed = title
            .chars()
            .filter(|c| c.is_alphanumeric() || " .,:;!?'\"’‘-–—«»()&".contains(*c))
            .count();
        let letters = title.chars().filter(|c| c.is_alphabetic()).count();
        if letters >= 2 && allowed as f64 / title.chars().count().max(1) as f64 >= 0.9 {
            return (title, subtitle);
        }
    }
    // Blank-line blocks fallback (title-case covers).
    let blocks: Vec<String> = text
        .replace('\r', "")
        .split("\n\n")
        .map(|block| {
            block
                .lines()
                .map(|l| l.split_whitespace().collect::<Vec<_>>().join(" "))
                .filter(|l| !l.is_empty())
                .collect::<Vec<_>>()
                .join(" ")
        })
        .filter(|b| b.chars().filter(|c| c.is_alphanumeric()).count() >= 2)
        .collect();
    if blocks.len() >= 2 {
        return (
            blocks[0].chars().take(110).collect(),
            blocks[1..].join(" ").chars().take(160).collect(),
        );
    }
    if lines.len() >= 3 && lines[0].chars().filter(|c| c.is_alphabetic()).count() <= 4 {
        return (
            format!("{} {}", lines[0], lines[1]).chars().take(110).collect(),
            lines[2..].join(" ").chars().take(160).collect(),
        );
    }
    (
        lines[0].chars().take(110).collect(),
        lines[1..].join(" ").chars().take(160).collect(),
    )
}

/// Full native cover OCR: ROI crop -> five Rust variants -> Tesseract PSM 6
/// and 11 on each -> Rust post-processing + scoring -> title/subtitle.
pub fn ocr_cover(data_dir: &Path, data_url: &str, source_lang: &str) -> Result<CoverOcrResult, String> {
    // ROI heuristic: a held book fills the centre of the frame. Central crop
    // drops the floor/couch/hand without a neural detector.
    let source = decode_rgb(data_url)?;
    let aspect = source.width() as f64 / source.height().max(1) as f64;
    let (crop_w, crop_h) = if aspect > 0.9 { (0.72, 0.86) } else { (0.62, 0.78) };
    let region = [
        (1.0 - crop_w) / 2.0,
        (1.0 - crop_h) / 2.0,
        crop_w,
        crop_h,
    ];
    let variants = cover_variant_images(data_url, Some(region))?;
    let mut best: Option<(String, u8, f64, f64, Vec<OcrLine>)> = None;
    for (name, image) in &variants {
        for psm in [TessPageSegMode::PSM_SINGLE_BLOCK, TessPageSegMode::PSM_SPARSE_TEXT] {
            let (raw_lines, page_conf) = tesseract_lines(data_dir, image, psm)?;
            let texts: Vec<String> = raw_lines.iter().map(|l| l.text.clone()).collect();
            let cleaned = postprocess_cover_lines(texts, source_lang);
            let mut processed: Vec<OcrLine> = Vec::new();
            for (index, line) in raw_lines.iter().enumerate() {
                if let Some(Some(text)) = cleaned.get(index) {
                    processed.push(OcrLine {
                        text: text.clone(),
                        confidence: line.confidence,
                        bbox: line.bbox,
                    });
                }
            }
            let score = score_cover_candidate(&processed);
            let is_better = match &best {
                None => true,
                Some((_, _, best_score, _, _)) => score > *best_score,
            };
            if is_better {
                best = Some((name.clone(), psm as u8, score, page_conf, processed));
            }
        }
    }
    let (variant, psm, _, _, lines) = best.ok_or_else(|| "cover OCR produced no result".to_string())?;
    let mut output: Vec<OcrLine> = lines
        .into_iter()
        .filter(|l| {
            let letters = l.text.chars().filter(|c| c.is_alphabetic()).count();
            letters >= 2 && cover_line_quality(&l.text) >= 0.7
        })
        .collect();
    output.sort_by(|a, b| {
        if (a.bbox[1] - b.bbox[1]).abs() > 24 {
            a.bbox[1].cmp(&b.bbox[1])
        } else {
            a.bbox[0].cmp(&b.bbox[0])
        }
    });
    let text = output.iter().map(|l| l.text.as_str()).collect::<Vec<_>>().join("\n");
    let (title, subtitle) = parse_cover_text(&text);
    let mean = if output.is_empty() {
        0.0
    } else {
        output.iter().map(|l| l.confidence).sum::<f64>() / output.len() as f64
    };
    Ok(CoverOcrResult {
        title,
        subtitle,
        text,
        lines: output,
        variant,
        psm,
        confidence: (mean * 10.0).round() / 10.0,
        roi: "centre-crop".into(),
    })
}

/// Cover result from text that was already recognised (e.g. GLM-OCR).
pub fn ocr_cover_from_text(raw_text: &str, source_lang: &str) -> CoverOcrResult {
    let raw_lines: Vec<String> = raw_text
        .replace('\r', "")
        .split('\n')
        .map(|line| line.split_whitespace().collect::<Vec<_>>().join(" "))
        .filter(|line| !line.is_empty())
        .collect();
    let cleaned = postprocess_cover_lines(raw_lines, source_lang);
    let lines: Vec<OcrLine> = cleaned
        .into_iter()
        .flatten()
        .map(|text| OcrLine { text, confidence: 95.0, bbox: [0, 0, 0, 0] })
        .collect();
    let text = lines.iter().map(|l| l.text.as_str()).collect::<Vec<_>>().join("\n");
    let (title, subtitle) = parse_cover_text(&text);
    CoverOcrResult {
        title,
        subtitle,
        text,
        lines,
        variant: "glm-ocr".into(),
        psm: 0,
        confidence: 95.0,
        roi: "glm-ocr".into(),
    }
}

/// Resizes an image for GLM-OCR (max side 1600 px) and encodes it as JPEG.
pub fn resize_for_glm(data_url: &str, max_side: u32) -> Result<Vec<u8>, String> {
    let source = decode_rgb(data_url)?;
    let (w, h) = source.dimensions();
    let scale = (max_side as f32 / w.max(h) as f32).min(1.0);
    let resized = if scale < 0.999 {
        resize(
            &source,
            ((w as f32 * scale).round() as u32).max(1),
            ((h as f32 * scale).round() as u32).max(1),
            FilterType::CatmullRom,
        )
    } else {
        source
    };
    let mut out = Vec::new();
    let mut encoder = image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, 90);
    encoder
        .encode_image(&DynamicImage::ImageRgb8(resized))
        .map_err(|e| format!("could not encode image for GLM-OCR: {e}"))?;
    Ok(out)
}
