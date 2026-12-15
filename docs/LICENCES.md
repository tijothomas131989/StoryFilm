# Licence register

Every library, tool, model, voice and font goes here **before** it is added.
Rule from the brief: no GPL or non-commercial licences without asking the owner.

Checked on 13 Dec 2026 against crates.io and each project's own licence files.

## In the app (shipped inside the APK)

| Name | Version | Licence we use | Notes |
| --- | --- | --- | --- |
| Slint (`slint`, `i-slint-*`) | 1.19.1 | Slint Royalty-free 2.0 | Triple-licensed (GPL-3.0 / Royalty-free / commercial). We use the Royalty-free licence, which needs attribution: the app shows the "Made with Slint" panel (`AboutSlint`). Keep it. |
| Skia (`skia-safe`, `skia-bindings`) | 0.157.0 | MIT (bindings), BSD-3-Clause (Skia) | Pulled in by Slint's Android backend to draw the screen. |
| serde, serde_json | 1.0.230, 1.0.157 | MIT OR Apache-2.0 | JSON. |
| serde_path_to_error | 0.1.20 | MIT OR Apache-2.0 | Exact error paths in the shot script (`shots[2].camera.move`). |
| thiserror | 2.0.21 | MIT OR Apache-2.0 | Error types. |
| android-activity | 0.6.1 | MIT OR Apache-2.0 | Via Slint. NativeActivity glue. |
| jni, ndk | 0.22.4, 0.9.0 | MIT OR Apache-2.0 | Via Slint. |
| log, android_logger | 0.4.35, 0.15.1 | MIT OR Apache-2.0 | Logs to Android's logcat. |
| Kotlin standard library | 2.0.21 | Apache-2.0 | Kotlin shim. |
| LLVM libc++ (static, `c++_static`) | NDK r30 | Apache-2.0 WITH LLVM-exception | Linked into `libstoryfilm.so` by Skia's build, and into both engine libraries. |
| jni (direct use), ndk-context | 0.22.4, 0.1.1 | MIT OR Apache-2.0 | Rust calls `StoryFilmApp.bridge` in Kotlin. Both were already in the app via Slint. |
| libloading | 0.8.9 | ISC | Opens the engine libraries at run time. |
| sha2 (RustCrypto) with digest, block-buffer, crypto-common, hybrid-array, typenum, const-oid, cpufeatures, cfg-if | 0.11.3 (sha2) | MIT OR Apache-2.0 | Checks every model file's SHA-256 (model manager). |
| Android platform parts (MediaCodec, MediaMuxer, MediaExtractor, EGL/GLES 2, StaticLayout, VideoView, photo picker, FaceDetector, file and folder pickers (Storage Access Framework)) | in Android | Part of the phone's system | Video encoding, captions, playback, picking. Nothing added to the APK. |
| Phone system fonts (for captions) | on the phone | Mostly Noto (OFL-1.1) and Roboto (Apache-2.0) | Not shipped in the APK; the phone draws with its own fonts. Our own fonts come in stage 3. |
| llama.cpp (in `libsf_llm.so`) | v1.1.1, commit 1579b025 | MIT | Language engine, with its own ggml (MIT). |
| stable-diffusion.cpp (in `libsf_image.so`) | master-999f489 | MIT | Picture engine, with leejet's patched ggml (MIT). |
| sd.cpp third party, compiled in | as pinned | Oniguruma BSD-2-Clause; utf8proc MIT (+ Unicode data licence); darts-clone BSD-2-Clause; nlohmann/json MIT; stb public domain / MIT; miniz public domain (Unlicense); kuba--/zip MIT | Text tokenisers and file reading. Not used: httplib, libwebp, libwebm, cutlass. |

All other crates in the Android build were checked with `cargo tree -f '{l}'`:
they are MIT, Apache-2.0, BSD, ISC, Zlib, Unlicense or Unicode-3.0. None is
GPL-only or non-commercial.

## Build tools only (not shipped)

| Name | Version | Licence |
| --- | --- | --- |
| cargo-ndk | 4.1.2 | Apache-2.0 OR MIT |
| Android NDK | r30 (30.0.16248370) | Apache-2.0 and others (Android SDK terms) |
| Android Gradle Plugin | 8.13.0 | Apache-2.0 |
| Gradle | 8.13 | Apache-2.0 |
| slint-build | 1.19.1 | Slint Royalty-free 2.0 |
| reactivecircus/android-emulator-runner (GitHub Action) | v2 | Apache-2.0 |
| Android Emulator and system image (API 35, google_apis, x86_64) | from the SDK | Android SDK terms; used in CI only |
| actions/checkout, setup-java, cache, upload-artifact; gradle/actions | v4 | MIT |

## Assets

| Name | Licence | Notes |
| --- | --- | --- |
| StoryFilm icon (`assets/icon/`) | Owner's own image | Supplied by the owner. |
| Sample story "Ammu and the Paper Kite" (ml, hi, en) | Written for StoryFilm | No third-party text. |

## AI models (downloaded on the phone, not in the APK)

Pinned to an exact Hugging Face revision and SHA-256 in
`crates/domain/src/models.rs`. Licences checked on each model card.

| Model | File | Licence | Notes |
| --- | --- | --- | --- |
| Gemma 4 E2B instruct (Google) | gemma-4-E2B_q4_0-it.gguf, 3.35 GB | Apache-2.0 | Director candidate. |
| Qwen3 4B (Alibaba) | Qwen3-4B-Q4_K_M.gguf, 2.50 GB | Apache-2.0 | Director candidate, and the text reader of FLUX.2 klein and Z-Image. |
| FLUX.2 klein 4B (Black Forest Labs) | flux-2-klein-4b-Q4_0.gguf (leejet's GGUF), 2.46 GB; VAE 168 MB | Apache-2.0 | Picture candidate. |
| Z-Image Turbo (Alibaba Tongyi) | z_image_turbo-Q3_K.gguf (leejet's GGUF), 3.14 GB; FLUX.1 VAE 335 MB | Apache-2.0 | Picture candidate, off by default (large). The FLUX.1 VAE file is Apache-2.0 (from FLUX.1-schnell). |
| Realistic Vision 6.0 B1 (SG_161222) | Q8_0 GGUF (second-state), 1.77 GB | CreativeML OpenRAIL-M | Picture candidate. Commercial use allowed, with use rules (no illegal, harmful or deceptive use) that pass on to users; the repackager labels it Apache-2.0 by mistake. The owner approved it for testing only (2026-12-14). Ask again before version 1. |
| LCM-LoRA SD 1.5 (latent-consistency) | pytorch_lora_weights.safetensors, 135 MB | OpenRAIL++-M | Makes Realistic Vision fast (6 steps). Same kind of use rules. |
| Test-film photos (3 JPEGs in the test APK only, D29) | painted on the build machine with Realistic Vision 6 + LCM-LoRA, about 0.2 MB | Our own pictures, made under CreativeML OpenRAIL-M use rules | For the test film only (D26), like Realistic Vision itself (D17). |
| Qwen3.5 0.8B instruct (Alibaba) | Qwen3.5-0.8B-Q4_K_M.gguf (unsloth's GGUF), 533 MB | Apache-2.0 | Small director: reads the story; code rules direct. |
| Gemma 3 1B instruct (Google) | gemma-3-1b-it-Q4_0.gguf (unsloth's GGUF), 722 MB | Gemma Terms of Use | Director alternative. Not an open-source licence: commercial use and sharing are allowed, but Google's prohibited-use policy must be passed on to users, and Google may update it. Not GPL, not non-commercial. Check again before version 1. |
| AnimateDiff v2 motion module (guoyww) | mm_sd15_v2.safetensors (conrevo's half-size safetensors copy of mm_sd_v15_v2.ckpt), 909 MB | Apache-2.0 | Moves Realistic Vision pictures (motion test). conrevo's copy has no licence tag of its own; it is the same Apache-2.0 weights in another format, which Apache-2.0 allows. Chosen over the 1.8 GB original because it is half the size and not a pickle file. |
| TAESD tiny decoder (madebyollin) | diffusion_pytorch_model.safetensors from madebyollin/taesd, 9.8 MB | MIT | Turns the motion test's 16 frames into pictures about 9x faster than Realistic Vision's own decoder, with nearly the same picture. Downloads with the motion module. |
| AnimateDiff MotionLoRA, 6 camera moves (guoyww) | v2_lora_ZoomIn/ZoomOut/PanLeft/PanRight/TiltUp/TiltDown.ckpt, 77 MB each | Apache-2.0 | Camera moves for the v2 motion module. Pickle (.ckpt) files: stable-diffusion.cpp reads their tensors with its own reader and runs no code from them. conrevo's safetensors copies were tried and do not load (other weight names). |
| stories260K (test only) | ggml-org/models, 1.2 MB | MIT | Tiny model for CI tests. Never in the app. |

## Not added yet (needs a check first)

AI models, voices, fonts, OCR. Check each voice and model licence, not only
the engine's. Known traps: Piper (engine is GPL-3.0), Meta MMS-TTS
(non-commercial), Depth Anything V2 Base/Large/Giant (non-commercial; Small
is Apache-2.0).
