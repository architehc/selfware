# Pre-Bundled On-Device FunctionGemma Models (iOS)

Run `scripts/stage_bundled_functiongemma.sh --ios-only` to download, SHA-256 verify, and
stage `onnx-community/functiongemma-270m-it-ONNX-GQA` (as `functiongemma-270m-it-bundled.gguf`
or raw ONNX-GQA quartet) into this directory before building `SelfwareSubstrate.app`.

On first launch, `SubstrateAppCoordinator.stageBundledModelsIfPresent` clones staged files
into `Application Support/SelfwareSubstrate/models` via APFS clonefile (0 extra disk blocks)
so FunctionGemma 270M IT runs immediately with zero network download.

Large weight payloads (`*.gguf`, `*.onnx`, `*.onnx_data`, `tokenizer.json`, `config.json`)
are gitignored by design.
