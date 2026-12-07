use crate::ai;
use crate::frb_generated::StreamSink;
use crate::processor::{self, EnhancePreset, ManualAdjustments};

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

/// Real-time progress update streamed to Flutter during offline enhancement.
pub struct EnhanceProgress {
    /// Completion percentage (0 to 100).
    pub percent: u8,
    /// Human-readable pipeline stage description.
    pub stage: String,
    /// Final result when `percent == 100`.
    pub output: Option<EnhanceOutput>,
}

/// Initialize the offline Zero-DCE++ neural model once from Flutter asset bytes.
pub fn init_ai_model(model_bytes: Vec<u8>) -> Result<(), String> {
    ai::init_ai_model(&model_bytes)
}

/// Free cached 4096px intermediate buffers from RAM (call when closing ResultScreen).
#[flutter_rust_bridge::frb(sync)]
pub fn clear_photo_cache() {
    processor::clear_photo_cache();
}

/// Enhance raw photo bytes (JPEG/PNG/WebP) 100% offline using the selected
/// preset, strength (0.0 to 1.0), and optional AI Auto-Light toggle.
#[flutter_rust_bridge::frb(sync)]
pub fn enhance_photo_sync(
    image_bytes: Vec<u8>,
    preset: EnhancePreset,
    strength: f32,
) -> Result<EnhanceOutput, String> {
    processor::enhance_photo(
        &image_bytes,
        preset,
        strength,
        true,
        ManualAdjustments::default(),
    )
}

/// Async version of `enhance_photo` with optional AI Auto-Light and manual sliders
/// (uses cached prepared buffers for instant preset/slider switching).
pub fn enhance_photo(
    image_bytes: Vec<u8>,
    preset: EnhancePreset,
    strength: f32,
    use_ai_auto_light: bool,
    manual: ManualAdjustments,
) -> Result<EnhanceOutput, String> {
    processor::enhance_photo(&image_bytes, preset, strength, use_ai_auto_light, manual)
}

/// Streamed version that emits real-time percentage progress (`0..=100`) to Flutter.
pub fn enhance_photo_with_progress(
    sink: StreamSink<EnhanceProgress>,
    image_bytes: Vec<u8>,
    preset: EnhancePreset,
    strength: f32,
    use_ai_auto_light: bool,
    manual: ManualAdjustments,
) -> Result<(), String> {
    processor::enhance_photo_stream(
        &sink,
        &image_bytes,
        preset,
        strength,
        use_ai_auto_light,
        manual,
    )
}
