<p align="center">
  <img src="docs/assets/logo.svg" width="120" height="120" alt="TuneCam Logo" />
</p>

<h1 align="center">TuneCam</h1>

<p align="center"><em>Studio-grade photo enhancement, 100% offline.</em></p>

<p align="center"><em>A mobile camera &amp; photo-enhancement app with a clean dark-mode UI in Flutter and a hybrid Pure-Rust Classical + <code>tract-onnx</code> Zero-DCE++ neural engine.</em></p>

<p align="center">
  <a href="https://github.com/jojin1709/tunecam/releases/latest"><img src="https://img.shields.io/github/v/release/jojin1709/tunecam?style=flat-square&color=f5b971" alt="Latest Release"></a>
  <a href="https://github.com/jojin1709/tunecam/actions/workflows/release-apk.yml"><img src="https://img.shields.io/github/actions/workflow/status/jojin1709/tunecam/release-apk.yml?branch=main&style=flat-square&label=build" alt="Build"></a>
  <a href="https://flutter.dev"><img src="https://img.shields.io/badge/Flutter-Dark%20UI-02569B?style=flat-square&logo=flutter" alt="Flutter"></a>
  <a href="https://www.rust-lang.org"><img src="https://img.shields.io/badge/Core-Pure%20Rust-DEA584?style=flat-square&logo=rust" alt="Pure Rust"></a>
  <br>
  <a href="https://github.com/jojin1709/tunecam"><img src="https://img.shields.io/github/stars/jojin1709/tunecam?style=social" alt="GitHub stars"></a>
  <a href="https://github.com/sponsors/jojin1709"><img src="https://img.shields.io/github/sponsors/jojin1709?style=social&label=Sponsor" alt="GitHub Sponsors"></a>
</p>

<p align="center">Flutter + Pure Rust · Zero Cloud APIs · Face-Safe Non-Generative Math · Android &amp; iOS</p>

<p align="center">
  <a href="https://github.com/jojin1709/tunecam/releases/latest">Download APK</a> ·
  <a href="https://github.com/jojin1709/tunecam/actions">Actions</a> ·
  <a href="https://github.com/jojin1709/tunecam/issues">Issues</a>
</p>

<p align="center">Made in India 🇮🇳 by <a href="https://github.com/jojin1709">JOJIN JOHN</a> · <a href="https://github.com/sponsors/jojin1709">❤️ Sponsor me</a> · <a href="https://www.linkedin.com/in/jojin-john/">LinkedIn</a></p>

<sub>TuneCam runs 100% on-device with strictly non-generative pixel math — faces, facial structure, and identities remain completely unchanged.</sub>

---

## Why TuneCam

- **Live Camera & Gallery Import** — Minimal dark-mode viewfinder (`camera`) with flash/camera switching, plus instant gallery import (`image_picker`).
- **100% Offline Hybrid Rust + AI Engine** — Multi-threaded `rayon` pixel pipeline + pure-Rust `tract-onnx` (**Zero-DCE++**) neural low-light curve estimation via `flutter_rust_bridge` with zero cloud calls and zero C++ dependencies.
- **Adaptive AI Auto-Light** — Automatically activates Zero-DCE++ at `512×512` on dark/backlit scenes and applies upsampled curves to the full `4096px` image (blended with the feathered skin mask), while skipping well-lit daytime shots.
- **7 Built-In Image Safeguards** — EXIF orientation fix (`kamadak-exif`), 4096px memory-protection cap, adaptive histogram exposure check, luminance-only 8×8 CLAHE, feathered YCbCr skin-tone mask, edge-thresholded unsharp mask, and tunable preset configs.
- **Interactive Before/After & Export** — Smooth split comparison slider, **Natural**, **Warm Portrait**, and **Punchy** studio presets, strength slider (`0%–100%`), and one-tap **Save** (`gal`).

---

## Download & Install (Android)

1. Download **`app-release.apk`** from **[GitHub Releases](https://github.com/jojin1709/tunecam/releases/latest)**.
2. Copy the APK to your Android phone and open it to install (enable **Install unknown apps** if prompted).
3. Open **TuneCam**, capture a photo or pick one from your gallery, compare Before/After, and tap **Save**.

---

## 7-Stage Rust Processing Pipeline

| Stage | Safeguard | Purpose |
| --- | --- | --- |
| 1 | **EXIF Orientation Fix** (`kamadak-exif`) | Corrects portrait/mirror orientation before decoding. |
| 2 | **Memory Protection** (`MAX_WORKING_EDGE = 4096`) | Caps 50MP+ photos to prevent OOM on mid-range phones. |
| 3 | **Adaptive Histogram Check** | Lifts dark shadows while protecting bright highlights. |
| 4 | **Luminance-Only CLAHE** (8×8 grid) | Enhances local contrast on `Y` without shifting colors. |
| 5 | **Feathered YCbCr Skin Mask** | Gaussian-blurred skin mask keeps faces smooth and natural. |
| 6 | **Edge-Thresholded Unsharp Mask** | Sharpens eyes/hair/textures while ignoring shadow grain & skin. |
| 7 | **Tunable `PresetConfig`** | Clean Rust struct for **Natural**, **Warm Portrait**, and **Punchy**. |

---

## Architecture

```mermaid
flowchart LR
    UI["Flutter UI (Camera + Before/After Slider)"] --> FRB["flutter_rust_bridge FFI"]
    FRB --> API["rust/src/api.rs (init_ai_model / enhance_photo)"]
    API --> PROC["rust/src/processor.rs (7-Stage Rayon Pipeline)"]
    PROC -. "Dark / Backlit" .-> AI["rust/src/ai.rs (Zero-DCE++ via tract-onnx)"]
```

| Module | Responsibility |
| --- | --- |
| [`lib/screens/camera_screen.dart`](lib/screens/camera_screen.dart) | Dark-mode live viewfinder (`camera`), flash/lens toggle, and gallery import (`image_picker`). |
| [`lib/screens/result_screen.dart`](lib/screens/result_screen.dart) | Preset switcher (**Natural**, **Warm Portrait**, **Punchy**), strength slider, and gallery export (`gal`). |
| [`lib/widgets/before_after_slider.dart`](lib/widgets/before_after_slider.dart) | Interactive pixel-aligned Before/After split comparison slider. |
| [`rust/src/ai.rs`](rust/src/ai.rs) | Pure-Rust `tract-onnx` **Zero-DCE++** neural low-light curve inference. |
| [`rust/src/processor.rs`](rust/src/processor.rs) | Multi-threaded offline image-processing engine with all 7 safeguards. |

---

## Build from Source

```powershell
# 1. Run Rust unit tests (including Zero-DCE++ ONNX inference test)
cd rust; cargo test --offline; cd ..

# 2. Cross-compile Rust libraries for Android ABIs
cd rust
cargo ndk -t arm64-v8a -t armeabi-v7a -t x86_64 -o ..\android\app\src\main\jniLibs build --release
cd ..

# 3. Fetch Flutter packages, regenerate FFI bindings, and build APK
flutter pub get
flutter_rust_bridge_codegen generate
flutter build apk --release
```

---

## Sponsors

<p align="center">
  <strong>TuneCam</strong> is free and open source. If you enjoy using it, consider sponsoring development.<br>
</p>

<p align="center">
  <a href="https://github.com/sponsors/jojin1709"><img src="https://img.shields.io/badge/Sponsor_on_GitHub-%E2%9D%A4-db61a2?style=for-the-badge&logo=githubsponsors&logoColor=white" alt="Sponsor on GitHub"></a>
  <a href="https://buymeacoffee.com/jojin1709"><img src="https://img.shields.io/badge/Buy_me_a_coffee-%E2%98%95-FFDD00?style=for-the-badge&logo=buymeacoffee&logoColor=black" alt="Buy me a coffee"></a>
</p>

---

<p align="center">
  <sub>Developed by <strong>JOJIN JOHN</strong> · <a href="mailto:jojinn1709@gmail.com">jojinn1709@gmail.com</a></sub>
</p>
