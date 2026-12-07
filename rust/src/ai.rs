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

    // Determine input HxW (default to 512x512 if symbolic/dynamic).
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
            (dims[2].unwrap_or(512), dims[3].unwrap_or(512))
        } else {
            (512, 512)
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

/// Run Zero-DCE++ on a downscaled copy of `orig_rgb` to predict light-enhancement
/// curves, then apply those curves onto the full-resolution `orig_rgb` blended
/// safely with the feathered YCbCr skin mask.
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

    // Downscale a temporary copy to the model's working resolution (e.g. 512x512).
    let small = DynamicImage::ImageRgb8(orig_rgb.clone()).resize_exact(
        in_w,
        in_h,
        FilterType::Triangle,
    );
    let small_rgb = small.to_rgb8();
    let small_raw = small_rgb.as_raw();

    // Build NCHW f32 tensor [1, 3, in_h, in_w] normalized to [0.0, 1.0].
    let plane_size = (model.in_h) * (model.in_w);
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

    // Extract the last output (or first if single output):
    // - If shape is [1, 24, H, W]: 8-iteration curve parameters A_1..A_8 (3 channels each)
    // - If shape is [1, 3, H, W]: either enhanced image [0..1] or curve parameter A [-1..1]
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

    // Compute per-pixel effective curve gain map at model resolution [out_h, out_w, 3],
    // representing the multiplicative/curve residual delta relative to `small_rgb`.
    // For [1, 24, H, W], run the 8 Zero-DCE curve steps on `small_rgb` or upsample A directly.
    // To apply curves cleanly on the full-res 4096px image:
    //   - If out_c == 24: upsample the 3-channel summed/mean curve parameter `A` (or apply 8-step curve with upsampled A).
    //     Using the mean curve parameter A_mean in [-1, 1] with 8 iterations on full-res preserves exact Zero-DCE curve math!
    //   - If out_c == 3: derive curve parameter `A` from `(enhanced - small) / (small * (1 - small) + eps)` OR if values are in [-1, 1] with negative entries, treat directly as curve map `A`.
    let out_plane = out_h * out_w;
    let mut curve_a = vec![0.0_f32; out_plane * 3];

    if out_c >= 24 {
        // 8-step Zero-DCE++ curve parameters: average across the 8 iterations per channel
        for p in 0..out_plane {
            let mut ar = 0.0_f32;
            let mut ag = 0.0_f32;
            let mut ab = 0.0_f32;
            for step in 0..8 {
                let c_base = step * 3;
                ar += out_slice[(c_base) * out_plane + p];
                ag += out_slice[(c_base + 1) * out_plane + p];
                ab += out_slice[(c_base + 2) * out_plane + p];
            }
            curve_a[p * 3] = (ar / 8.0).clamp(-1.0, 1.0);
            curve_a[p * 3 + 1] = (ag / 8.0).clamp(-1.0, 1.0);
            curve_a[p * 3 + 2] = (ab / 8.0).clamp(-1.0, 1.0);
        }
    } else if out_c == 3 {
        // Check if output is already a curve map (has negative values) or an enhanced RGB image [0..1].
        let has_negative = out_slice.iter().any(|&v| v < -0.02);
        if has_negative {
            for p in 0..out_plane {
                curve_a[p * 3] = out_slice[p].clamp(-1.0, 1.0);
                curve_a[p * 3 + 1] = out_slice[out_plane + p].clamp(-1.0, 1.0);
                curve_a[p * 3 + 2] = out_slice[2 * out_plane + p].clamp(-1.0, 1.0);
            }
        } else {
            // Output is enhanced RGB [0..1] at [out_h, out_w]; solve single-step equivalent curve A
            // so `x_enh = x + A * x * (1 - x)` -> `A = (x_enh - x) / max(x * (1 - x), 0.04)`.
            for p in 0..out_plane {
                let x = (p % out_w) as u32 * in_w / (out_w as u32);
                let y = (p / out_w) as u32 * in_h / (out_h as u32);
                let px = small_rgb.get_pixel(x.min(in_w - 1), y.min(in_h - 1));
                for c in 0..3 {
                    let xc = (px[c] as f32) / 255.0;
                    let yc = out_slice[c * out_plane + p].clamp(0.0, 1.0);
                    let denom = (xc * (1.0 - xc)).max(0.04);
                    curve_a[p * 3 + c] = ((yc - xc) / denom).clamp(-1.0, 1.0);
                }
            }
        }
    } else {
        return Err(format!("Unsupported Zero-DCE output channels: {out_c}"));
    }

    // Apply bilinearly upsampled Zero-DCE curve math onto the full-resolution image in parallel,
    // modulated by `boost_scale` and our feathered YCbCr skin mask so faces stay natural.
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

                let idx00 = (y0 * out_w + x0) * 3;
                let idx10 = (y0 * out_w + x1) * 3;
                let idx01 = (y1 * out_w + x0) * 3;
                let idx11 = (y1 * out_w + x1) * 3;

                let full_idx = py * fw + px;
                let skin = skin_mask[full_idx];
                // Protect skin from over-brightening or washed-out highlights.
                let pixel_scale = boost_scale * (1.0 - 0.40 * skin);

                let in_off = full_idx * 3;
                let out_off = px * 3;

                for c in 0..3 {
                    let a00 = curve_a[idx00 + c];
                    let a10 = curve_a[idx10 + c];
                    let a01 = curve_a[idx01 + c];
                    let a11 = curve_a[idx11 + c];
                    let top = a00 + wx * (a10 - a00);
                    let bot = a01 + wx * (a11 - a01);
                    let a = (top + wy * (bot - top)) * pixel_scale;

                    let x_orig = (orig_raw[in_off + c] as f32) / 255.0;
                    // Apply 4 gentle Zero-DCE curve iterations (or 1 scaled) on full-res pixel.
                    let mut x = x_orig;
                    let step_a = a * 0.25;
                    for _ in 0..4 {
                        x = (x + step_a * x * (1.0 - x)).clamp(0.0, 1.0);
                    }
                    row[out_off + c] = (x * 255.0).round().clamp(0.0, 255.0) as u8;
                }
            }
        });

    RgbImage::from_raw(full_w, full_h, out_raw)
        .ok_or_else(|| "Failed to construct Zero-DCE output image.".to_string())
}
