# VoiceOperator Roadmap
Sequential, one milestone per chat. Milestone exit requires tests and updating both roadmap and AI_CONTEXT.md.

## Principles
Local-first/offline; Rust core; reuse selectively; preserve existing working code; accessibility-based controls before coordinate automation; ranked/clarified matches; confirm consequential actions and verify; scripted PowerShell code changes; planned tools require evaluation first.

## Status
- M1 Complete — Start Menu discovery and dynamic typed launching.
- M2 Complete — Dynamic voice application launching and safe catalog resolution.
- M3 Complete — Silence-based voice recording.
- M4 Complete — UFFS filename/metadata search integration.
- M5 Complete — Unified Windows application discovery and resolution.
- M6 In Progress — Unified natural-language normalization/entity/fuzzy resolver.
- M7 Planned — Intelligent file retrieval: extraction, lexical and semantic search.
- M8 Planned — File actions and multi-turn context.
- M9 Planned — Desktop accessibility/UI control.
- M10 Planned — Multi-step planning, safety and verification.
- M11 Planned — Reliability, offline packaging, diagnostics and release.

## M5 — Comprehensive application discovery (Complete)
Goal achieved with a unified Rust catalog and shared typed/semantic resolver.

- Sources: user/all-users Start Menu links (target only; shortcut arguments ignored); Get-StartApps (packaged/classic app names and AUMIDs); HKCU/HKLM App Paths; filtered, non-recursive PATH executables. PowerShell source errors are isolated; malformed/unavailable PowerShell output falls back to a native filtered PATH scan.
- Schema: stable AUMID/path identity, display and canonical names, executable-stem aliases, launch type/target, optional AUMID, and discovery sources. Deduplication is by AUMID or normalized canonical executable path; display-name-only merging is forbidden.
- Resolution: canonical and compact normalized exact names, exact aliases, then unique candidate-prefix matches only with at least three normalized characters. Longer queries do not resolve shorter names; canonical exact names outrank aliases; competing identities return ambiguity. Typed and semantic routing share this catalog API.
- Launch: direct process start for absolute existing `.exe` targets; Explorer `shell:AppsFolder\<AUMID>` for registered apps. Launch validation is separated and unit tested. No shell command is constructed and discovered shortcut arguments are not executed.
- Performance: one scan per application session, on a background thread while bridge and audio initialize. Baseline script execution was 9.56 s cold / 6.8 s warm with 712 entries. Hardened script returned 682 entries with zero source errors in 3.699 s inside an already-running PowerShell session; measurement scopes differ, so this is not a cold-start speedup claim. Non-application commands do not wait; dynamic app commands wait only if discovery remains pending. Actual wait duration is logged when at least 1 ms. No persistent cache or incremental watcher yet.
- Research: Funke MIT (Get-StartApps+AUMID, PATH, background indexing): https://github.com/klappstuhlpy/funke. Flow Launcher MIT (separate Win32/UWP providers, search cache, configurable source controls, bounded shell-link resolution): https://github.com/Flow-Launcher/Flow.Launcher. Both influenced architecture only; neither is a dependency and no implementation was copied.
- Verification: `cargo test` — 40 passed; `cargo check` and `git diff --check` passed. Live PowerShell returned 682 records with zero source errors. `winver.exe` spawned and its process was observed; Explorer accepted the Calculator AppsFolder request and `CalculatorApp` was observed. Neither UI was manually inspected.
- Limits: no persistent cache, periodic refresh, uninstall-registration or install-folder scan; PATH denylist can include developer tools; Start Menu arguments ignored; duplicate names across distinct identities stay ambiguous; launch UI was not manually verified.
- Original implementation commit: `d2e95c6` (`Add unified Windows application catalog`).
- Files: `src/discovery.rs`, `src/commands.rs`, `src/parser.rs`, `src/intent_bridge.rs`, `src/executor.rs`, `src/main.rs`, `AI_CONTEXT.md`, `ROADMAP.md`. No dependencies added.

## M5 hardening handoff (2026-12-01)

- Branch: `feature/m5-hardening`, based on `feature/unified-app-catalog` at `4a631276475db63a04c01fab7a8d9135b682a013`.
- Parser separates explicit filesystem navigation from application requests; unknown or ambiguous app requests no longer become path intents.
- Typed and semantic routes load the catalog only for dynamic app resolution.
- Registered IDs accept the observed Get-StartApps formats under bounded validation; packaged executable and AUMID records merge only on matching package family and canonical display name. Explorer dispatch reports a request sent rather than claiming confirmed app startup.
- Tests: 40 passed; cargo check passed. M6 was not started.
- Implementation commit: `9eefada81a628ffb3f9da78e6d4b16b452a7a664` (`Harden M5 application discovery and resolution`). Validation handoff commit: `f52ef9f`; hardening branch push succeeded to `origin/feature/m5-hardening`.

## M6 — Normalization/resolution
Retain existing router; normalize extensions and spoken variants (DOCX/PDF/XLSX/PPTX/TXT/CSV etc.), spoken letters, punctuation, aliases, fuzzy matches; separate entities; rank/explain confidence and clarify ambiguity. Regression corpus. Exit: consistent common variants and safe ambiguity handling.

### Phase 1 — Lossless normalization and entity foundation (Complete)

- Added `src/normalization.rs` with raw-preserving text views, an app-name-only compact view, request/action/entity types, and optional UTF-8 byte spans.
- Added bounded, entity-scoped parsing for written and spoken DOCX, PDF, XLSX, PPTX, TXT, CSV, JPG, and PNG extensions. Unsupported/malformed forms and paths are preserved unchanged.
- This phase adds no routing, app-match, launch, or clarification behavior. Python intent classification and safety filtering remain unchanged.
- Validation: 49 tests passed; `cargo check`, `git diff --check`, and formatting check of the new module passed. Workspace `cargo fmt --check` reports pre-existing formatting differences in unrelated Rust files, left untouched.
- M6 decisions approved: curated Rust-side aliases/variants; clarification can use candidate number or full name by voice or typing; unique prefixes require clarification; fuzzy matches are suggestions only; exact canonical and conflict-free curated alias matches may eventually launch.

### Phase 1.1 — Span-safety hardening (Complete)

- `TextSpan` now has private offsets and a source-validating constructor; entities and parsed requests validate that spans select their exact raw entity text.
- Filename entity derivation validates the containing span, uses checked offset arithmetic, and safe string access; malformed ranges return `SpanError` instead of panicking.
- Matching views are documented as comparison-only; raw text remains authoritative for paths and filenames.
- Written extensions with trailing whitespace are preserved unchanged; tests also cover uppercase spoken `DOT`, quoted literal text, malformed suffixes, mismatched sources, invalid UTF-8 boundaries, multibyte prefixes, and malformed internal ranges.
- Validation: 15 focused normalization tests and 55 total tests passed; cargo check, git diff check, and module rustfmt check passed. Workspace cargo fmt check still reports pre-existing drift in unrelated files.

### Phase 2A — Explainable app resolution (Complete)

- Added an explainable result while retaining `AppCatalog::resolve` as a compatibility wrapper, so parser and voice callers keep their existing result type and launch behavior.
- Evidence distinguishes canonical exact, compact exact, catalog alias (exact or compact), unique prefix, ambiguity, and no match. Each candidate retains its app, matched text, source/mechanism, original and normalized query, and deterministic rank. Ranks are not probabilities.
- Existing aliases are catalog-entry aliases, including executable stems. No curated alias values were added; the evidence model reserves a curated-alias source for the approved future Rust-side table.
- Canonical exact rank remains stronger than catalog aliases. Ambiguous outcomes retain tied best candidates and their evidence. Fuzzy matching and launch gating were not added.
- Validation: 24 focused discovery/resolver tests and 64 total tests passed; `cargo check`, `git diff --check`, and changed-module rustfmt check passed. Workspace `cargo fmt --check` still reports pre-existing drift in unrelated Rust modules. Existing user artifacts preserved; no commit or push.

Next: Phase 2B, integrate shared request/entity extraction and use resolver evidence for clarification policy after review.

### Phase 2B — Shared post-classification entity extraction (Complete)

- Added `src/request_processing.rs` for shared application, file-search, and explicit-path entity processing after each input path's existing intent detection.
- Typed parsing still owns fixed-command precedence, typed command recognition, and explicit-path precedence. The voice path still runs Whisper, Python classification, and Python safety filtering first; Rust then maps only approved intent IDs through the same shared application/file processors.
- App processing retains the original request, source-spanned application entity, and `MatchCandidate` evidence. Ambiguous candidates, not-found results, and extraction failures remain distinct in `ProcessingOutcome`; compatibility conversion to the existing `Intent` API is explicit in parser/bridge.
- File processing retains the original utterance and source-spanned filename/extension entities. Spoken extension conversion is bounded to the existing eight supported forms and only runs on an extracted filename entity; the prior voice forms `.doc`, `.xls`, and `.ppt` remain supported for compatibility. Arbitrary `dot` occurrences, literal filename text, internal punctuation, malformed extensions, and paths are preserved. For example, `report dot docs` remains literal instead of applying the old global `dot` substitution.
- Explicit file/folder path queries are represented as generic `FileSystemPath` entities and converted back to the existing path string only at the typed parser boundary. Launch dispatch, path dispatch, and file-search wildcard conventions remain in the existing executor.
- Known boundary: the compatibility `Intent` interface does not carry `ProcessedRequest` raw text or resolver evidence into execution/context. No clarification state, fuzzy matches, new aliases, or launch eligibility changes were added.
- Validation: 15 focused normalization tests, 15 parser tests, 10 intent-bridge tests, 24 discovery tests, and 7 shared-processing tests passed; `cargo test` passed all 72 tests; `cargo check`, `git diff --check`, and changed-file rustfmt checks passed. Workspace `cargo fmt --check` still reports pre-existing formatting drift in `audio.rs`, `context.rs`, `file_search.rs`, `registry.rs`, and `speech.rs`. Existing Phase 1/1.1 and Phase 2A changes and user artifacts remain present; no commit or push.

### Phase 2B.1 — Entity preservation hardening (Complete)

- Shared extraction records quote provenance. Quoted voice filenames and typed single/double-quoted filenames are not reinterpreted as spoken extensions; typed backticks retain the existing typed behavior.
- Voice file-type phrases use a distinct `FileTypeFilter` entity with the wildcard pattern held as normalized text. Raw source text and spans remain available.
- Terminal punctuation cleanup scans by Unicode character boundaries, including when multibyte whitespace precedes punctuation.
- Added regression coverage for quoted extension-like literals (including sentence punctuation after the closing quote), typed backticks, filter entity kinds, all eight core written/spoken extensions, and Unicode whitespace before punctuation. Validation: 12 shared-processing tests and all 77 tests passed; `cargo check`, `git diff --check`, and changed-module rustfmt checks passed. Workspace `cargo fmt --check` still reports existing formatting drift in `audio.rs`, `context.rs`, `file_search.rs`, `registry.rs`, and `speech.rs`; those files were left untouched. No routing/execution, Python, catalog, or launch behavior changes. No commit or push.

### Phase 3 — Clarification and file-result interaction (Implementation complete; Windows acceptance pending)

- Added `src/interaction.rs` as a local, deterministic pending-interaction controller. It retains the original processed application request, request source, resolver candidates and evidence, or a bounded file-result page. Voice replies are intercepted after transcription and before Python classification; typed replies use the same parser.
- Application selection accepts a bounded number/ordinal or a unique complete candidate name. Duplicate names require a number. “Yes,” arbitrary digits in a sentence, prefix matches and fuzzy matches cannot authorize a launch. Pending choices are consumed before dispatch, candidate identity/target is checked against the current catalog, and existing executor validation still runs. Cancellation, a new explicit request, and shutdown clear pending state.
- UFFS file search now passes extension filters to `--ext` and uses `--files-only` for extension-filtered searches. It searches the drives loaded by the local UFFS daemon (not necessarily every laptop location); the app does not configure roots or exclusions. Results are capped at 20 by default and 100 maximum, with one-row lookahead and a clear “more indexed matches may exist” notice. Invalid, malformed, stale, duplicate and mismatched rows are excluded. File/folder type, full path and file size are displayed. Selected paths are revalidated immediately before using the existing Explorer/open-file dispatch.
- Typed and voice file-type descriptions share the same Rust filter mapping. Polite app/file lead-ins use the shared extractor, so typed requests that supersede a pending clarification continue into normal typed routing. Search results are retained until selection, cancellation, a new independent request or shutdown. Search result selection accepts a bounded number/ordinal or a unique filename; duplicate names require a number.
- Resolver policies are integrated: canonical/compact exact and conflict-free aliases can execute; unique prefixes and multiple plausible candidates clarify; fuzzy results are suggestions only; no match is rejected without path fallback. Curated aliases only target canonical applications that exist in the M5 discovered catalog. Python intent definitions, threshold and safety filtering are unchanged. Whisper still provides a single transcript; no confidence or alternate hypotheses are available to this integration, so recovery is limited to deterministic Rust-side alias, extension and bounded fuzzy suggestion handling.
- Automated validation: `cargo test` — 97 passed, 1 ignored; ignored live UFFS search/extension-filter smoke test — 1 passed; `cargo check`, module-scoped rustfmt check, and `git diff --check` passed. `cargo fmt --check` remains blocked by formatting drift in unrelated/pre-existing `audio.rs`, `context.rs`, `registry.rs`, and `speech.rs`; changed Rust modules were checked individually. No Python files changed, so no Python test suite was run.
- Manual Windows acceptance remains required for real application launch and interactive voice/audio behavior. The manual checklist is: (1) “Open Notepad”; (2) “Open Chrome”; (3) request “Open the browser” and choose “number two”; (4) repeat and choose a unique full application name; (5) say “yes” and verify it only reprompts; (6) “Search for PDF files”; (7) “Show me all Word documents”; (8) “Find Excel spreadsheets”; (9) “Search for PowerPoint presentations”; (10) “Find CSV files”; (11) “Search for text files”; (12) inspect displayed names and paths; (13) “Open number 3”; (14) run a query yielding a unique filename and say its complete name; (15) remove/move a displayed file before selecting it and verify safe rejection; (16) say “cancel” during app clarification; (17) start a new request while results are pending; (18) test a mild app-name transcription error; (19) say gibberish and verify no action; (20) test “open calculator”, “open folder <existing-folder-path>”, and “open <existing-file-path>”. Voice tests require pressing Enter at the input prompt to record. These tests were not run in this unattended pass.
- Current scope/limitations: UFFS daemon indexing determines searchable roots and freshness; app-level search does not walk arbitrary disks or report every inaccessible location. Search is synchronous and has no cancellation/timeout. No real application was launched in this pass; no audio capture was run because it writes the protected recording/transcription artifacts. M6 remains In Progress until manual acceptance is reviewed.
- No dependencies added; no commit or push.

## M7 — Intelligent file retrieval
Evaluate Kensaku, Buscador, SemSearch, Tantivy, FastEmbed-rs, extraction libraries and format coverage (PDF/DOCX/TXT/Markdown/CSV/XLSX/PPTX). UFFS fallback; no Qdrant unless scale justifies it. Pipeline: candidate search, extraction/index, lexical, embeddings, hybrid rank, filters, explanations. Exit: meaningful content retrieval on agreed test corpus, including files with uninformative names.

## M8 — File actions/context
Open file/folder, preview/summarize, refer to prior results, track selection, confirm consequential operations and verify. Exit: dependable multi-turn workflows.

## M9 — Desktop accessibility/control
Evaluate xa11y and native UI Automation via windows-rs; active-window, tree, labels/roles, focus/click/type/select/scroll and verification; OCR/vision fallback only as needed; bounded initial workflows. Exit: repeatable verified workflows in selected apps.

## M10 — Planning/safety
Structured plans and state, risk classification, confirmation, stepwise execution, observable verification, stop/recovery and local configurable logs. Exit: bounded multi-app tasks executed safely.

## M11 — Productization
Portable setup, dependency/model management, offline verification, configuration/privacy, diagnostics, benchmarks/regression, startup recovery, Windows compatibility, packaging/docs. Exit: reproducible release.

## Handoff protocol
Run and report tests honestly; document files, decisions and limitations; update statuses and AI_CONTEXT.md with current commit and next step; commit/push only with explicit agreement. Next chat: read both docs, inspect Git status and actual code.

## Next action
Run and review the manual Windows acceptance checklist above. If accepted, close M6; then begin M7 content retrieval planning. M6 remains in progress until that acceptance is complete.

## ASR replacement handoff (2026-12-03; M6 acceptance still pending)

This section supersedes the earlier remediation snapshot below that says Whisper remains active. The runtime now uses the Rust `sherpa-onnx 2.0.3` API with the English-only NVIDIA Parakeet TDT v2 int8 model. The model is stored separately at `D:\VoiceOperator\models\parakeet-v2-en` (661,293,262 bytes); `VOICEOPERATOR_ASR_MODEL_DIR` overrides the default. The model is CC-BY-4.0 and needs attribution if redistributed. The release executable measured 20,380,672 bytes; static inference libraries link into it, but model files are still required alongside it. `--transcribe-file <mono-16k-wav>` exercises the same in-process recognizer.

Evidence on this Windows Ryzen 5 5600H / 24 GB RAM machine: the existing 7.152-second `data/whisper_input.wav` yielded the exact reference `Find front dot docs` in both debug and release binaries. Cold model load was 2.65–3.0 seconds and decode 0.49–0.58 seconds. On 10 synthetic 16 kHz mono Windows SAPI commands, token WER was 2/31 (6.5%); `five` became `5`, and a `dot docs` boundary was rendered with punctuation. A separate `Find front dot docs` utterance became `Find front.docs.`; this remains a literal filename search with no inferred extension. `Open front dot docs` became `Open front.docs`, so it does not count as a successful supported file request and must be rejected/literal under existing rules. The batch test peaked at 815 MB working set and ~4.6 logical CPU cores. CPU provider only; GPU was not tested. This is promising measured evidence, not final microphone acceptance.

Other open-source ASR candidates tested on the same machine/corpus: Moonshine v2 English tiny/small/medium (model sizes 45.4/142.5/269.3 MB), quantized Wav2Vec2 base-960h ONNX (95.2 MB), and sherpa-onnx NeMo CTC Conformer Small (46.4 MB) failed one or more saved-clip/command proper-name checks. Earlier sherpa Zipformer and Vosk findings are in the dated comprehensive-remediation section below. These results apply only to the tested models and short corpus. `whisper.cpp` and `faster-whisper` remain possible runtime comparisons, but both use Whisper model families; they may change speed/package tradeoffs, not inherently fix the observed proper-name recognition. Candidate upstreams: [sherpa-onnx](https://github.com/k2-fsa/sherpa-onnx), [Moonshine](https://github.com/moonshine-ai/moonshine), [whisper.cpp](https://github.com/ggml-org/whisper.cpp), [faster-whisper](https://github.com/guillaumekln/faster-whisper), [Parakeet model card](https://huggingface.co/csukuangfj/sherpa-onnx-nemo-parakeet-tdt-0.6b-v2-int8/tree/main).

For later milestones, keep tool choices modular: [Tantivy](https://github.com/quickwit-oss/tantivy) is a Rust embedded full-text index candidate for M7, to compare with UFFS and SQLite FTS5; PDF/Office extraction should be independently benchmarked. For M9, begin with Windows UI Automation through [windows-rs](https://github.com/microsoft/windows-rs), and evaluate [xa11y](https://github.com/xa11y/xa11y) on the target Windows apps before adopting it. These are research candidates, not dependencies or architecture decisions. sherpa-onnx also exposes VAD, but evaluate it only if microphone acceptance shows a concrete segmentation need.

Latest recorded automated validation after the ASR integration: 103 tests passed, 0 failed, 1 ignored; `cargo check`, module-scoped rustfmt, and `git diff --check` passed. The linker emitted MSVC `LNK4098` (`LIBCMT` default library conflict) during the test link; inspect before packaging. Integrated WAV transcription and read-only `--audio-info`/`--apps Brave` diagnostics ran. Real microphone recording, app launches, interactive clarification, file selection/open, and stale-file rejection remain outstanding. Keep M6 In Progress pending user-reviewed Windows acceptance. No Python source changed for the ASR integration; no commit or push.

## Microphone, Parakeet ASR, and execution remediation (2026-12-03)

### Implemented

- Fixed startup and routing lifecycle in `src/main.rs`: the program starts `Ready` and microphone capture only begins after a blank Enter at the idle prompt. Typed commands no longer cause an automatic capture afterward. The console reports `Initializing`, `Listening` only after stream start, `Processing`, `Error`, and `Ready` transitions. Empty ASR results are not routed.
- Improved `src/audio.rs`: `--audio-info` shows exact device names, default marker, sample format, rate and channels. `VOICEOPERATOR_INPUT_DEVICE` chooses an exact listed name; unknown names return an error without falling back. Capture reports stream-open status, sample arrival/count, capture duration, whole and per-window RMS/peak, observed queue occupancy, drops, callback errors and silence termination. No-sample, low-energy (RMS below 0.003 or peak below 0.005), drop, callback-error, resample/write failures are rejected before ASR and routing. Captures remain unique temporary WAV files and never target `data/` artifacts.
- Added synthetic signal coverage: F32/F64 and signed/unsigned sample conversion, stereo downmix, non-finite/clamped samples, signal RMS/peak/count, silence rejection, constant-level duration at 8/16/44.1/48/96 kHz, 440 Hz retention at 48→16 kHz, and a WAV round trip verifying mono/16 kHz/16-bit/count/RMS.
- Investigated `LNK4098`. `sherpa-onnx-sys 2.0.3` defaults to Windows archive `win-x64-static-MT-Release-lib`; parsed COFF `.drectve` sections confirmed multiple objects, including `sherpa-onnx-core.lib` and `onnxruntime.lib`, specify `/DEFAULTLIB:LIBCMT` and `RuntimeLibrary=MT_StaticRelease`, conflicting with Rust/MSVC CRT linkage. Changed only the dependency feature to supported `shared` mode. `cargo test` and release linking no longer emit LNK4098. The shared release build copies `onnxruntime.dll`, `onnxruntime_providers_shared.dll`, `sherpa-onnx-c-api.dll`, and `sherpa-onnx-cxx-api.dll` beside the executable. Portable deployments must bundle these four DLLs and the separate Parakeet model (about 661 MB).

### Verified evidence and acceptance limits

- System-default `Headset Microphone (Realtek(R) Audio)`, F32/48 kHz/stereo: a prior explicit capture contained 125,280 mono frames/2.61 s, RMS 0.000001, peak 0.000017, zero drops and zero callback errors. It was effectively silent and rejected before WAV/ASR. A later default capture had 125,280 samples/2.61 s, RMS 0.000209, peak 0.005440, zero drops and one `A buffer underrun or overrun occurred` callback error; it was rejected before ASR.
- Explicitly selected `Microphone Array (AMD Audio Device)`, F32/48 kHz/stereo: 173,056 mono frames/3.61 s, whole RMS 0.002154, peak 0.025468, zero dropped samples, one buffer underrun/overrun callback error. It was rejected before WAV writing, ASR, or command routing. These diagnostics did not include a person speaking. The exact Windows cause is unknown; check microphone privacy, mute/input gain and physical/device routing with the user present. The default headset is not the only device tested.
- The 7.152-second saved speech recording is verified PCM: mono, 16 kHz, 16-bit, RMS 0.037403, peak 0.667694. Integrated release Parakeet TDT v2 int8 returned the exact `Find front dot docs` in 3.63 s including cold load. A Windows SAPI 16 kHz mono `Open calculator` fixture returned `Open calculator.` in the integrated debug recognizer (3.41 s). Model config: CPU provider, 6 threads, greedy search; model footprint 661,293,262 bytes. GPU not tested.
- After the shared-runtime rebuild, serial release `--transcribe-file` checks repeated both results: saved recording `Find front dot docs` (4.80 s) and SAPI `Open calculator.` (3.74 s), including process/model initialization. These total latencies varied between runs; both transcripts were exact.
- With the release binary the app started at `Ready (microphone idle)` and exited without recording. A typed `open calculator` launched Calculator (CalculatorApp and a Calculator window observed); typed `open chrome` dynamically launched Chrome. Typed `open brave` displayed two catalog identities and did not launch either. Typed `find csv files` searched an isolated temporary root via bounded local fallback, displayed the generated CSV, and selection `1` opened that exact CSV in Excel. These prove typed routing/execution and file open, not voice acceptance.
- A generated fixture remains open in Excel: `D:\temp\VoiceOperatorE2E-062ff4f12fbd462f9f3041e2f6a81c00\voiceoperator-check.csv` (one row, test-only content). An attempt to close/delete the generated fixture was blocked by automatic review with `blocked by policy`; it was not deleted. No protected project recordings were touched.

### Validation and remaining work

- `cargo test -q`: 107 passed, 0 failed, 1 ignored; `cargo check`: passed; release build: passed without LNK4098; targeted rustfmt check for `src/audio.rs`, `src/main.rs`, `src/speech.rs`: passed; `git diff --check`: passed (line-ending warnings only).
- No human speech was captured from either input. Therefore no microphone transcript entered `IntentBridge`, and no spoken Windows command was executed. M6 acceptance remains open. Manual acceptance: set `VOICEOPERATOR_INPUT_DEVICE` if needed from `--audio-info`; launch `target\release\voice_operator.exe`; wait for `Ready (microphone idle)`; press Enter once; speak one clear command such as `Open Calculator`; confirm nonzero audio levels, zero stream errors/drops, transcript, route result, and exactly one Calculator launch. Then test voice `Find CSV files`, choose an actual displayed result, and confirm the opened path. Repeat after resolving input privacy/gain/device and CPAL errors. Preserve `data/test_recording.wav`, `data/transcription.txt`, and `data/whisper_input.wav`.

No Python routing, discovery architecture, parser rules, file-search policies, or executor code changed in this remediation. No commit or push.

## Comprehensive remediation work (2026-12-03; M6 remains In Progress)

### Implemented in this worktree

- Replaced the Python intent-router runtime bridge with deterministic Rust routing. Voice transcripts now enter the same parser, application resolver, file entity processing, clarification state and execution validation as typed requests. Classifier labels cannot map directly to `open_notepad`, `open_calculator` or `open_explorer`; fixed applications require explicit matching commands. Unsupported/negated commands are rejected, unknown app names do not fall through to paths, and malformed `Open … dot dots` is rejected before catalog lookup.
- File requests `Find PDF files named invoice`, `Find the Word document named Frank`, and equivalent typed forms now retain separate file-type and filename entities and pass an extension filter plus a name pattern. `Open front.pdf` and bounded spoken extensions become file searches; malformed spoken extension text does not launch an app. The exact “Find CSV finds” voice transcript prompts clarification without correction; “CSV findings” and “CS3 Fighting” do not become CSV extension filters.
- Rebuilt CPAL capture around an `rtrb` bounded single-producer/single-consumer queue. The callback performs sample conversion, channel downmix and bounded pushes only; sample buffering, RMS checks and WAV creation occur on the consumer thread. A 32-tap windowed-sinc resampler produces mono 16 kHz PCM. Captured WAV and recognizer text use unique temporary paths, and the caller removes the WAV; no normal capture writes the three existing `data/*.wav`/transcript artifacts.
- Added `--audio-info` for device/configuration inspection and `--apps [query]` for catalog diagnostics. The local Windows default input reports Headset Microphone (Realtek(R) Audio), F32, 48,000 Hz, 2 channels. Live catalog inspection found 592 entries and two exact Brave records: AUMID `Brave` from `start_apps` and `C:\Program Files\BraveSoftware\Brave-Browser\Application\brave.exe` from `start_menu`/`app_paths`. `Brave` therefore remains an explicit ambiguity with selectable targets; no target is guessed.
- File search reports the actual coverage scope, filters specific Windows temporary/prefetch/Recycle Bin/Windows Error Reporting noise, and offers “show more” by querying the existing index again with a larger bounded result limit. When UFFS is missing or returns an error, a capped scanner searches the configured `VOICEOPERATOR_SEARCH_ROOTS` or existing Desktop/Documents/Downloads/Pictures/Music/Videos/OneDrive folders. It reports the scanned paths and cap status. This fallback is not whole-machine coverage and UFFS indexing/service behavior is not migrated.

### ASR evaluation and unresolved replacement

- Current offline model artifacts on this machine are Whisper `ggml-tiny.en.bin` (77,704,715 bytes) and `ggml-base.en.bin` (147,964,211 bytes). The current base model uses `whisper-cli.exe`; runtime remains external and paths are now configurable. This does not meet the final portable no-Whisper goal. Whisper removal is intentionally deferred until another recognizer is demonstrated to work.
- On the saved short command sample, tiny.en and base.en both returned `Find front dot dots`; observed end-to-end times were 1.463 s and 1.952 s respectively on the Ryzen 5 5600H using 6 CPU threads. Existing `data/transcription.txt` holds the user reference transcript `Find front dot docs.`
- Sherpa-ONNX English Zipformer 20M int8 returned `INED FRANT DOT DOS` (load 1.093 s, decode 0.261 s, total 1.365 s); the larger 2023-06-26 English int8 model returned `WHINE LEARNED DOT GOS` (load 3.509 s, decode 0.539 s, total 4.063 s). Both were CPU tests and failed the accuracy gate on this sample. The evaluation executable was 19,113,472 bytes; upstream Windows static runtime archive was 127,590,743 bytes compressed. No GPU acceleration or memory/CPU utilization measurement was established. No sherpa dependency/model was added to the project.
- Upstream sherpa docs describe Moonshine v1 as English-only; its tiny int8 model’s unpacked assets total about 242,160 KB, larger than current base.en, and it was not selected. Vosk `vosk-model-small-en-us-0.15` is an English-only 40 MB archive / 70,898,967-byte unpacked model. On the saved short command recording, unconstrained Vosk produced `find for and dog dogs` (model load 0.450 s, decode 1.074 s); this failed the reference `Find front dot docs.`. A narrow grammar containing `find front dot docs` produced that exact phrase (load 0.427 s, decode 0.182 s), but such forced grammar output has not demonstrated rejection of unrelated speech and cannot safely authorize commands. The v0.3.45 Windows runtime archive is 14,882,445 bytes compressed; its DLL set totals 54,040,350 bytes, and the evaluation executable was 294,912 bytes. Peak working set was 151,826,432 bytes; process CPU time was 1.781 s for this short sample. Vosk is slightly smaller in combined expanded model+DLL footprint than Whisper base.en plus its measured runtime DLLs, but unconstrained recognition failed and it requires several native DLLs. No replacement model met the evidence bar, so the application keeps Whisper with no silent fallback to another recognizer. Official model list: https://github.com/alphacep/vosk-space/blob/master/models.md. Runtime release: https://github.com/alphacep/vosk-api/releases/tag/v0.3.45.

### Validation and outstanding Windows acceptance

- `cargo check`: passed.
- `cargo test`: 100 passed, 0 failed, 1 ignored (live UFFS daemon/index test).
- `rustfmt --edition 2024 --check --config skip_children=true` on intentionally changed Rust modules: passed.
- `git diff --check`: passed.
- Windows diagnostics: `cargo run -- --audio-info` showed the actual default device/config; `cargo run -- --apps Brave` showed the two live Brave candidates and exact-match ambiguity. UFFS `--status` was stopped before the direct CLI query; that query returned a Windows Prefetch row and auto-started the daemon. `uffs --daemon status` then reported 3 loaded drives / 2,814,741 records but did not name the drive letters. The daemon was stopped afterward to restore its initial state. The observation led to the noise filter and fallback behavior. No app was launched and no file was opened in this work.
- Manual acceptance remains outstanding for recording speech on the actual microphone (checking stream errors/drops), Whisper transcript and end-to-end command action, explicit Notepad/Calculator and dynamic Chrome/Brave selection, typed/voice file search and result expansion, stale-file rejection and opening the correct selected file. Run `cargo run -- --audio-info` first. Then run `cargo run`, press ENTER for voice capture, speak a single clear command, and record the reported device/config, dropped-frame/error counts, transcription latency/text, route evidence and action. For app catalog detail use `cargo run -- --apps Brave`; test `Open Brave` and select a displayed candidate by number, then confirm the actual launched application. For file tests use a known existing PDF and CSV in a displayed search scope; search by type/name, exercise `show more`, select a displayed number, and verify the exact path opened. Do not mark M6 complete until this review succeeds.

Current branch/HEAD are `feature/m5-hardening` / `c1b160169b9eb413660831969334d8aa20167218`, upstream synchronized before the changes in this handoff. Existing working-tree changes remain present. SHA-256 remains `0DAE73E0322ABE6D30680AA6F2134FBC3528D101C9687B1BCF76D2ECF61107BF` for `data/test_recording.wav` and `58533354840793C4885990E785BD72765799082B590977AF4403320060131A0F` for `data/transcription.txt`; `data/whisper_input.wav` also existed before changes and was not an output target. No commit, merge or push was performed. New dependency: `rtrb 0.4.1` (MIT OR Apache-2.0), used only for bounded real-time audio capture.

## Microphone stream underrun/overrun remediation (2026-12-04)

### Diagnosis

The user reports healthy spoken levels and successful sessions, alongside intermittent 1–5 errors reading `A buffer underrun or overrun occurred.` CPAL 0.18.2's Windows WASAPI `process_input` checks `AUDCLNT_BUFFERFLAGS_DATA_DISCONTINUITY` and emits `ErrorKind::Xrun` when Windows signals a discontinuity. That is an endpoint/backend event and can occur even when VoiceOperator's ring dropped zero samples. The prior error handler called `eprintln!`; CPAL's `try_emit_error` invokes it synchronously from this WASAPI processing path, so console output could delay subsequent capture work. CPAL's WASAPI `run_input` attempts thread promotion only with its `realtime` feature, which was previously disabled. These are plausible contributing causes; the exact headset/Windows trigger is not proven until live retest.

The app ring is a bounded SPSC queue holding 30 seconds of mono samples (1.44 million at 48 kHz); the consumer polls every 100 ms. Normal polling is unlikely to explain a short WASAPI discontinuity, although a long consumer stall can fill the ring and is counted separately. The WASAPI default buffer configuration was retained because evidence did not establish that it was too small; no arbitrary buffer increase was made.

### IMPLEMENTED

- Enabled CPAL's built-in `realtime` feature so its WASAPI capture thread attempts real-time promotion and CPAL's fallback.
- Removed synchronous formatting/output from the stream error callback. It now records atomic total/error-class/Xrun counts; diagnostics print after stream shutdown. Any reported CPAL error or application sample drop still rejects the recording before routing.
- Added callback buffer frame min/max, callback count, and maximum measured processing time. Separated CPAL/Xrun counts from queue drops.
- Fixed maximum queue occupancy to report `capacity - Consumer::slots()` because `slots()` is free capacity.
- Added tests for exact full-ring behavior, FIFO, 100,000 concurrent transfers without loss/reorder, post-producer drain, and callback metrics.

### VERIFIED

- Focused audio tests: 11 passed.
- `cargo test`: 111 passed, 0 failed, 1 existing ignored.
- `cargo check`, `cargo build --release`, and `git diff --check`: passed.
- The feature resolved CPAL's optional `audio_thread_priority` crate and its `mach2` support crate into `Cargo.lock`; no direct dependency was added. No live microphone capture occurred in this pass, so physical reliability is not verified.

### OUTSTANDING

Run at least 10 live speech recordings on `Headset Microphone (Realtek(R) Audio)`. Record CPAL errors/Xruns, app drops, maximum queue occupancy/capacity, callback frame min/max and longest callback time, whole-capture RMS/peak, transcript, action, and return to Ready after each recording. If XRuns persist while the ring remains clear and callback timing remains below observed input buffer periods, investigate the Windows endpoint/device driver/scheduling path with those measurements. Do not suppress stream errors. M6 remains In Progress until this physical acceptance is reviewed.

This remediation changed `Cargo.toml`, `Cargo.lock`, `src/audio.rs`, `CODEX_START_HERE.md`, `AI_CONTEXT.md`, and `ROADMAP.md`. All other pre-existing dirty files and user artifacts remain present. No commit, branch change, merge, or push was made.
