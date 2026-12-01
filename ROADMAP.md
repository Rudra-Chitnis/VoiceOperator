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
- M6 Planned — Unified natural-language normalization/entity/fuzzy resolver.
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
M6 — Normalize spoken application names, aliases and entity boundaries; clarify ambiguous requests before launch.
