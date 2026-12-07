use std::io::Cursor;
use std::sync::{Arc, OnceLock};

use image::imageops::FilterType;
use image::{DynamicImage, RgbImage};
use rayon::prelude::*;
use tract_onnx::prelude::*;
use tract_onnx::tract_hir::infer::Factoid;

type RunnableZeroDce = SimplePlan<TypedFact, Box<dyn TypedOp>, Graph<TypedFact, Box<dyn TypedOp>>>;

struct LoadedZeroDce {
    plan: RunnableZeroDce,
    in_h: usize,
    in_w: usize,
}

static AI_MODEL: OnceLock<Arc<LoadedZeroDce>> = OnceLock::new();

/// Initialize the offline Zero-DCE++ ONNX model once from Flutter asset bytes.
pub fn init_ai_model(model_bytes: &[u8]) -> Result<(), String> {
    if AI_MODEL.get().is_some() {
        return Ok(());
    }
    if model_bytes.is_empty() {
        return Err("Model bytes are empty.".to_string());
    }

    let mut cursor = Cursor::new(model_bytes);
    let mut model = tract_onnx::onnx()
        .model_for_read(&mut cursor)
        .map_err(|e| format!("Failed to parse Zero-DCE ONNX: {e}"))?;

    // Use 256x256 for dynamic models (4x faster on mobile CPU while producing smooth illumination curves).
    let (in_h, in_w) = {
        let fact = model
            .input_fact(0)
            .map_err(|e| format!("Failed to read model input fact: {e}"))?;
        let dims: Vec<Option<usize>> = fact
            .shape
            .dims()
            .map(|d| d.concretize().and_then(|t| t.to_i64().ok()).map(|v| v as usize))
            .collect();
        if dims.len() == 4 {
            (dims[2].unwrap_or(256), dims[3].unwrap_or(256))
        } else {
            (256, 256)
        }
    };

    model
        .set_input_fact(
            0,
            InferenceFact::dt_shape(f32::datum_type(), tvec!(1, 3, in_h, in_w)),
        )
        .map_err(|e| format!("Failed to set model input shape: {e}"))?;

    let typed = model
        .into_typed()
        .map_err(|e| format!("Failed to type Zero-DCE graph: {e}"))?
        .into_decluttered()
        .map_err(|e| format!("Failed to declutter Zero-DCE graph: {e}"))?;

    let plan = typed
        .into_runnable()
        .map_err(|e| format!("Failed to compile Zero-DCE runnable plan: {e}"))?;

    let _ = AI_MODEL.set(Arc::new(LoadedZeroDce { plan, in_h, in_w }));
    Ok(())
}

/// Returns true if the Zero-DCE++ model is loaded in memory.
pub fn is_ai_model_loaded() -> bool {
    AI_MODEL.get().is_some()
}

/// Run Zero-DCE++ on a downscaled copy of `orig_rgb` to predict smooth illumination
/// gain curves, then apply a black-point-anchored luminance gain onto the full-resolution
/// image so shadows lift cleanly without milky/washed-out blacks.
pub fn apply_zero_dce_curves(
    orig_rgb: &RgbImage,
    skin_mask: &[f32],
    boost_scale: f32,
) -> Result<RgbImage, String> {
    let model = AI_MODEL
        .get()
        .ok_or_else(|| "AI model not initialized.".to_string())?;

    let (full_w, full_h) = orig_rgb.dimensions();
    let in_w = model.in_w as u32;
    let in_h = model.in_h as u32;

    let small = DynamicImage::ImageRgb8(orig_rgb.clone()).resize_exact(
        in_w,
        in_h,
        FilterType::Triangle,
    );
    let small_rgb = small.to_rgb8();
    let small_raw = small_rgb.as_raw();

    let plane_size = model.in_h * model.in_w;
    let mut nchw = vec![0.0_f32; 3 * plane_size];
    for i in 0..plane_size {
        let idx = i * 3;
        nchw[i] = (small_raw[idx] as f32) / 255.0;
        nchw[plane_size + i] = (small_raw[idx + 1] as f32) / 255.0;
        nchw[2 * plane_size + i] = (small_raw[idx + 2] as f32) / 255.0;
    }

    let input_tensor = tract_ndarray::Array4::from_shape_vec((1, 3, model.in_h, model.in_w), nchw)
        .map_err(|e| format!("Failed to build input tensor: {e}"))?
        .into_tensor();

    let outputs = model
        .plan
        .run(tvec!(input_tensor.into()))
        .map_err(|e| format!("Zero-DCE inference failed: {e}"))?;

    let out_tensor = outputs
        .last()
        .ok_or_else(|| "Zero-DCE model returned no outputs.".to_string())?;
    let out_view = out_tensor
        .to_array_view::<f32>()
        .map_err(|e| format!("Unexpected Zero-DCE output dtype: {e}"))?;
    let shape = out_view.shape();
    if shape.len() != 4 {
        return Err(format!("Unexpected Zero-DCE output shape: {shape:?}"));
    }
    let out_c = shape[1];
    let out_h = shape[2];
    let out_w = shape[3];
    let out_slice = out_view
        .as_slice()
        .ok_or_else(|| "Non-contiguous Zero-DCE output tensor.".to_string())?;

    // Compute a smooth scalar luminance gain map at [out_h, out_w] instead of raw additive RGB,
    // which prevents color shifts and milky/hazy black-level lifting.
    let out_plane = out_h * out_w;
    let mut gain_map = vec![1.0_f32; out_plane];

    if out_c >= 24 {
        for p in 0..out_plane {
            let x = ((p % out_w) as u32 * in_w / (out_w as u32)).min(in_w - 1);
            let y = ((p / out_w) as u32 * in_h / (out_h as u32)).min(in_h - 1);
            let px = small_rgb.get_pixel(x, y);
            let y_in = (0.299 * px[0] as f32 + 0.587 * px[1] as f32 + 0.114 * px[2] as f32) / 255.0;

            let mut lum_out = y_in;
            let mut mean_a = 0.0_f32;
            for step in 0..8 {
                let c_base = step * 3;
                mean_a += (out_slice[c_base * out_plane + p]
                    + out_slice[(c_base + 1) * out_plane + p]
                    + out_slice[(c_base + 2) * out_plane + p])
                    / 3.0;
            }
            let step_a = (mean_a / 8.0).clamp(-1.0, 1.0);
            for _ in 0..4 {
                lum_out = (lum_out + 0.25 * step_a * lum_out * (1.0 - lum_out)).clamp(0.0, 1.0);
            }
            gain_map[p] = (lum_out / y_in.max(0.03)).clamp(0.92, 2.20);
        }
    } else if out_c == 3 {
        let has_negative = out_slice.iter().any(|&v| v < -0.02);
        for p in 0..out_plane {
            let x = ((p % out_w) as u32 * in_w / (out_w as u32)).min(in_w - 1);
            let y = ((p / out_w) as u32 * in_h / (out_h as u32)).min(in_h - 1);
            let px = small_rgb.get_pixel(x, y);
            let y_in = (0.299 * px[0] as f32 + 0.587 * px[1] as f32 + 0.114 * px[2] as f32) / 255.0;

            let lum_out = if has_negative {
                let a = ((out_slice[p] + out_slice[out_plane + p] + out_slice[2 * out_plane + p])
                    / 3.0)
                    .clamp(-1.0, 1.0);
                let mut l = y_in;
                for _ in 0..4 {
                    l = (l + 0.25 * a * l * (1.0 - l)).clamp(0.0, 1.0);
                }
                l
            } else {
                (0.299 * out_slice[p]
                    + 0.587 * out_slice[out_plane + p]
                    + 0.114 * out_slice[2 * out_plane + p])
                    .clamp(0.0, 1.0)
            };
            gain_map[p] = (lum_out / y_in.max(0.03)).clamp(0.92, 2.20);
        }
    } else {
        return Err(format!("Unsupported Zero-DCE output channels: {out_c}"));
    }

    // Apply bilinearly upsampled gain onto the full-resolution image with black-floor anchoring
    // and highlight shoulder protection so darks stay crisp and highlights never clip.
    let fw = full_w as usize;
    let fh = full_h as usize;
    let orig_raw = orig_rgb.as_raw();
    let mut out_raw = vec![0_u8; fw * fh * 3];

    out_raw
        .par_chunks_exact_mut(fw * 3)
        .enumerate()
        .for_each(|(py, row)| {
            let fy = ((py as f32 + 0.5) * (out_h as f32) / (fh as f32)) - 0.5;
            let y0 = (fy.floor() as isize).clamp(0, (out_h - 1) as isize) as usize;
            let y1 = (y0 + 1).min(out_h - 1);
            let wy = (fy - y0 as f32).clamp(0.0, 1.0);

            for px in 0..fw {
                let fx = ((px as f32 + 0.5) * (out_w as f32) / (fw as f32)) - 0.5;
                let x0 = (fx.floor() as isize).clamp(0, (out_w - 1) as isize) as usize;
                let x1 = (x0 + 1).min(out_w - 1);
                let wx = (fx - x0 as f32).clamp(0.0, 1.0);

                let g00 = gain_map[y0 * out_w + x0];
                let g10 = gain_map[y0 * out_w + x1];
                let g01 = gain_map[y1 * out_w + x0];
                let g11 = gain_map[y1 * out_w + x1];
                let top = g00 + wx * (g10 - g00);
                let bot = g01 + wx * (g11 - g01);
                let raw_gain = top + wy * (bot - top);

                let full_idx = py * fw + px;
                let skin = skin_mask[full_idx];
                let in_off = full_idx * 3;
                let out_off = px * 3;

                let r = (orig_raw[in_off] as f32) / 255.0;
                let g = (orig_raw[in_off + 1] as f32) / 255.0;
                let b = (orig_raw[in_off + 2] as f32) / 255.0;
                let luma = 0.299 * r + 0.587 * g + 0.114 * b;

                // Anchor near-black pixels (luma < 0.05) and bright highlights (luma > 0.72)
                // so blacks never turn milky gray and bright screens/skies never blow out.
                let black_anchor = ((luma - 0.015) / 0.055).clamp(0.0, 1.0);
                let highlight_guard = (1.0 - ((luma - 0.65) / 0.30).clamp(0.0, 1.0))
                    .max(0.15);
                let skin_guard = 1.0 - 0.40 * skin;
                let effective_scale =
                    (boost_scale * black_anchor * highlight_guard * skin_guard).clamp(0.0, 1.0);

                let gain = 1.0 + effective_scale * (raw_gain - 1.0);

                row[out_off] = (r * gain * 255.0).round().clamp(0.0, 255.0) as u8;
                row[out_off + 1] = (g * gain * 255.0).round().clamp(0.0, 255.0) as u8;
                row[out_off + 2] = (b * gain * 255.0).round().clamp(0.0, 255.0) as u8;
            }
        });

    RgbImage::from_raw(full_w, full_h, out_raw)
        .ok_or_else(|| "Failed to construct Zero-DCE output image.".to_string())
}
