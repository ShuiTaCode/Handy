# Vulkan performance on Windows

This fork starts from Handy 0.10.2 and keeps the MIT license and copyright notices in `LICENSE`.

## What was slow

Measurements on a Windows 11 laptop with an Intel Core i7-13650HX, Intel Raptor Lake-S integrated graphics, and an NVIDIA GeForce RTX 5070 Laptop GPU (8 GB, driver 592.15, Resizable BAR of 8192 MiB). The clip is the public Whisper sample `jfk.wav` (11.00 s, 16 kHz mono). The model is `whisper-large-v3-turbo-Q8_0.gguf`. Stock Handy 0.10.2 (`transcribe-cpp` 0.4.2) produced the reference sentence on every run.

| Run | Device actually bound | Load | Transcription times | Median of warm runs | RTF (best) |
| --- | --- | --- | --- | --- | --- |
| Explicit NVIDIA, index 1 | Vulkan1, RTX 5070 | 1122 ms | 8312, 196, 202, 200, 201 ms | 201 ms | 56.1x |
| Automatic | Vulkan1, RTX 5070 | 1230 ms | 271, 227, 209, 210, 216 ms | 210 ms | 52.6x |
| Explicit Intel iGPU, index 0 | Vulkan0, Intel Graphics | 976 ms | 20451 ms | 20451 ms | 0.54x |

The first NVIDIA run paid about 8.3 s to compile Vulkan pipelines. After that cache existed, a new process transcribed the same clip in about 0.21 s. NVIDIA VRAM during the fast runs was about 2.2 GB of 8151 MiB. The transcript matched the reference text.

The integrated GPU was about 100 times slower than a warm NVIDIA run (20.45 s versus 0.20 s) for the same audio and the same model. That is the practical size of the dual-GPU bug when Whisper lands on the iGPU.

On this machine, automatic selection in a fresh process already bound the RTX 5070. Issue [#2358](https://github.com/cjpais/Handy/issues/2358) is still real: `ggml-vulkan` remembered a device by enumeration index and later called `enumeratePhysicalDevices()` again. On Windows that order can change between registration and the first model load, so the log names the discrete GPU while the `VkDevice` is the iGPU. The created device was then cached until the process exited.

Issue [#2535](https://github.com/cjpais/Handy/issues/2535) is a different failure. Handy 0.10.2 ships `transcribe-cpp` 0.4.2, whose `ggml-vulkan` allocates the Whisper scratch buffer in the small host-visible BAR1 heap on GPUs without Resizable BAR. `transcribe-cpp` 0.5.0 and later include `ggml_vk_has_rebar` from ggml 1.0.0 ([transcribe.cpp PR 262](https://github.com/handy-computer/transcribe.cpp/pull/262)). This RTX 5070 already exposes an 8192 MiB BAR1, so that bug does not explain the timings above. The 0.5.1 dependency still carries the fix for GPUs that do not have Resizable BAR. Flash Attention stays at the Vulkan default. Turning it off was only a side effect that spilled the scratch buffer out of a tiny BAR1 heap.

`whisper-large-v3-turbo` with quant `Q8_0` is already the catalog default in 0.10.2. Weights stay on the selected device between runs (`device keeps weights in its own memory`). The model was not loaded at process start, and the default idle timeout unloads it after five minutes. History and the recording WAV were finished before the transcript was pasted.

## What this fork changes

- Handy depends on [ShuiTaCode/transcribe.cpp](https://github.com/ShuiTaCode/transcribe.cpp) revision `4890a2bb2e5b233f028858a5ce6a434f6fbeeb2f` (0.5.1 plus the device-handle fix). That revision is the ReBAR-aware ggml from 0.5.1, and it keeps the `VkPhysicalDevice` handles from the enumeration that assigned `device_indices`. Later lookups do not re-index a freshly enumerated list. Device creation logs the name and type that were actually opened: `ggml_vulkan: created device N from enumeration index M: <name> (discrete|integrated|...)`.
- If a discrete GPU is present and the request is automatic or an explicit discrete device, the worker refuses to run on the iGPU or CPU unless `HANDY_ALLOW_GPU_FALLBACK=1`. A missing stored GPU id is an error instead of a silent automatic choice. A GPU failure that still falls back to CPU is logged at error level.
- `preload_model_on_launch` (default true) loads the selected model at startup. `inference_warmup` (default true) then runs one second of silence through the encoder so pipeline compilation happens before the first dictation. Both increase startup GPU use and can be turned off in `settings_store.json`.
- The recording WAV and history entry are written after paste has been queued.

Upstream update checks point at `https://github.com/ShuiTaCode/Handy/releases/latest/download/latest.json` and updater artifacts are not generated here, so a Handy 0.10.2 update from `cjpais/Handy` cannot replace this build. `HANDY_DISABLE_UPDATER=1` remains an additional kill switch. The Windows installer is unsigned because the upstream Azure signing command is not available for this fork.

## Pull requests back upstream

Keep these separate from the fork-only packaging (version 0.10.3, updater endpoint, removed signing command):

1. `fix/vulkan-physical-device-identity` on `ShuiTaCode/transcribe.cpp`, against `handy-computer/transcribe.cpp`.
2. A Handy dependency bump to a `transcribe-cpp` release that contains that fix and the ReBAR detection already in 0.5.x.
3. The worker guard, startup preload, warmup, and paste-before-history changes, with the two new settings.

## Patched build

Same clip, model, and machine. Binary: Handy 0.10.3, `transcribe-cpp` 0.5.1 with revision `4890a2bb`.

| Run | Device log | Load | Transcription times | Median of warm runs | RTF (best) |
| --- | --- | --- | --- | --- | --- |
| Explicit NVIDIA, index 1 | `created device 1 from enumeration index 1: NVIDIA GeForce RTX 5070 Laptop GPU (discrete)` | 981 ms | 9405, 218, 217, 210, 231 ms | 217 ms | 52.4x |

The transcript was again the reference sentence. The warm median is 217 ms versus 201 ms on stock 0.10.2. That is the same performance band, not a further speedup of an already warm RTX 5070. The first run is still the Vulkan pipeline compile (9.4 s versus 8.3 s on the stock binary, a new shader cache). `inference_warmup` runs that compile at startup so a dictation afterwards uses the warm path. On the installed app the first launch warmed up in 9550 ms and the next launch, with the shader cache already filled, warmed up in 264 ms. Both launches created the discrete RTX 5070 device and kept the model loaded (`model_unload_timeout` set to never on this machine).

The iGPU measurement from the stock binary remains the large gap: 20.45 s versus about 0.21 s on the RTX 5070. Automatic selection bound the RTX 5070 in both builds. The new worker refuses an iGPU or CPU result when a discrete GPU was requested, unless `HANDY_ALLOW_GPU_FALLBACK=1`.

No tenfold improvement of the warm NVIDIA path was measured. The tenfold-or-larger gap on this PC is the iGPU path and the first-run pipeline compile, which this fork addresses directly.
