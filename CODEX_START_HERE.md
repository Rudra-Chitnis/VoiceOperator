# VoiceOperator — Codex Start Here

## Current state — 2026-12-04: microphone stream reliability

This current status supersedes the earlier microphone snapshot below. The user reports healthy intelligible speech and successful transcription/actions on some Realtek headset sessions, with 1–5 CPAL `Xrun` errors in other sessions. This points to a Windows/WASAPI stream discontinuity, not silence or proof of VoiceOperator queue loss. The detailed request text was available; there was no separate raw log attachment.

- **IMPLEMENTED:** Enabled CPAL 0.18.2's built-in `realtime` feature, which attempts audio-thread promotion with CPAL's fallback. In `src/audio.rs`, the error callback now only updates atomics; diagnostics after capture separate CPAL Xruns from app queue drops, retain the first error class, record callback frame min/max and maximum processing time, and report actual queue occupancy (`capacity - Consumer::slots()`). The bounded 30-second queue, sample conversion, ASR, and routing were retained. No arbitrary buffer increase was made.
- **VERIFIED:** 11 focused audio tests passed, including 100,000 concurrent FIFO samples without loss/reordering, explicit capacity overflow, shutdown draining, and callback metrics. Full `cargo test`: 111 passed, 0 failed, 1 existing ignored. `cargo check`, release build, and `git diff --check` passed. These verify code/build behavior only, not a physical microphone.
- **OUTSTANDING:** Repeat live speech recordings with `Headset Microphone (Realtek(R) Audio)` and record error/Xrun counts, queue drops/occupancy, callback frame range/time, transcript and resulting action. Do not claim hardware reliability until repeated physical tests pass. M6 remains **In Progress**.
- CPAL's built-in feature brought its optional `audio_thread_priority` dependency and its `mach2` support crate into `Cargo.lock`; no direct dependency was added. No commit or push.

Read this file, then `AI_CONTEXT.md` and `ROADMAP.md` before changing the project. Verify Git state first and preserve every existing working-tree change and user artifact. The local context document named `VoiceOperator_Project_Context_and_Roadmap.md` was not found under `D:\VoiceOperator` during the 2026-12-03 recovery; do not treat it as read.

## Product and constraints

VoiceOperator is a local-first Windows voice assistant written in Rust. It routes typed and transcribed requests through shared parsing, resolves apps from the local discovered catalog, searches files locally, and applies bounded clarification and execution checks. Keep actions offline, evidence-based, and safe. Do not guess an app launch, rewrite an unknown app into a path, or alter user recordings/transcripts. No cloud service is part of the design.

## Current state — 2026-12-03

- Branch `feature/m5-hardening`, HEAD `c1b160169b9eb413660831969334d8aa20167218`, upstream `origin/feature/m5-hardening` was synchronized before the current uncommitted work.
- The worktree contains pre-existing M6/product changes plus current ASR integration. Do not reset, clean, stash, switch branches, or overwrite changes. No commit or push has been made.
- Active ASR is native Rust `sherpa-onnx 2.0.3` with English NVIDIA Parakeet TDT v2 int8. The separate model is ~661 MB at `D:\VoiceOperator\models\parakeet-v2-en`; the Rust binding defaults to shared native runtime DLLs copied beside the built executable. The EXE, four runtime DLLs, and model must ship together. The model is CC-BY-4.0 and needs attribution on redistribution.
- Verified speech files: the preserved 7.152-second command WAV transcribes exactly to `Find front dot docs`; Windows SAPI command audio `cmd03.wav` transcribes to `Open calculator.`. The small 10-command SAPI set had 2 token edits / 31 words (6.5% WER); `Open front dot docs` became `Open front.docs` and must remain rejected/literal.
- Startup is now idle until the user presses blank Enter. Explicit capture attempts on the system-default headset and the selected AMD microphone array received near-silent/no-intentional speech; one attempt per device reported a CPAL buffer underrun/overrun. Both were rejected before WAV writing, ASR, or command routing. Device/input cause is not yet isolated. See the latest microphone acceptance section in `ROADMAP.md`.
- Typed Rust routing started Calculator and dynamically resolved Chrome. Typed `Open Brave` produced its two-candidate clarification and no target was launched. Typed `Find CSV files` used the bounded local fallback, selected a disposable CSV fixture, and opened it in Excel. These are component/typed acceptance checks, not microphone-to-action proof.
- The disposable acceptance file remains open in Excel at `D:\temp\VoiceOperatorE2E-062ff4f12fbd462f9f3041e2f6a81c00\voiceoperator-check.csv`; cleanup was blocked by automatic review (`blocked by policy`). It contains only the generated test row `fixture,1`; no project or protected user artifact was involved.
- Latest automated validation: 107 passed, 0 failed, 1 ignored; `cargo check`, targeted rustfmt, release build, and `git diff --check` passed. The LNK4098 source was multiple sherpa/ONNX static-MT archive objects (including `sherpa-onnx-core.lib` and `onnxruntime.lib`) with `/DEFAULTLIB:LIBCMT` and `RuntimeLibrary=MT_StaticRelease`; the supported shared feature removed it. Bundle four sherpa/ONNX runtime DLLs with releases. M6 remains **In Progress** because a real spoken command and voice-driven file selection remain unverified.

## Open-source tools to consider

- ASR: `sherpa-onnx` is already the chosen in-process offline runtime. Measured alternatives Moonshine v2 tiny/small/medium, quantized Wav2Vec2, and sherpa NeMo CTC failed this machine’s small command corpus; do not label them universally inferior. Revisit only with a representative captured corpus and the same latency/memory/accuracy gates. `whisper.cpp` and `faster-whisper` are useful alternate Whisper runtimes, but changing runtime alone does not solve the measured proper-name error.
- M7 retrieval: evaluate embedded Rust Tantivy for lexical indexing, against current UFFS and simpler SQLite FTS5; keep extraction (PDF, Office, text) and indexing choices independently replaceable. No server or cloud index is required.
- M9 desktop control: start with Microsoft `windows-rs` bindings to Windows UI Automation. Evaluate `xa11y` as an existing cross-platform accessibility driver before building selectors and action plumbing in-house; prove it against target Windows applications and accessibility trees first.
- VAD can be evaluated later through the existing sherpa ecosystem if real-microphone testing shows silence trimming or segmentation is needed. Avoid adding tools merely because they are available.

These are candidates, not adopted dependencies. Check project health, Windows support, license, offline behavior, maintenance, dependency footprint, and end-to-end usefulness before adoption. Research links and phase scope are recorded in `ROADMAP.md`.

## Safe next action

Check the live Windows microphone route, Windows privacy/gain settings, and stream errors with the user present. Launch `target\release\voice_operator.exe`, press Enter only after the ready prompt, and say “Open Calculator”. For another device, set `VOICEOPERATOR_INPUT_DEVICE` to the exact name printed by `--audio-info`. Record transcript and action evidence; do not overwrite `data/test_recording.wav`, `data/transcription.txt`, or `data/whisper_input.wav`.
