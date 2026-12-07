use crate::ai;
use crate::processor::{self, EnhancePreset};

/// Output returned to Flutter after offline photo enhancement.
pub struct EnhanceOutput {
    /// JPEG-encoded enhanced image bytes.
    pub enhanced_bytes: Vec<u8>,
    /// JPEG-encoded EXIF-corrected and resolution-capped original image bytes
    /// for pixel-aligned Before/After comparison.
    pub original_bytes: Vec<u8>,
    /// Working image width in pixels.
    pub width: u32,
    /// Working image height in pixels.
    pub height: u32,
    /// Detected mean normalized luminance (0.0 - 1.0) before enhancement.
    pub mean_luminance: f32,
    /// Adaptive shadow lift actually applied (0.0 - 1.0).
    pub shadow_lift_applied: f32,
    /// True when the offline Zero-DCE++ neural low-light model was triggered.
    pub ai_auto_light_applied: bool,
    /// Total processing duration in milliseconds.
    pub processing_ms: u64,
}

/// Initialize the offline Zero-DCE++ neural model once from Flutter asset bytes.
pub fn init_ai_model(model_bytes: Vec<u8>) -> Result<(), String> {
    ai::init_ai_model(&model_bytes)
}

/// Enhance raw photo bytes (JPEG/PNG/WebP) 100% offline using the selected
/// preset and strength (0.0 to 1.0).
#[flutter_rust_bridge::frb(sync)]
pub fn enhance_photo_sync(
    image_bytes: Vec<u8>,
    preset: EnhancePreset,
    strength: f32,
) -> Result<EnhanceOutput, String> {
    processor::enhance_photo(&image_bytes, preset, strength)
}

/// Async version of `enhance_photo_sync` so Flutter UI never drops frames.
pub fn enhance_photo(
    image_bytes: Vec<u8>,
    preset: EnhancePreset,
    strength: f32,
) -> Result<EnhanceOutput, String> {
    processor::enhance_photo(&image_bytes, preset, strength)
}
