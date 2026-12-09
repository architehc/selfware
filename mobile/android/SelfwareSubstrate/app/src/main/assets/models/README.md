# Pre-Bundled On-Device FunctionGemma Models (Android)

Run `scripts/stage_bundled_functiongemma.sh --android-only` to download, SHA-256 verify, and
stage `onnx-community/functiongemma-270m-it-ONNX-GQA` (`q8_0` 238.05 MiB zero-loss for Play
Asset Delivery `install-time` packs, or `q4_0` 158.05 MiB for standalone `<200 MB` APK/AAB)
into this directory before running `./gradlew assembleDebug` / `bundleRelease`.

`build.gradle.kts` disables compression (`noCompress += listOf("gguf", "onnx", "onnx_data")`)
and `MainActivity.stageBundledModelsFromAssetsIfPresent` atomically extracts staged payloads
into `noBackupFilesDir/models/` on first launch.

Large weight payloads (`*.gguf`, `*.onnx`, `*.onnx_data`, `tokenizer.json`, `config.json`)
are gitignored by design.
