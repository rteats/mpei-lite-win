# Windows client experiment

## Purpose

Evaluate a minimal-overhead Rust/Win32 desktop client for MPEI Lite. This is an experiment, not a commitment to a permanent desktop product or an Android rewrite. Android retains its existing Compose UI.

## Agreed scope

- Incremental functional parity with the Android reference, starting with Schedule.
- Schedule search (group, lecturer, room), favorites and offline cache.
- BARS authentication, subjects, grades, grade calculator and grade-change detection.
- Mail inbox, sent, search, composition and attachments.
- Settings, diagnostics and application updates.
- Exclude campus map and Android-specific widgets. Desktop notifications remain undecided.
- Traditional native Windows appearance.

## Compatibility and distribution

- Required: Windows 10 22H2 x64 and Windows 11 x64; Windows 10 1809 is desirable, not required.
- No initial x86, ARM64, Windows 7/8.1 or Linux target.
- Proper DPI scaling, keyboard navigation, Cyrillic input and accessibility.
- Standalone executable, no administrator requirement, no JVM/.NET runtime or bundled browser engine. WebView2 is allowed on demand; missing-runtime handling remains to be decided.
- Per-user local application data and Windows-protected credentials.
- GitHub Releases; eventual self-update. Installer optional later.

## Initial optimization targets

For a release build showing a cached schedule, without an active browser session: cold startup <= 500 ms, idle private working set <= 30 MB, executable <= 10 MB, idle CPU near zero. These are investigation targets, not release gates or measured results. Benchmark protocol and reference hardware remain undecided.

## Architecture

See ADRs 0001–0003. The Rust core is independent of Win32. No Android changes during this experiment; shared behavior and regression contracts first, shared implementation later if justified.

## Open decisions

Desktop interaction and navigation, precise feature behavior, internal API and state, authentication fallback, storage and offline semantics, notifications, performance measurement, build and update mechanics, implementation order and experiment success criteria.
