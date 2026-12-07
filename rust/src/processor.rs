use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};
use std::io::Cursor;
use std::sync::{Arc, Mutex};
use std::time::Instant;

use image::codecs::jpeg::JpegEncoder;
use image::imageops::FilterType;
use image::{DynamicImage, GenericImageView, ImageBuffer, Luma, RgbImage};
use imageproc::filter::gaussian_blur_f32;
use rayon::prelude::*;

use crate::api::{EnhanceOutput, EnhanceProgress};
use crate::frb_generated::StreamSink;

/// Maximum working resolution on the longest edge to prevent OOM on 50MP+ mobile photos.
pub const MAX_WORKING_EDGE: u32 = 4096;

/// Output JPEG quality (high quality for gallery export).
const OUTPUT_JPEG_QUALITY: u8 = 95;

/// Studio look presets available in TuneCam.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EnhancePreset {
    Natural,
    WarmPortrait,
    Punchy,
}

/// Optional manual fine-tuning adjustments (-1.0 to +1.0, 0.0 = neutral).
#[derive(Debug, Clone, Copy, Default)]
pub struct ManualAdjustments {
    pub exposure: f32,
    pub contrast: f32,
    pub warmth: f32,
    pub sharpen: f32,
}

/// Tunable parameters for each studio preset.
#[derive(Debug, Clone, Copy)]
pub struct PresetConfig {
    pub name: &'static str,
    pub shadow_lift: f32,
    pub highlight_rolloff: f32,
    pub clahe_clip_limit: f32,
    pub clahe_blend: f32,
    pub vibrance: f32,
    pub saturation: f32,
    pub warmth: f32,
    pub sharpen_amount: f32,
    pub sharpen_threshold: f32,
    pub skin_protection: f32,
}

impl EnhancePreset {
    pub const fn config(self) -> PresetConfig {
        match self {
            EnhancePreset::Natural => PresetConfig {
                name: "Natural",
                shadow_lift: 0.24,
                highlight_rolloff: 0.28,
                clahe_clip_limit: 1.9,
                clahe_blend: 0.28,
                vibrance: 0.18,
                saturation: 0.04,
                warmth: 0.02,
                sharpen_amount: 0.44,
                sharpen_threshold: 4.5,
                skin_protection: 0.82,
            },
            EnhancePreset::WarmPortrait => PresetConfig {
                name: "Warm Portrait",
                shadow_lift: 0.30,
                highlight_rolloff: 0.32,
                clahe_clip_limit: 1.7,
                clahe_blend: 0.22,
                vibrance: 0.16,
                saturation: 0.03,
                warmth: 0.09,
                sharpen_amount: 0.36,
                sharpen_threshold: 5.0,
                skin_protection: 0.90,
            },
            EnhancePreset::Punchy => PresetConfig {
                name: "Punchy",
                shadow_lift: 0.32,
                highlight_rolloff: 0.36,
                clahe_clip_limit: 2.5,
                clahe_blend: 0.42,
                vibrance: 0.30,
                saturation: 0.11,
                warmth: 0.03,
                sharpen_amount: 0.60,
                sharpen_threshold: 4.0,
                skin_protection: 0.72,
            },
        }
    }
}

/// Adaptive exposure metrics derived from the initial luminance histogram.
#[derive(Debug, Clone, Copy)]
pub struct ExposureStats {
    pub mean_luma: f32,
    pub p05: f32,
    pub p50: f32,
    pub p95: f32,
    pub dynamic_range: f32,
    pub adaptive_shadow_lift: f32,
    pub adaptive_highlight_rolloff: f32,
    pub adaptive_clahe_scale: f32,
}

/// Cached prepared buffers for the active photo so switching presets or dragging the
/// Strength slider runs in ~50-150ms instead of re-decoding or re-running Zero-DCE++.
struct PreparedPhoto {
    key: u64,
    orig_rgb: RgbImage,
    original_bytes: Vec<u8>,
    width: u32,
    height: u32,
    base_y: Vec<f32>,
    base_cb: Vec<f32>,
    base_cr: Vec<f32>,
    raw_stats: ExposureStats,
    skin_mask: Vec<f32>,
    ai_auto_light_applied: bool,
}

static PREPARED_CACHE: Mutex<Option<Arc<PreparedPhoto>>> = Mutex::new(None);

/// Explicitly free the cached 4096px working buffers from RAM.
pub fn clear_photo_cache() {
    if let Ok(mut guard) = PREPARED_CACHE.lock() {
        *guard = None;
    }
}

fn compute_cache_key(bytes: &[u8], use_ai: bool) -> u64 {
    let mut hasher = DefaultHasher::new();
    bytes.len().hash(&mut hasher);
    // Hash head + middle + tail for fast O(1) fingerprinting on 50MP files.
    let head = bytes.len().min(4096);
    bytes[..head].hash(&mut hasher);
    if bytes.len() > 8192 {
        let mid = bytes.len() / 2;
        bytes[mid..mid + 2048].hash(&mut hasher);
        bytes[bytes.len() - 4096..].hash(&mut hasher);
    }
    use_ai.hash(&mut hasher);
    hasher.finish()
}

fn emit_progress(sink: Option<&StreamSink<EnhanceProgress>>, percent: u8, stage: &str) {
    if let Some(s) = sink {
        let _ = s.add(EnhanceProgress {
            percent,
            stage: stage.to_string(),
            output: None,
        });
    }
}

/// Streamed enhancement entry point reporting live `%` progress.
pub fn enhance_photo_stream(
    sink: &StreamSink<EnhanceProgress>,
    image_bytes: &[u8],
    preset: EnhancePreset,
    strength: f32,
    use_ai_auto_light: bool,
    manual: ManualAdjustments,
) -> Result<(), String> {
    let output = enhance_photo_inner(
        Some(sink),
        image_bytes,
        preset,
        strength,
        use_ai_auto_light,
        manual,
    )?;
    let _ = sink.add(EnhanceProgress {
        percent: 100,
        stage: "Done".to_string(),
        output: Some(output),
    });
    Ok(())
}

/// Full offline enhancement pipeline with all 7 safeguards + cached fast preset switching.
pub fn enhance_photo(
    image_bytes: &[u8],
    preset: EnhancePreset,
    strength: f32,
    use_ai_auto_light: bool,
    manual: ManualAdjustments,
) -> Result<EnhanceOutput, String> {
    enhance_photo_inner(
        None,
        image_bytes,
        preset,
        strength,
        use_ai_auto_light,
        manual,
    )
}

fn prepare_or_get_cached(
    sink: Option<&StreamSink<EnhanceProgress>>,
    image_bytes: &[u8],
    use_ai_auto_light: bool,
) -> Result<Arc<PreparedPhoto>, String> {
    let key = compute_cache_key(image_bytes, use_ai_auto_light);
    if let Ok(guard) = PREPARED_CACHE.lock() {
        if let Some(ref cached) = *guard {
            if cached.key == key {
                emit_progress(sink, 55, "Applying studio look...");
                return Ok(Arc::clone(cached));
            }
        }
    }

    emit_progress(sink, 12, "Fixing EXIF & decoding...");
    let orientation = read_exif_orientation(image_bytes);
    let decoded = image::load_from_memory(image_bytes)
        .map_err(|e| format!("Failed to decode image: {e}"))?;
    let oriented = apply_exif_orientation(decoded, orientation);

    emit_progress(sink, 24, "Optimizing resolution...");
    let capped = cap_resolution(oriented, MAX_WORKING_EDGE);
    let orig_rgb = capped.to_rgb8();
    let (width, height) = orig_rgb.dimensions();
    let original_bytes = encode_jpeg(&orig_rgb, OUTPUT_JPEG_QUALITY)?;

    let num_pixels = (width as usize) * (height as usize);
    let raw = orig_rgb.as_raw();
    let mut base_y = vec![0.0_f32; num_pixels];
    let mut base_cb = vec![0.0_f32; num_pixels];
    let mut base_cr = vec![0.0_f32; num_pixels];

    base_y
        .par_iter_mut()
        .zip(base_cb.par_iter_mut())
        .zip(base_cr.par_iter_mut())
        .enumerate()
        .for_each(|(i, ((y_out, cb_out), cr_out))| {
            let idx = i * 3;
            let r = raw[idx] as f32;
            let g = raw[idx + 1] as f32;
            let b = raw[idx + 2] as f32;
            *y_out = 0.299 * r + 0.587 * g + 0.114 * b;
            *cb_out = 128.0 - 0.168736 * r - 0.331264 * g + 0.5 * b;
            *cr_out = 128.0 + 0.5 * r - 0.418688 * g - 0.081312 * b;
        });

    emit_progress(sink, 38, "Analyzing exposure & skin tones...");
    let neutral_cfg = EnhancePreset::Natural.config();
    let raw_stats = analyze_luminance_histogram(&base_y, &neutral_cfg);
    let skin_mask = compute_feathered_skin_mask(&base_y, &base_cb, &base_cr, width, height);

    let mut ai_auto_light_applied = false;
    let is_dark_scene = raw_stats.mean_luma < 0.44 || raw_stats.p50 < 0.40;
    if use_ai_auto_light && is_dark_scene && crate::ai::is_ai_model_loaded() {
        emit_progress(sink, 52, "Running AI Auto-Light...");
        let boost_scale = ((0.46 - raw_stats.mean_luma) / 0.26).clamp(0.35, 0.85);
        if let Ok(ai_rgb) = crate::ai::apply_zero_dce_curves(&orig_rgb, &skin_mask, boost_scale) {
            let ai_raw = ai_rgb.as_raw();
            base_y
                .par_iter_mut()
                .zip(base_cb.par_iter_mut())
                .zip(base_cr.par_iter_mut())
                .enumerate()
                .for_each(|(i, ((y_out, cb_out), cr_out))| {
                    let idx = i * 3;
                    let r = ai_raw[idx] as f32;
                    let g = ai_raw[idx + 1] as f32;
                    let b = ai_raw[idx + 2] as f32;
                    *y_out = 0.299 * r + 0.587 * g + 0.114 * b;
                    *cb_out = 128.0 - 0.168736 * r - 0.331264 * g + 0.5 * b;
                    *cr_out = 128.0 + 0.5 * r - 0.418688 * g - 0.081312 * b;
                });
            ai_auto_light_applied = true;
        }
    }

    let prepared = Arc::new(PreparedPhoto {
        key,
        orig_rgb,
        original_bytes,
        width,
        height,
        base_y,
        base_cb,
        base_cr,
        raw_stats,
        skin_mask,
        ai_auto_light_applied,
    });

    if let Ok(mut guard) = PREPARED_CACHE.lock() {
        *guard = Some(Arc::clone(&prepared));
    }

    Ok(prepared)
}

fn enhance_photo_inner(
    sink: Option<&StreamSink<EnhanceProgress>>,
    image_bytes: &[u8],
    preset: EnhancePreset,
    strength: f32,
    use_ai_auto_light: bool,
    manual: ManualAdjustments,
) -> Result<EnhanceOutput, String> {
    if image_bytes.is_empty() {
        return Err("Input image bytes are empty.".to_string());
    }
    let start = Instant::now();
    let strength = strength.clamp(0.0, 1.0);
    let mut cfg = preset.config();

    // Apply user manual fine-tuning adjustments (-1.0..=1.0).
    let exp_adj = manual.exposure.clamp(-1.0, 1.0);
    let con_adj = manual.contrast.clamp(-1.0, 1.0);
    let warm_adj = manual.warmth.clamp(-1.0, 1.0);
    let sharp_adj = manual.sharpen.clamp(-1.0, 1.0);
    cfg.clahe_blend = (cfg.clahe_blend + con_adj * 0.28).clamp(0.0, 0.85);
    cfg.warmth = (cfg.warmth + warm_adj * 0.14).clamp(-0.20, 0.28);
    cfg.sharpen_amount = (cfg.sharpen_amount + sharp_adj * 0.45).clamp(0.0, 1.25);

    let prep = prepare_or_get_cached(sink, image_bytes, use_ai_auto_light)?;

    let has_manual = exp_adj.abs() > 0.01
        || con_adj.abs() > 0.01
        || warm_adj.abs() > 0.01
        || sharp_adj.abs() > 0.01;
    if strength <= 0.001 && !has_manual {
        return Ok(EnhanceOutput {
            enhanced_bytes: prep.original_bytes.clone(),
            original_bytes: prep.original_bytes.clone(),
            width: prep.width,
            height: prep.height,
            mean_luminance: prep.raw_stats.mean_luma,
            shadow_lift_applied: 0.0,
            ai_auto_light_applied: false,
            processing_ms: start.elapsed().as_millis() as u64,
        });
    }

    let mut stats = analyze_luminance_histogram(&prep.base_y, &cfg);
    if prep.ai_auto_light_applied {
        // AI Auto-Light already lifted shadows; keep classical lift gentle so blacks stay deep.
        stats.adaptive_shadow_lift *= 0.35;
    }

    emit_progress(sink, 70, "Enhancing lighting & contrast...");
    let num_pixels = (prep.width as usize) * (prep.height as usize);
    let exposure_mult = 2.0_f32.powf(exp_adj * 0.85);
    let mut tone_y = vec![0.0_f32; num_pixels];
    tone_y
        .par_iter_mut()
        .zip(prep.base_y.par_iter())
        .for_each(|(out, &y)| {
            let y_exp = (y * exposure_mult).clamp(0.0, 255.0);
            *out = apply_adaptive_tone_curve(
                y_exp,
                stats.adaptive_shadow_lift,
                stats.adaptive_highlight_rolloff,
            );
        });

    let clahe_y = luminance_clahe(
        &tone_y,
        prep.width,
        prep.height,
        cfg.clahe_clip_limit * stats.adaptive_clahe_scale,
    );

    let mut enhanced_y = vec![0.0_f32; num_pixels];
    enhanced_y
        .par_iter_mut()
        .zip(tone_y.par_iter())
        .zip(clahe_y.par_iter())
        .zip(prep.skin_mask.par_iter())
        .for_each(|(((out, &ty), &cy), &skin)| {
            let skin_attenuation = 1.0 - (0.70 * cfg.skin_protection * skin);
            let blend = (cfg.clahe_blend * skin_attenuation).clamp(0.0, 1.0);
            *out = ty + blend * (cy - ty);
        });

    emit_progress(sink, 86, "Sharpening details & tuning color...");
    let sharpened_y = edge_thresholded_unsharp_mask(
        &enhanced_y,
        &prep.skin_mask,
        prep.width,
        prep.height,
        cfg.sharpen_amount,
        cfg.sharpen_threshold,
        cfg.skin_protection,
    );

    let orig_raw = prep.orig_rgb.as_raw();
    let mut out_raw = vec![0_u8; num_pixels * 3];
    out_raw
        .par_chunks_exact_mut(3)
        .enumerate()
        .for_each(|(i, px)| {
            let orig_r = orig_raw[i * 3] as f32;
            let orig_g = orig_raw[i * 3 + 1] as f32;
            let orig_b = orig_raw[i * 3 + 2] as f32;

            let y = sharpened_y[i];
            let mut cb = prep.base_cb[i] - 128.0;
            let mut cr = prep.base_cr[i] - 128.0;
            let skin = prep.skin_mask[i];

            let chroma_protect = 1.0 - (0.75 * cfg.skin_protection * skin);
            let chroma_mag = (cb * cb + cr * cr).sqrt() / 128.0;
            let vibrance_gain = cfg.vibrance * (1.0 - chroma_mag.min(1.0)) * chroma_protect;
            let sat_gain = cfg.saturation * chroma_protect;
            let chroma_scale = 1.0 + vibrance_gain + sat_gain;

            cb *= chroma_scale;
            cr *= chroma_scale;

            let warmth_shift = cfg.warmth * (8.0 + 4.0 * skin);
            cr += warmth_shift;
            cb -= warmth_shift * 0.75;

            let enh_r = (y + 1.402 * cr).clamp(0.0, 255.0);
            let enh_g = (y - 0.344136 * cb - 0.714136 * cr).clamp(0.0, 255.0);
            let enh_b = (y + 1.772 * cb).clamp(0.0, 255.0);

            let final_r = orig_r + strength * (enh_r - orig_r);
            let final_g = orig_g + strength * (enh_g - orig_g);
            let final_b = orig_b + strength * (enh_b - orig_b);

            px[0] = final_r.round().clamp(0.0, 255.0) as u8;
            px[1] = final_g.round().clamp(0.0, 255.0) as u8;
            px[2] = final_b.round().clamp(0.0, 255.0) as u8;
        });

    emit_progress(sink, 95, "Encoding high-quality JPEG...");
    let out_img: RgbImage = ImageBuffer::from_raw(prep.width, prep.height, out_raw)
        .ok_or_else(|| "Failed to build output RGB buffer.".to_string())?;
    let enhanced_bytes = encode_jpeg(&out_img, OUTPUT_JPEG_QUALITY)?;

    Ok(EnhanceOutput {
        enhanced_bytes,
        original_bytes: prep.original_bytes.clone(),
        width: prep.width,
        height: prep.height,
        mean_luminance: prep.raw_stats.mean_luma,
        shadow_lift_applied: stats.adaptive_shadow_lift * strength,
        ai_auto_light_applied: prep.ai_auto_light_applied,
        processing_ms: start.elapsed().as_millis() as u64,
    })
}

/// Safeguard 1: Read EXIF Orientation tag (1..=8) from raw image bytes.
pub fn read_exif_orientation(bytes: &[u8]) -> u16 {
    let mut cursor = Cursor::new(bytes);
    let Ok(exif_data) = exif::Reader::new().read_from_container(&mut cursor) else {
        return 1;
    };
    let Some(field) = exif_data.get_field(exif::Tag::Orientation, exif::In::PRIMARY) else {
        return 1;
    };
    match field.value {
        exif::Value::Short(ref v) => v.first().copied().unwrap_or(1),
        _ => 1,
    }
}

/// Apply EXIF orientation transform so portraits never rotate or mirror incorrectly.
pub fn apply_exif_orientation(img: DynamicImage, orientation: u16) -> DynamicImage {
    match orientation {
        2 => img.fliph(),
        3 => img.rotate180(),
        4 => img.flipv(),
        5 => img.fliph().rotate270(),
        6 => img.rotate90(),
        7 => img.fliph().rotate90(),
        8 => img.rotate270(),
        _ => img,
    }
}

/// Safeguard 2: Cap the longest edge to `max_edge` to prevent OOM on high-MP mobile photos.
pub fn cap_resolution(img: DynamicImage, max_edge: u32) -> DynamicImage {
    let (w, h) = img.dimensions();
    let longest = w.max(h);
    if longest <= max_edge {
        return img;
    }
    let scale = max_edge as f64 / longest as f64;
    let new_w = ((w as f64 * scale).round() as u32).max(1);
    let new_h = ((h as f64 * scale).round() as u32).max(1);
    img.resize_exact(new_w, new_h, FilterType::CatmullRom)
}

/// Safeguard 3: Analyze initial luminance histogram to adapt shadow lift,
/// highlight protection, and CLAHE intensity.
pub fn analyze_luminance_histogram(y_buf: &[f32], cfg: &PresetConfig) -> ExposureStats {
    let total = y_buf.len().max(1) as f32;

    let (hist, sum_y) = y_buf
        .par_iter()
        .fold(
            || ([0_u32; 256], 0.0_f64),
            |(mut h, s), &y| {
                let bin = y.round().clamp(0.0, 255.0) as usize;
                h[bin] += 1;
                (h, s + (y as f64))
            },
        )
        .reduce(
            || ([0_u32; 256], 0.0_f64),
            |(mut h1, s1), (h2, s2)| {
                for i in 0..256 {
                    h1[i] += h2[i];
                }
                (h1, s1 + s2)
            },
        );

    let mean_luma = ((sum_y / total as f64) / 255.0) as f32;

    let percentile = |q: f32| -> f32 {
        let target = (total * q).round() as u32;
        let mut acc = 0_u32;
        for (bin, &count) in hist.iter().enumerate() {
            acc += count;
            if acc >= target {
                return bin as f32 / 255.0;
            }
        }
        1.0
    };

    let p05 = percentile(0.05);
    let p50 = percentile(0.50);
    let p95 = percentile(0.95);
    let dynamic_range = (p95 - p05).max(0.01);

    // Use both mean luminance and median (p50) so backlit scenes (bright sky + dark subject)
    // still receive proper foreground shadow lift.
    let effective_luma = mean_luma.min(p50 * 0.65 + mean_luma * 0.35);
    let darkness_factor = ((0.55 - effective_luma) / 0.35).clamp(0.15, 1.45);
    let adaptive_shadow_lift = (cfg.shadow_lift * darkness_factor).clamp(0.0, 0.70);

    let highlight_pressure = ((p95 - 0.72) / 0.25).clamp(0.25, 1.40);
    let adaptive_highlight_rolloff = (cfg.highlight_rolloff * highlight_pressure).clamp(0.0, 0.65);

    let adaptive_clahe_scale = if dynamic_range < 0.45 {
        1.20
    } else if dynamic_range > 0.75 {
        0.78
    } else {
        1.0
    };

    ExposureStats {
        mean_luma,
        p05,
        p50,
        p95,
        dynamic_range,
        adaptive_shadow_lift,
        adaptive_highlight_rolloff,
        adaptive_clahe_scale,
    }
}

/// Smooth black-anchored shadow-lift + highlight-rolloff tone curve on [0..255] luminance.
#[inline]
fn apply_adaptive_tone_curve(y: f32, shadow_lift: f32, highlight_rolloff: f32) -> f32 {
    let t = (y / 255.0).clamp(0.0, 1.0);
    // Anchor true blacks (t < 0.03) so shadows stay rich instead of turning milky gray.
    let black_anchor = ((t - 0.015) / 0.055).clamp(0.0, 1.0);
    let shadow_weight = (1.0 - t) * (1.0 - t) * black_anchor;
    let lifted = t + shadow_lift * 0.40 * shadow_weight * (1.0 - t * 0.5);

    let rolled = if lifted > 0.70 && highlight_rolloff > 0.0 {
        let excess = lifted - 0.70;
        let compressed = excess / (1.0 + highlight_rolloff * 1.4 * excess);
        0.70 + compressed
    } else {
        lifted
    };

    (rolled * 255.0).clamp(0.0, 255.0)
}

/// Safeguard 4: Tiled Luminance-Only CLAHE with bilinear interpolation across an 8x8 grid.
pub fn luminance_clahe(y_buf: &[f32], width: u32, height: u32, clip_limit: f32) -> Vec<f32> {
    const GRID_X: usize = 8;
    const GRID_Y: usize = 8;

    let w = width as usize;
    let h = height as usize;
    if w < 16 || h < 16 {
        return y_buf.to_vec();
    }

    let tile_w = (w as f32) / (GRID_X as f32);
    let tile_h = (h as f32) / (GRID_Y as f32);

    let cdfs: Vec<[f32; 256]> = (0..(GRID_X * GRID_Y))
        .into_par_iter()
        .map(|tile_idx| {
            let tx = tile_idx % GRID_X;
            let ty = tile_idx / GRID_X;

            let x0 = ((tx as f32) * tile_w).floor() as usize;
            let x1 = (((tx + 1) as f32) * tile_w).ceil().min(w as f32) as usize;
            let y0 = ((ty as f32) * tile_h).floor() as usize;
            let y1 = (((ty + 1) as f32) * tile_h).ceil().min(h as f32) as usize;

            let mut hist = [0_u32; 256];
            let mut count = 0_u32;
            for py in y0..y1 {
                let row_offset = py * w;
                for px in x0..x1 {
                    let bin = y_buf[row_offset + px].round().clamp(0.0, 255.0) as usize;
                    hist[bin] += 1;
                    count += 1;
                }
            }

            if count == 0 {
                let mut identity = [0.0_f32; 256];
                for (i, v) in identity.iter_mut().enumerate() {
                    *v = i as f32;
                }
                return identity;
            }

            let clip_threshold = ((clip_limit.max(1.0) * (count as f32)) / 256.0)
                .round()
                .max(1.0) as u32;

            let mut excess = 0_u32;
            for bin in hist.iter_mut() {
                if *bin > clip_threshold {
                    excess += *bin - clip_threshold;
                    *bin = clip_threshold;
                }
            }

            let redist = excess / 256;
            let rem = (excess % 256) as usize;
            for (i, bin) in hist.iter_mut().enumerate() {
                *bin += redist;
                if i < rem {
                    *bin += 1;
                }
            }

            let mut cdf = [0.0_f32; 256];
            let mut running = 0_u32;
            let denom = count as f32;
            for i in 0..256 {
                running += hist[i];
                cdf[i] = ((running as f32) / denom) * 255.0;
            }
            cdf
        })
        .collect();

    let mut out = vec![0.0_f32; w * h];
    out.par_chunks_exact_mut(w)
        .enumerate()
        .for_each(|(py, row)| {
            let fy = ((py as f32 + 0.5) / tile_h) - 0.5;
            let ty0 = (fy.floor() as isize).clamp(0, (GRID_Y - 1) as isize) as usize;
            let ty1 = (ty0 + 1).min(GRID_Y - 1);
            let wy = (fy - ty0 as f32).clamp(0.0, 1.0);

            let row_offset = py * w;
            for (px, out_px) in row.iter_mut().enumerate() {
                let fx = ((px as f32 + 0.5) / tile_w) - 0.5;
                let tx0 = (fx.floor() as isize).clamp(0, (GRID_X - 1) as isize) as usize;
                let tx1 = (tx0 + 1).min(GRID_X - 1);
                let wx = (fx - tx0 as f32).clamp(0.0, 1.0);

                let bin = y_buf[row_offset + px].round().clamp(0.0, 255.0) as usize;

                let c00 = cdfs[ty0 * GRID_X + tx0][bin];
                let c10 = cdfs[ty0 * GRID_X + tx1][bin];
                let c01 = cdfs[ty1 * GRID_X + tx0][bin];
                let c11 = cdfs[ty1 * GRID_X + tx1][bin];

                let top = c00 + wx * (c10 - c00);
                let bottom = c01 + wx * (c11 - c01);
                *out_px = (top + wy * (bottom - top)).clamp(0.0, 255.0);
            }
        });

    out
}

#[inline]
fn smoothstep(edge0: f32, edge1: f32, x: f32) -> f32 {
    let t = ((x - edge0) / (edge1 - edge0)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// Safeguard 5: Compute a region-aware, feathered YCbCr skin-tone probability mask in [0.0, 1.0].
/// Supports light, medium, and deep/dark skin tones, and suppresses isolated noise specks
/// using a spatial skin-cluster density pass before Gaussian feathering.
pub fn compute_feathered_skin_mask(
    y_buf: &[f32],
    cb_buf: &[f32],
    cr_buf: &[f32],
    width: u32,
    height: u32,
) -> Vec<f32> {
    let num_pixels = (width as usize) * (height as usize);
    let mut raw_mask = vec![0.0_f32; num_pixels];

    raw_mask
        .par_iter_mut()
        .enumerate()
        .for_each(|(i, m)| {
            let y = y_buf[i];
            let cb = cb_buf[i];
            let cr = cr_buf[i];

            // Lower Y threshold (16..42) so deep/dark skin tones in shadows are still protected.
            let y_prob = smoothstep(14.0, 42.0, y);
            let cb_prob = smoothstep(70.0, 86.0, cb) * (1.0 - smoothstep(122.0, 134.0, cb));
            let cr_prob = smoothstep(126.0, 138.0, cr) * (1.0 - smoothstep(168.0, 182.0, cr));
            // Warmth separation (Cr > Cb) excludes cool gray/blue shadows.
            let warm_sep = smoothstep(4.0, 16.0, cr - cb);

            *m = (y_prob * cb_prob * cr_prob * warm_sep).clamp(0.0, 1.0);
        });

    // Spatial cluster density pass: blur with a wider radius to measure local skin region
    // cohesion, then suppress isolated pixel speckles that lack neighboring skin support.
    let min_dim = width.min(height) as f32;
    let cluster_sigma = (min_dim * 0.022).clamp(3.0, 32.0);
    let raw_img: ImageBuffer<Luma<f32>, Vec<f32>> =
        ImageBuffer::from_raw(width, height, raw_mask).expect("valid skin mask dimensions");
    let density = gaussian_blur_f32(&raw_img, cluster_sigma);
    let raw_slice = raw_img.as_raw();
    let dens_slice = density.as_raw();

    let mut clustered = vec![0.0_f32; num_pixels];
    clustered
        .par_iter_mut()
        .zip(raw_slice.par_iter())
        .zip(dens_slice.par_iter())
        .for_each(|((out, &r), &d)| {
            let region_support = smoothstep(0.12, 0.42, d);
            *out = (r * region_support).clamp(0.0, 1.0);
        });

    // Final feathering pass so mask edges are completely borderless.
    let feather_sigma = (min_dim * 0.008).clamp(2.0, 18.0);
    let clustered_img: ImageBuffer<Luma<f32>, Vec<f32>> =
        ImageBuffer::from_raw(width, height, clustered).expect("valid clustered mask dimensions");
    gaussian_blur_f32(&clustered_img, feather_sigma).into_raw()
}

/// Safeguard 6: Edge-thresholded unsharp mask on luminance.
pub fn edge_thresholded_unsharp_mask(
    y_buf: &[f32],
    skin_mask: &[f32],
    width: u32,
    height: u32,
    amount: f32,
    threshold: f32,
    skin_protection: f32,
) -> Vec<f32> {
    let img: ImageBuffer<Luma<f32>, Vec<f32>> =
        ImageBuffer::from_raw(width, height, y_buf.to_vec()).expect("valid luma dimensions");
    let blurred = gaussian_blur_f32(&img, 1.15);
    let blur_raw = blurred.into_raw();

    let mut out = vec![0.0_f32; y_buf.len()];
    out.par_iter_mut()
        .zip(y_buf.par_iter())
        .zip(blur_raw.par_iter())
        .zip(skin_mask.par_iter())
        .for_each(|(((dst, &y), &yb), &skin)| {
            let detail = y - yb;
            let abs_detail = detail.abs();
            if abs_detail <= threshold {
                *dst = y;
                return;
            }
            let excess_ratio = (abs_detail - threshold) / abs_detail;
            let shadow_guard = smoothstep(12.0, 42.0, y);
            let skin_guard = 1.0 - (0.80 * skin_protection * skin);

            let effective_amount = amount * excess_ratio * shadow_guard * skin_guard;
            *dst = (y + effective_amount * detail).clamp(0.0, 255.0);
        });
    out
}

fn encode_jpeg(img: &RgbImage, quality: u8) -> Result<Vec<u8>, String> {
    let mut out = Vec::new();
    let encoder = JpegEncoder::new_with_quality(&mut out, quality);
    img.write_with_encoder(encoder)
        .map_err(|e| format!("Failed to encode JPEG: {e}"))?;
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::codecs::png::PngEncoder;
    use image::{ImageEncoder, Rgb};

    fn make_test_png(w: u32, h: u32, r: u8, g: u8, b: u8) -> Vec<u8> {
        let mut img = RgbImage::new(w, h);
        for (x, y, px) in img.enumerate_pixels_mut() {
            let dr = ((x + y) % 25) as u8;
            *px = Rgb([
                r.saturating_add(dr),
                g.saturating_add(dr / 2),
                b.saturating_add(dr / 3),
            ]);
        }
        let mut bytes = Vec::new();
        let encoder = PngEncoder::new(&mut bytes);
        encoder
            .write_image(img.as_raw(), w, h, image::ExtendedColorType::Rgb8)
            .unwrap();
        bytes
    }

    #[test]
    fn test_preset_configs_are_distinct() {
        let nat = EnhancePreset::Natural.config();
        let warm = EnhancePreset::WarmPortrait.config();
        let punchy = EnhancePreset::Punchy.config();
        assert!(warm.warmth > nat.warmth);
        assert!(warm.skin_protection > punchy.skin_protection);
        assert!(punchy.clahe_blend > nat.clahe_blend);
    }

    #[test]
    fn test_cap_resolution_protects_memory() {
        let large = DynamicImage::new_rgb8(8000, 6000);
        let capped = cap_resolution(large, MAX_WORKING_EDGE);
        assert_eq!(capped.dimensions(), (4096, 3072));
    }

    #[test]
    fn test_exif_orientation_transforms() {
        let mut img = RgbImage::new(4, 2);
        img.put_pixel(0, 0, Rgb([255, 0, 0]));
        let dyn_img = DynamicImage::ImageRgb8(img);
        let rot90 = apply_exif_orientation(dyn_img, 6);
        assert_eq!(rot90.dimensions(), (2, 4));
    }

    #[test]
    fn test_adaptive_histogram_lifts_dark_more_than_bright() {
        let cfg = EnhancePreset::Natural.config();
        let dark_y = vec![35.0_f32; 4096];
        let bright_y = vec![195.0_f32; 4096];

        let dark_stats = analyze_luminance_histogram(&dark_y, &cfg);
        let bright_stats = analyze_luminance_histogram(&bright_y, &cfg);

        assert!(
            dark_stats.adaptive_shadow_lift > bright_stats.adaptive_shadow_lift,
            "dark={} bright={}",
            dark_stats.adaptive_shadow_lift,
            bright_stats.adaptive_shadow_lift
        );
    }

    #[test]
    fn test_skin_mask_detects_skin_and_ignores_blue_sky() {
        let skin_y = vec![169.0_f32; 64 * 64];
        let skin_cb = vec![106.0_f32; 64 * 64];
        let skin_cr = vec![157.0_f32; 64 * 64];
        let skin_mask = compute_feathered_skin_mask(&skin_y, &skin_cb, &skin_cr, 64, 64);

        let sky_y = vec![141.0_f32; 64 * 64];
        let sky_cb = vec![178.0_f32; 64 * 64];
        let sky_cr = vec![91.0_f32; 64 * 64];
        let sky_mask = compute_feathered_skin_mask(&sky_y, &sky_cb, &sky_cr, 64, 64);

        let mean_skin: f32 = skin_mask.iter().sum::<f32>() / skin_mask.len() as f32;
        let mean_sky: f32 = sky_mask.iter().sum::<f32>() / sky_mask.len() as f32;

        assert!(mean_skin > 0.7, "expected high skin prob, got {mean_skin}");
        assert!(mean_sky < 0.05, "expected near-zero sky prob, got {mean_sky}");
    }

    #[test]
    fn test_end_to_end_enhance_photo() {
        let png_bytes = make_test_png(128, 96, 60, 75, 90);
        let result = enhance_photo(
            &png_bytes,
            EnhancePreset::WarmPortrait,
            0.85,
            true,
            ManualAdjustments::default(),
        )
        .expect("enhancement should succeed");

        assert_eq!(result.width, 128);
        assert_eq!(result.height, 96);
        assert!(!result.enhanced_bytes.is_empty());
        assert!(!result.original_bytes.is_empty());
    }

    #[test]
    fn test_zero_dce_model_loads_and_enhances_dark_image() {
        let model_bytes = include_bytes!("../../assets/models/zero_dce.onnx");
        crate::ai::init_ai_model(model_bytes).expect("Zero-DCE ONNX model should load cleanly");

        let dark_png = make_test_png(128, 96, 20, 24, 30);
        let dark_res = enhance_photo(
            &dark_png,
            EnhancePreset::Natural,
            0.90,
            true,
            ManualAdjustments::default(),
        )
        .expect("dark photo enhancement should succeed");
        assert!(
            dark_res.ai_auto_light_applied,
            "expected AI Auto-Light to trigger on dark image"
        );
        assert!(!dark_res.enhanced_bytes.is_empty());

        let bright_png = make_test_png(128, 96, 180, 185, 190);
        let bright_res = enhance_photo(
            &bright_png,
            EnhancePreset::Natural,
            0.90,
            true,
            ManualAdjustments::default(),
        )
        .expect("bright photo enhancement should succeed");
        assert!(
            !bright_res.ai_auto_light_applied,
            "expected AI Auto-Light to skip well-lit image"
        );
    }

    #[test]
    fn test_dark_skin_tone_detected_by_skin_mask() {
        // Deep/dark skin tone RGB ~(95, 62, 48) -> Y~70, Cb~115, Cr~146
        let dark_skin_y = vec![70.0_f32; 64 * 64];
        let dark_skin_cb = vec![115.0_f32; 64 * 64];
        let dark_skin_cr = vec![146.0_f32; 64 * 64];
        let mask =
            compute_feathered_skin_mask(&dark_skin_y, &dark_skin_cb, &dark_skin_cr, 64, 64);
        let mean_mask: f32 = mask.iter().sum::<f32>() / mask.len() as f32;
        assert!(
            mean_mask > 0.65,
            "expected dark skin tone to be protected, got {mean_mask}"
        );
    }

    #[test]
    fn test_backlit_scene_protects_highlights_and_lifts_shadows() {
        let mut img = RgbImage::new(128, 96);
        for (x, y, px) in img.enumerate_pixels_mut() {
            if y < 48 {
                // Bright backlit sky
                *px = Rgb([235, 240, 248]);
            } else {
                // Dark backlit foreground subject
                let v = 22 + ((x % 15) as u8);
                *px = Rgb([v, v + 3, v + 6]);
            }
        }
        let mut bytes = Vec::new();
        PngEncoder::new(&mut bytes)
            .write_image(img.as_raw(), 128, 96, image::ExtendedColorType::Rgb8)
            .unwrap();

        let res = enhance_photo(
            &bytes,
            EnhancePreset::Natural,
            0.85,
            true,
            ManualAdjustments::default(),
        )
        .expect("backlit enhancement should succeed");
        assert!(
            res.shadow_lift_applied > 0.03,
            "expected backlit shadow lift > 0.03, got {}",
            res.shadow_lift_applied
        );
        assert!(!res.enhanced_bytes.is_empty());
    }

    #[test]
    fn test_manual_adjustments_and_cache_clearing() {
        let png_bytes = make_test_png(96, 96, 80, 90, 100);
        let manual = ManualAdjustments {
            exposure: 0.4,
            contrast: 0.3,
            warmth: 0.25,
            sharpen: 0.5,
        };
        let res = enhance_photo(&png_bytes, EnhancePreset::Natural, 0.8, false, manual)
            .expect("manual adjustment enhancement should succeed");
        assert!(!res.enhanced_bytes.is_empty());

        clear_photo_cache();
        assert!(PREPARED_CACHE.lock().unwrap().is_none());
    }
}
