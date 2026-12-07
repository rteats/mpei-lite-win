# Use GPUI for independently testable shared presentation

**Status:** Owner-approved direction in [#18](https://github.com/rteats/mpei-lite-win/issues/18) on 2026-12-05. Feasibility and rollout are not yet established.

## Context and decision

Repeated manual Windows UI test rounds require the owner to be present. Move the shared desktop presentation from Win32 controls to GPUI so a Linux cloud environment or Linux CI can drive the same UI with mouse and keyboard input, verify outcomes and capture screenshots. Use a minimal independent spike to test this premise rather than replacing the accepted frontend first.

This supersedes the Win32-only presentation clauses in [ADR 0001](0001-rust-win32-desktop-experiment.md) and [ADR 0003](0003-native-controls-with-on-demand-browser.md), and the previous exclusion of Linux development/testing. It does not change Windows production targets or commit to shipping Linux, and does not change Android or the university service contracts. GPUI remains a Rust frontend; use the existing portable core, typed service APIs and shared async runtime. Preserve native-feeling density, Russian labels, existing keyboard bindings, and selection and state restoration. Networking, parsing and storage stay off the UI thread.

## Boundaries

- Keep [#5](https://github.com/rteats/mpei-lite-win/issues/5) / [PR #17](https://github.com/rteats/mpei-lite-win/pull/17) in its Win32 scope. The isolated GPUI spike may proceed independently, but production migration waits for #5 acceptance and a successful feasibility review. Keep [#16](https://github.com/rteats/mpei-lite-win/issues/16) BARS transport research separate.
- Keep production WebView2, DPAPI, notifications, tray, and lifecycle integration as Windows adapters. Do not initialize the browser during Schedule startup, offline BARS use or calculation. Preserve verified WebView2 authentication/session restoration, academic parsing, and protected cache behavior.
- Linux UI tests use synthetic service and storage adapters only. Fixtures, screenshots and diagnostic artifacts must never include real accounts, credentials or private academic records. Do not use unprotected Linux fixtures for real BARS or Mail data.
- After the gates pass, replace the shared shell, Schedule and BARS in independently testable slices before the UI-heavy Mail features. Preserve report alignment, grade-change acknowledgement, calculator and planner, settings and diagnostics. Reuse models and persistence semantics rather than duplicating business logic. Keep the accepted Win32 release for rollback until GPUI parity and Windows acceptance are confirmed; do not retain a permanent dual frontend.

## Evidence required before rollout

1. Demonstrate the pinned minimal GPUI app under a documented Linux virtual display/compositor and supported graphics driver. Verify scripted clicks, keyboard input, real pixels, screenshots accessible to the dot and reproducible Linux CI. Note driver/backend constraints and failure modes; compile-only and model-only tests do not count as UI evidence.
2. Check the actual pinned revision and transitive dependencies for licensing and distribution. The feasibility pin is `gpui = "=0.2.2"`; [its published manifest](https://docs.rs/crate/gpui/0.2.2/source/Cargo.toml) declares Apache-2.0. That declaration is not a review of the dependency graph or bundled assets. Preserve standalone distribution and the existing signed update policy.
3. Validate Windows 10 22H2 x64 and Windows 11 x64, with Windows 10 1809 desirable. Verify GPU and driver requirements and any fallback instead of assuming parity. Compare standalone executable size, startup, private/total memory, idle CPU/GPU, resize and responsiveness with accepted Win32 measurements using the [existing protocol](../performance/README.md). Original optimization targets remain in force; document trade-offs for owner acceptance, not silent relaxations.
4. Exercise timetable navigation, sorting, resize/scaling, the four BARS reports, discipline details, calculator/planner, state restoration, and error and empty states with screenshots and assertions. Apply the same approach to future Mail UI. Keep consolidated human Windows checks for WebView2, DPAPI, DPI, accessibility, input/IME, tray behavior and performance on the owner's hardware. Linux UI success does not establish Windows parity.

If the actual Linux graphics/automation setup or Windows compatibility fails, record the blocker and preserve the accepted Win32 release rather than forcing adoption.
