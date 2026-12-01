# VoiceOperator Persistent Context
Read this and ROADMAP.md before project work; update both at milestone handoff.

## Goal
Local-first/offline-capable Windows voice assistant, Rust core, natural-language voice control, application discovery/launch, intelligent file retrieval, desktop automation with safety and verification.

## Working agreement
- One milestone/chat, sequentially.
- Inspect actual code, docs and Git state before proposing edits.
- User runs PowerShell; provide scripted changes, not manual line-edit instructions.
- Preserve files/artifacts; avoid destructive Git commands or blind staging.
- Commit/push only with explicit agreement and verified tests.
- At milestone end record tests, changes, decisions, limitations, commit and next step here and in ROADMAP.md.
- When context is lost, read both files and inspect current repo. Don't rely on chat memory.
- Roadmap is not permission to install tools; audit compatibility, licenses, security and offline behavior first.

## Environment
Repo: https://github.com/Rudra-Chitnis/VoiceOperator
Local: `D:\VoiceOperator\project`
Rust:
`$env:RUSTUP_HOME = "D:\VoiceOperator\tools\rustup"`
`$env:CARGO_HOME = "D:\VoiceOperator\tools\cargo"`
`$env:CARGO_TARGET_DIR = "D:\VoiceOperator\project\target"`
`$env:Path = "D:\VoiceOperator\tools\cargo\bin;$env:Path"`
Rust/Cargo 1.100 MSVC; Python 3.11.9; Git, GitHub CLI, VS Code, C++ tools/SDK.
Whisper: `D:\VoiceOperator\tools\whisper.cpp\build\bin\Release\whisper-cli.exe`
Models: `D:\VoiceOperator\models\ggml-tiny.en.bin`, `D:\VoiceOperator\models\ggml-base.en.bin`
Python router venv: `D:\VoiceOperator\laya_test\.venv`
Router repo: `D:\VoiceOperator\laya_test\laya-intent-router`
Bridge: `D:\VoiceOperator\laya_test\laya-intent-router\bridge.py`
API: `from laya_intent_router import LayaIntentRouter`; `router = LayaIntentRouter.from_pretrained()`; `router.route(text, INTENTS)`. JSON-lines, safety filters, threshold ~0.80.

## State (2026-12-01)
Baseline before M5 hardening: `feature/unified-app-catalog` at `4a631276475db63a04c01fab7a8d9135b682a013`; hardening branch: `feature/m5-hardening`; commit: `9eefada81a628ffb3f9da78e6d4b16b452a7a664` (`Harden M5 application discovery and resolution`).
Local user artifacts preserved: `data/test_recording.wav` (modified), `data/transcription.txt`, and this context/roadmap were pre-existing untracked/modified at task start.

M5 unified application discovery is implemented in `src/discovery.rs` and integrated with typed parsing, semantic routing, and launch dispatch. Sources: user/all-users Start Menu `.lnk` targets, Windows `Get-StartApps` names/AUMIDs, HKCU/HKLM Registry App Paths, and filtered one-directory PATH executables. One PowerShell collection process runs asynchronously during bridge/audio initialization; a native PATH scan remains available if PowerShell output is unavailable or malformed. Baseline measurements: 712 raw entries; discovery script 9.56 s on a cold PowerShell run and 6.8 s warm. During hardening, the revised script returned 682 entries, zero source errors, in 3.699 s when invoked in an already-running PowerShell session (not directly comparable to process-cold startup). There is no persisted cache yet.

Catalog records contain stable source identity, display/canonical names, executable-stem aliases, launch type, target, optional AUMID, and sources. Deduplication uses normalized AUMID or canonical executable path; same-name different-target entries remain separate. Typed and semantic routes use canonical/compact exact matches, exact aliases, then unique candidate-prefix matches only (at least three normalized characters). A longer query cannot resolve to a shorter name; canonical exact names outrank aliases; tied identities remain ambiguous. Executables launch with direct `Command::new` only after absolute-path, `.exe`, and file-existence validation; AUMIDs launch through Explorer's `shell:AppsFolder\<AUMID>` argument after bounded identifier validation. Matching packaged executable paths merge only when package family and canonical display name match, retaining the AUMID launch target. Shortcut arguments are discarded.

Research influences: Funke's MIT-licensed app provider uses Get-StartApps+AUMIDs and PATH indexing in a background thread (https://github.com/klappstuhlpy/funke); Flow Launcher is MIT licensed and its Program plugin has dedicated Win32/UWP indexing, cached searches, configurable sources, and careful shell-link resolution (https://github.com/Flow-Launcher/Flow.Launcher). No code was copied and neither project is a dependency. VoiceOperator intentionally uses its own smaller implementation and avoids Flow's broad plugin/UI scope.

Validation: `cargo test` passed 40 tests; `cargo check` passed without warnings; `git diff --check` passed. The revised source script returned 682 entries with zero source errors in 3.699 s from an already-running PowerShell session (not comparable to the previous cold process measurement). Lazy-loading tests confirm help, shutdown, file search, fixed apps, and explicit paths do not load the catalog; dynamic app resolution does. Windows launch checks: `winver.exe` spawned and its process was observed; Explorer accepted the Calculator AppsFolder request and `CalculatorApp` was observed. Neither UI was manually inspected. Limitations: no persistent cache/periodic refresh; PATH filtering is a denylist; Start Menu link arguments are ignored; distinct same-name identities remain ambiguous; no uninstall registry or arbitrary install-folder scan, live refresh, or icon metadata.

Implemented modules: `discovery.rs`, `commands.rs`, `parser.rs`, `intent_bridge.rs`, `executor.rs`, and `main.rs`. Python router API and fixed commands remain unchanged.

## Open-source candidates (not adopted; verify first)
Flow Launcher https://github.com/Flow-Launcher/Flow.Launcher
Funke https://github.com/klappstuhlpy/funke
Kensaku https://github.com/yjid/kensaku
Buscador https://github.com/Javiju555/Buscador
SemSearch https://github.com/PStryder/semsearch
Tantivy https://github.com/quickwit-oss/tantivy
FastEmbed-rs https://github.com/anush008/fastembed-rs
ort https://github.com/pykeio/ort
xa11y https://github.com/xa11y/xa11y
wincrust https://github.com/nhatvu148/wincrust
windows-rs https://github.com/microsoft/windows-rs
Qdrant https://github.com/qdrant/qdrant (likely unnecessary initially)
Candidates are not commitments; verify code, license, maintenance, compatibility, offline behavior, security and dependencies before adopting.

## Next
M6 — Unified natural-language normalization/entity/fuzzy resolver, with spoken app-name variants and confirmation for ambiguous matches. See ROADMAP.md.
