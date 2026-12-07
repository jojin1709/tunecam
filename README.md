# TuneCam

Developed by **JOJIN JOHN**.

100% offline mobile photo-enhancement app built with **Flutter** (UI) and **Rust** (multi-threaded image-processing engine via `flutter_rust_bridge`).

## Features
- **Live Camera & Gallery Import:** Dark-mode viewfinder (`camera`) and gallery picker (`image_picker`).
- **Face-Safe Offline Rust Engine (`rust_lib_tunecam`):**
  1. EXIF orientation correction (`kamadak-exif`)
  2. 4096px longest-edge memory protection cap
  3. Adaptive luminance histogram exposure analysis
  4. Luminance-only 8x8 tiled CLAHE
  5. Feathered YCbCr skin-tone mask (Gaussian-blurred)
  6. Edge-thresholded unsharp mask with shadow & skin guards
  7. Tunable studio presets (**Natural**, **Warm Portrait**, **Punchy**) + intensity slider
- **Interactive Before/After & Export:** Split comparison slider and one-tap **Save** to gallery (`gal`).

## Phone Testing Setup (Windows)
1. Install Flutter SDK (and Android Studio / Android SDK + NDK for compiling Rust to Android) and `flutter_rust_bridge_codegen`:
   ```powershell
   cargo install flutter_rust_bridge_codegen --version 2.7.0
   ```
2. Generate the missing native `android/` and `ios/` platform files without overwriting `lib/`, `rust/`, `AndroidManifest.xml`, or `Info.plist`:
   - Back up `android/app/src/main/AndroidManifest.xml` and `ios/Runner/Info.plist` (or restore them via `git checkout` after), then run:
   ```powershell
   Copy-Item android\app\src\main\AndroidManifest.xml $env:TEMP\AndroidManifest.xml.bak
   Copy-Item ios\Runner\Info.plist $env:TEMP\Info.plist.bak
   flutter create . --project-name tunecam --platforms=android,ios
   Copy-Item $env:TEMP\AndroidManifest.xml.bak android\app\src\main\AndroidManifest.xml -Force
   Copy-Item $env:TEMP\Info.plist.bak ios\Runner\Info.plist -Force
   ```
   *(Note: `flutter create .` never overwrites existing `lib/` or `rust/` files, but backing up `AndroidManifest.xml` and `Info.plist` ensures our custom camera & gallery permissions are preserved.)*
3. Fetch packages and generate live Dart <-> Rust FFI bindings:
   ```powershell
   flutter pub get
   flutter_rust_bridge_codegen generate
   ```
4. Connect your Android phone with **USB Debugging** enabled and run:
   ```powershell
   flutter devices
   flutter run
   ```
