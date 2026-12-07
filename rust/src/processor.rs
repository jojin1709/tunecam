use std::io::Cursor;
use std::time::Instant;

use image::codecs::jpeg::JpegEncoder;
use image::imageops::FilterType;
use image::{DynamicImage, GenericImageView, ImageBuffer, Luma, RgbImage};
use imageproc::filter::gaussian_blur_f32;
use rayon::prelude::*;

use crate::api::EnhanceOutput;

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

/// Tunable parameters for each studio preset.
#[derive(Debug, Clone, Copy)]
pub struct PresetConfig {
    pub name: &'static str,
    /// Base shadow lift strength (scaled adaptively by histogram analysis).
    pub shadow_lift: f32,
    /// Highlight compression strength to protect bright skies/skin highlights.
    pub highlight_rolloff: f32,
    /// CLAHE clip limit multiplier on the luminance channel.
    pub clahe_clip_limit: f32,
    /// Blend factor for luminance-only CLAHE (0.0 = off, 1.0 = full).
    pub clahe_blend: f32,
    /// Vibrance boost (protects already-saturated colors).
    pub vibrance: f32,
    /// Global saturation multiplier delta (0.0 = neutral).
    pub saturation: f32,
    /// Subtle warm color balance shift (+warm, -cool).
    pub warmth: f32,
    /// Edge-thresholded unsharp mask amount.
    pub sharpen_amount: f32,
    /// Minimum luminance detail threshold before sharpening engages (prevents shadow noise).
    pub sharpen_threshold: f32,
    /// How strongly the feathered YCbCr skin mask attenuates contrast/saturation/sharpening on faces.
    pub skin_protection: f32,
}

impl EnhancePreset {
    /// Return the tunable configuration for this preset.
    pub const fn config(self) -> PresetConfig {
        match self {
            EnhancePreset::Natural => PresetConfig {
                name: "Natural",
                shadow_lift: 0.30,
                highlight_rolloff: 0.25,
                clahe_clip_limit: 2.0,
                clahe_blend: 0.32,
                vibrance: 0.16,
                saturation: 0.04,
                warmth: 0.02,
                sharpen_amount: 0.42,
                sharpen_threshold: 4.5,
                skin_protection: 0.80,
            },
            EnhancePreset::WarmPortrait => PresetConfig {
                name: "Warm Portrait",
                shadow_lift: 0.36,
                highlight_rolloff: 0.30,
                clahe_clip_limit: 1.8,
                clahe_blend: 0.26,
                vibrance: 0.14,
                saturation: 0.03,
                warmth: 0.09,
                sharpen_amount: 0.34,
                sharpen_threshold: 5.0,
                skin_protection: 0.90,
            },
            EnhancePreset::Punchy => PresetConfig {
                name: "Punchy",
                shadow_lift: 0.40,
                highlight_rolloff: 0.35,
                clahe_clip_limit: 2.6,
                clahe_blend: 0.45,
                vibrance: 0.28,
                saturation: 0.10,
                warmth: 0.03,
                sharpen_amount: 0.58,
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

/// Full offline enhancement pipeline with all 7 safeguards.
pub fn enhance_photo(
    image_bytes: &[u8],
    preset: EnhancePreset,
    strength: f32,
) -> Result<EnhanceOutput, String> {
    if image_bytes.is_empty() {
        return Err("Input image bytes are empty.".to_string());
    }
    let start = Instant::now();
    let strength = strength.clamp(0.0, 1.0);
    let cfg = preset.config();

    // Safeguard 1: Read EXIF orientation before decoding and apply exact orientation.
    let orientation = read_exif_orientation(image_bytes);
    let decoded = image::load_from_memory(image_bytes)
        .map_err(|e| format!("Failed to decode image: {e}"))?;
    let oriented = apply_exif_orientation(decoded, orientation);

    // Safeguard 2: Memory protection — cap longest edge at MAX_WORKING_EDGE (4096px).
    let capped = cap_resolution(oriented, MAX_WORKING_EDGE);
    let orig_rgb = capped.to_rgb8();
    let (width, height) = orig_rgb.dimensions();

    // Encode oriented+capped original for pixel-aligned Before/After comparison.
    let original_bytes = encode_jpeg(&orig_rgb, OUTPUT_JPEG_QUALITY)?;

    if strength <= 0.001 {
        return Ok(EnhanceOutput {
            enhanced_bytes: original_bytes.clone(),
            original_bytes,
            width,
            height,
            mean_luminance: 0.0,
            shadow_lift_applied: 0.0,
            ai_auto_light_applied: false,
            processing_ms: start.elapsed().as_millis() as u64,
        });
    }

    let num_pixels = (width as usize) * (height as usize);
    let raw = orig_rgb.as_raw();

    // Convert RGB -> Y, Cb, Cr float buffers in parallel.
    let mut y_buf = vec![0.0_f32; num_pixels];
    let mut cb_buf = vec![0.0_f32; num_pixels];
    let mut cr_buf = vec![0.0_f32; num_pixels];

    y_buf
        .par_iter_mut()
        .zip(cb_buf.par_iter_mut())
        .zip(cr_buf.par_iter_mut())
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

    // Safeguard 3: Adaptive histogram exposure check.
    let mut stats = analyze_luminance_histogram(&y_buf, &cfg);

    // Safeguard 5 (computed early so AI Auto-Light, CLAHE, color, and sharpening all respect faces):
    // Feathered YCbCr skin-tone probability mask.
    let skin_mask = compute_feathered_skin_mask(&y_buf, &cb_buf, &cr_buf, width, height);

    // Phase 2 Hybrid Neural Auto-Light (Zero-DCE++ via pure-Rust tract-onnx):
    // Only triggers on dark / underexposed / backlit photos so well-lit shots never blow out.
    let mut ai_auto_light_applied = false;
    let is_dark_scene = stats.mean_luma < 0.44 || stats.p50 < 0.40;
    if is_dark_scene && crate::ai::is_ai_model_loaded() {
        let boost_scale = ((0.48 - stats.mean_luma) / 0.25).clamp(0.45, 1.0);
        if let Ok(ai_rgb) = crate::ai::apply_zero_dce_curves(&orig_rgb, &skin_mask, boost_scale) {
            let ai_raw = ai_rgb.as_raw();
            y_buf
                .par_iter_mut()
                .zip(cb_buf.par_iter_mut())
                .zip(cr_buf.par_iter_mut())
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
            // Dial back classical shadow lift slightly since Zero-DCE++ already lifted darks.
            stats.adaptive_shadow_lift *= 0.55;
            ai_auto_light_applied = true;
        }
    }

    // Apply adaptive shadow lift & highlight rolloff on luminance.
    let mut tone_y = vec![0.0_f32; num_pixels];
    tone_y
        .par_iter_mut()
        .zip(y_buf.par_iter())
        .for_each(|(out, &y)| {
            *out = apply_adaptive_tone_curve(
                y,
                stats.adaptive_shadow_lift,
                stats.adaptive_highlight_rolloff,
            );
        });

    // Safeguard 4: Luminance-only CLAHE (8x8 tile grid) on Y channel.
    let clahe_y = luminance_clahe(
        &tone_y,
        width,
        height,
        cfg.clahe_clip_limit * stats.adaptive_clahe_scale,
    );

    // Blend CLAHE luminance with tone-mapped luminance, attenuated on skin.
    let mut enhanced_y = vec![0.0_f32; num_pixels];
    enhanced_y
        .par_iter_mut()
        .zip(tone_y.par_iter())
        .zip(clahe_y.par_iter())
        .zip(skin_mask.par_iter())
        .for_each(|(((out, &ty), &cy), &skin)| {
            let skin_attenuation = 1.0 - (0.70 * cfg.skin_protection * skin);
            let blend = (cfg.clahe_blend * skin_attenuation).clamp(0.0, 1.0);
            *out = ty + blend * (cy - ty);
        });

    // Safeguard 6: Edge-thresholded unsharp mask on enhanced luminance.
    let sharpened_y = edge_thresholded_unsharp_mask(
        &enhanced_y,
        &skin_mask,
        width,
        height,
        cfg.sharpen_amount,
        cfg.sharpen_threshold,
        cfg.skin_protection,
    );

    // Reconstruct RGB with skin-protected vibrance, saturation, and warmth,
    // then blend with original RGB by `strength`.
    let mut out_raw = vec![0_u8; num_pixels * 3];
    out_raw
        .par_chunks_exact_mut(3)
        .enumerate()
        .for_each(|(i, px)| {
            let orig_r = raw[i * 3] as f32;
            let orig_g = raw[i * 3 + 1] as f32;
            let orig_b = raw[i * 3 + 2] as f32;

            let y = sharpened_y[i];
            let mut cb = cb_buf[i] - 128.0;
            let mut cr = cr_buf[i] - 128.0;
            let skin = skin_mask[i];

            // Protect skin tones from heavy saturation/vibrance shifts.
            let chroma_protect = 1.0 - (0.75 * cfg.skin_protection * skin);

            // Vibrance: boost muted colors more than already-saturated colors.
            let chroma_mag = (cb * cb + cr * cr).sqrt() / 128.0;
            let vibrance_gain = cfg.vibrance * (1.0 - chroma_mag.min(1.0)) * chroma_protect;
            let sat_gain = cfg.saturation * chroma_protect;
            let chroma_scale = 1.0 + vibrance_gain + sat_gain;

            cb *= chroma_scale;
            cr *= chroma_scale;

            // Subtle warmth shift (warms highlights/skin gently in WarmPortrait).
            let warmth_shift = cfg.warmth * (8.0 + 4.0 * skin);
            cr += warmth_shift;
            cb -= warmth_shift * 0.75;

            // YCbCr -> RGB (BT.601 full-range inverse)
            let enh_r = (y + 1.402 * cr).clamp(0.0, 255.0);
            let enh_g = (y - 0.344136 * cb - 0.714136 * cr).clamp(0.0, 255.0);
            let enh_b = (y + 1.772 * cb).clamp(0.0, 255.0);

            // Blend by user intensity slider `strength`.
            let final_r = orig_r + strength * (enh_r - orig_r);
            let final_g = orig_g + strength * (enh_g - orig_g);
            let final_b = orig_b + strength * (enh_b - orig_b);

            px[0] = final_r.round().clamp(0.0, 255.0) as u8;
            px[1] = final_g.round().clamp(0.0, 255.0) as u8;
            px[2] = final_b.round().clamp(0.0, 255.0) as u8;
        });

    let out_img: RgbImage = ImageBuffer::from_raw(width, height, out_raw)
        .ok_or_else(|| "Failed to build output RGB buffer.".to_string())?;
    let enhanced_bytes = encode_jpeg(&out_img, OUTPUT_JPEG_QUALITY)?;

    Ok(EnhanceOutput {
        enhanced_bytes,
        original_bytes,
        width,
        height,
        mean_luminance: stats.mean_luma,
        shadow_lift_applied: stats.adaptive_shadow_lift * strength,
        ai_auto_light_applied,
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

    // Dark/underexposed photos get stronger shadow lift; bright photos get gentle polish.
    let darkness_factor = ((0.55 - mean_luma) / 0.35).clamp(0.15, 1.45);
    let adaptive_shadow_lift = (cfg.shadow_lift * darkness_factor).clamp(0.0, 0.70);

    // Photos with bright highlights get stronger highlight rolloff protection.
    let highlight_pressure = ((p95 - 0.72) / 0.25).clamp(0.25, 1.40);
    let adaptive_highlight_rolloff = (cfg.highlight_rolloff * highlight_pressure).clamp(0.0, 0.65);

    // Flat/hazy photos get slightly stronger CLAHE; high-contrast photos get gentler CLAHE.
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

/// Smooth shadow-lift + highlight-rolloff tone curve on normalized [0..255] luminance.
#[inline]
fn apply_adaptive_tone_curve(y: f32, shadow_lift: f32, highlight_rolloff: f32) -> f32 {
    let t = (y / 255.0).clamp(0.0, 1.0);
    // Shadow lift peaks in deep/mid shadows and fades smoothly toward highlights.
    let shadow_weight = (1.0 - t) * (1.0 - t);
    let lifted = t + shadow_lift * 0.42 * shadow_weight * (1.0 - t * 0.5);

    // Highlight rolloff gently compresses values above ~0.70 without clipping.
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

    // Build clipped + redistributed CDF lookup tables for all 64 tiles in parallel.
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

    // Bilinearly interpolate the 4 nearest tile CDFs for every pixel.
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

/// Smoothstep helper in [0.0, 1.0].
#[inline]
fn smoothstep(edge0: f32, edge1: f32, x: f32) -> f32 {
    let t = ((x - edge0) / (edge1 - edge0)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// Safeguard 5: Compute a feathered YCbCr skin-tone probability mask in [0.0, 1.0].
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

            // Soft YCbCr skin locus: Cb in [77..127], Cr in [133..173], Y > 40.
            let y_prob = smoothstep(30.0, 65.0, y);
            let cb_prob = smoothstep(70.0, 86.0, cb) * (1.0 - smoothstep(120.0, 134.0, cb));
            let cr_prob = smoothstep(126.0, 138.0, cr) * (1.0 - smoothstep(166.0, 180.0, cr));

            *m = (y_prob * cb_prob * cr_prob).clamp(0.0, 1.0);
        });

    // Feather the mask edges with Gaussian blur so there are zero visible borders.
    let min_dim = width.min(height) as f32;
    let sigma = (min_dim * 0.008).clamp(2.0, 18.0);
    let img: ImageBuffer<Luma<f32>, Vec<f32>> =
        ImageBuffer::from_raw(width, height, raw_mask).expect("valid skin mask dimensions");
    let blurred = gaussian_blur_f32(&img, sigma);
    blurred.into_raw()
}

/// Safeguard 6: Edge-thresholded unsharp mask on luminance.
/// Only sharpens crisp details above `threshold`, attenuating dark shadows and skin.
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
            // Soft-coring ramp above threshold so transitions are artifact-free.
            let excess_ratio = (abs_detail - threshold) / abs_detail;
            // Attenuate sharpening in deep shadows (Y < 32) to avoid amplifying sensor noise.
            let shadow_guard = smoothstep(12.0, 42.0, y);
            // Attenuate sharpening on skin so pores aren't exaggerated.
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
            // Add subtle spatial gradient so CLAHE & unsharp mask have real data.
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
        // Skin-like RGB ~(210, 155, 130) -> Y~169, Cb~106, Cr~157
        let skin_y = vec![169.0_f32; 64 * 64];
        let skin_cb = vec![106.0_f32; 64 * 64];
        let skin_cr = vec![157.0_f32; 64 * 64];
        let skin_mask = compute_feathered_skin_mask(&skin_y, &skin_cb, &skin_cr, 64, 64);

        // Sky-like RGB ~(90, 150, 230) -> Y~141, Cb~178, Cr~91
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
        let result = enhance_photo(&png_bytes, EnhancePreset::WarmPortrait, 0.85)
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

        // Dark underexposed photo (mean luma ~0.12) should trigger AI Auto-Light.
        let dark_png = make_test_png(128, 96, 20, 24, 30);
        let dark_res = enhance_photo(&dark_png, EnhancePreset::Natural, 0.90)
            .expect("dark photo enhancement should succeed");
        assert!(
            dark_res.ai_auto_light_applied,
            "expected AI Auto-Light to trigger on dark image"
        );
        assert!(!dark_res.enhanced_bytes.is_empty());

        // Well-lit daytime photo (mean luma ~0.75) should skip AI Auto-Light.
        let bright_png = make_test_png(128, 96, 180, 185, 190);
        let bright_res = enhance_photo(&bright_png, EnhancePreset::Natural, 0.90)
            .expect("bright photo enhancement should succeed");
        assert!(
            !bright_res.ai_auto_light_applied,
            "expected AI Auto-Light to skip well-lit image"
        );
    }
}
