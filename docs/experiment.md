# Windows client experiment

## Purpose

Evaluate a minimal-overhead Rust desktop client for MPEI Lite. Win32 controls are the accepted release baseline; [ADR 0009](adr/0009-gpui-shared-presentation.md) approves a gated GPUI migration for independently testable shared presentation. This is an experiment, not a commitment to a permanent desktop product or an Android rewrite. Android retains its existing Compose UI.

## Agreed scope

- Incremental functional parity with the Android reference, starting with Schedule.
- Schedule search (group, lecturer, room), favorites and offline cache.
- BARS authentication, subjects, grades, grade calculator and grade-change detection.
- Mail inbox, sent, search, composition and attachments.
- Settings, diagnostics and application updates.
- Exclude campus map and Android-specific widgets. Desktop notifications and toggleable background execution are included; adaptive power-aware synchronization and independent service notification toggles are agreed; exact intervals await profiling.
- Native-feeling Windows appearance and behavior.

## Compatibility and distribution

- Required: Windows 10 22H2 x64 and Windows 11 x64; Windows 10 1809 is desirable, not required.
- No initial x86, ARM64, Windows 7/8.1 or production Linux target. Linux is a development/test target for GPUI with synthetic services only; first demonstrate the test environment in the isolated spike.
- Proper DPI scaling, keyboard navigation, Cyrillic input and accessibility.
- Standalone executable, no administrator requirement, no JVM/.NET runtime or bundled browser engine. WebView2 is allowed on demand; if missing, offer official installation and retain native functionality.
- Per-user local application data and Windows-protected credentials.
- Single rolling GitHub release, independently versioned YYYY.MM.DD.N (Moscow time); confirmed self-updates with signed manifests. No paid Authenticode certificate or installer initially. See [development workflow](development-workflow.md).

## Initial optimization targets

For a release build showing a cached schedule, without an active browser session: cold startup <= 500 ms, idle private working set <= 30 MB, executable <= 10 MB, idle CPU near zero. These are investigation targets, not release gates or measured results. Use the existing Windows 10 development computer and [performance protocol](performance/README.md). No weaker-hardware benchmark or Compose comparison prototype required.

## Architecture

See [ADRs](adr/). The Rust core is independent of either frontend. Keep the existing Windows adapters and private storage semantics. Preserve the Win32 release for rollback until GPUI parity, Windows acceptance and performance trade-offs are verified and the owner approves rollout. No Android changes during this experiment; shared behavior and regression contracts first, shared implementation later if justified.

## Core implementation constraints

- Keep the portable core separate from the desktop executable. A separately built feasibility spike does not change the production workspace.
- Typed in-process API; core owns service state and UI owns presentation state.
- One shared async runtime; no UI freezes during synchronization or other work. Disable an action while its request is outstanding when appropriate to prevent duplicate submissions; unrelated interactions remain responsive.
- Behavioral rather than literal port; retain regression cases and sanitized fixtures. CI does not require live university credentials. Linux GUI fixtures, test services and screenshots must contain only synthetic data.
- No Android bindings/builds yet; only necessary platform adapters and lazy service initialization.
- Initial dependency candidates: windows, tokio, reqwest, serde/serde_json, scraper, chrono, tracing, webview2-com, DPAPI/Credential Manager. Final choice depends on compatibility, security and measured overhead.

## Desktop interaction

- Service tabs: Schedule, BARS, Mail. Settings in a menu/dialog.
- Weekly timetable is the default Schedule view.
- Information density is determined by human usability testing, not by minimizing whitespace or copying mobile constraints.
- Respect system appearance and high contrast. Full dark mode is not guaranteed by the existing Win32 controls; validate the GPUI frontend separately for native-feeling density, keyboard behavior and accessibility rather than assuming parity. See [Microsoft guidance](https://learn.microsoft.com/en-us/windows/apps/desktop/modernize/ui/apply-windows-themes).
- Single resizable/maximizable window; restore size and position, preserve service state on tab changes, prevent independent duplicate instances, open Schedule by default, initialize other services on demand.
- Closing the main window keeps the application running in the background by default; this behavior must be toggleable. Explicit exit terminates the application. Adaptive background policy is agreed; exact cadence remains open; tray interactions are agreed in the storage/lifecycle contract.
- Russian UI initially, strings separate from business logic.
- Keyboard: Ctrl+1/2/3 select services; Ctrl+F contextual search; Ctrl+R refresh; Ctrl+Tab next service; Ctrl+Shift+Tab previous service; Esc closes dialogs; Alt+F4 follows normal window-close behavior.

## Experiment success

Evaluate startup and resource use against the experiment's own targets without requiring a JVM comparison prototype, reliable university-service behavior, human-assessed everyday usability, and implementation/maintenance complexity. No permanent adoption solely on the basis of memory use. For the GPUI decision, record real Linux UI automation and Windows compatibility, interaction and performance evidence separately. If a gate fails, retain the accepted Win32 release.

## Implementation and remaining empirical questions

Storage and lifecycle are agreed in [contract](storage-lifecycle-contract.md); JSON settings, no database initially and active session maintenance accepted. Build/distribution agreed in [development workflow](development-workflow.md). Implementation order and acceptance criteria are agreed in the [implementation plan](implementation-plan.md). The design interview is complete. Remaining empirical questions include dark-mode feasibility, measured performance and sync intervals, server session lifetime/push, mail rendering, Windows compatibility, and signing key provisioning. These must be investigated during implementation rather than treated as verified. See [Schedule](schedule-contract.md), [BARS](bars-contract.md), and [Mail](mail-contract.md) behavior contracts.
