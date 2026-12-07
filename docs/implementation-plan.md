# Implementation plan

Accepted Q88–Q95, with the presentation sequence updated by [#18](https://github.com/rteats/mpei-lite-win/issues/18) and [ADR 0009](adr/0009-gpui-shared-presentation.md). Use GitHub issues and PRs as the progress record. Use automated UI testing where demonstrated and reserve the owner's Windows computer for targeted acceptance. Deliver vertical slices, not speculative infrastructure. Each milestone is usable/testable before proceeding; measure performance and add regression coverage throughout.

| Milestone | Outcome | Acceptance focus |
| --- | --- | --- |
| 1. Native foundation | Runnable native application | Workspace, native tabs, responsive message loop, JSON settings, diagnostics, CI and release build |
| 2. Schedule | Usable unauthenticated timetable client | Search, favorites, weekly grid, details, Moscow time, cache/offline, stale-request regression |
| 3. BARS | Authenticated academic client | Verified authentication/MFA, deputy account routes, encrypted sessions and snapshots, reports, calculator, grade changes, logout isolation |
| 4. Mail | Functional university mailbox | OWA auth, folder discovery, reading/search/paging, compose/drafts/attachments, safe rendering, uncertain-send handling |
| 5. Background lifecycle | Complete desktop lifecycle | Tray, startup toggle, native notifications, adaptive sync, session renewal, power/resume behavior |
| 6. Distribution | Self-updating standalone client | Rolling releases, signed manifests, explicit install consent, verified replacement/recovery |
| 7. Evaluation | Experiment results and adoption decision | Profile actual Windows build, human-test UX, fix regressions, report security and limitations |

## Presentation migration gate

1. Finish [#5](https://github.com/rteats/mpei-lite-win/issues/5) and [PR #17](https://github.com/rteats/mpei-lite-win/pull/17) in their existing Win32 scope. An isolated pinned GPUI feasibility spike may proceed independently; it does not change the release.
2. Prove scripted Linux GUI input and screenshot assertions under a reproducible virtual display and renderer. Assess Windows compatibility, licensing, GPU requirements and the performance cost against accepted Win32 measurements; do not infer Windows results from Linux.
3. After #5 acceptance and a successful feasibility review, migrate the shared shell, Schedule and BARS in independently testable slices before the UI-heavy Mail issues. Keep Win32 as the accepted rollback release through GPUI parity and Windows acceptance; do not maintain a permanent second frontend.

Alternative BARS transport research [#16](https://github.com/rteats/mpei-lite-win/issues/16) remains independent. Preserve the working Windows WebView2 authentication and DPAPI cache.

## Definition of done

Every issue has explicit acceptance criteria; inspect the Android reference, write failing regression cases where practical, implement the minimum, run formatting/Clippy/tests and release build, verify UI responsiveness where relevant, check private data handling, update documents and disclose unverified behavior. PRs must pass applicable CI. For shared GPUI presentation, assert expected state and capture synthetic screenshots on Linux when the environment is proven. Keep targeted local Windows acceptance for WebView2, DPAPI, lifecycle and tray, DPI, accessibility, input/IME and owner-hardware performance. Do not mark an untested live-auth or UX path verified.

## Investigation gates

Dark-mode coverage, WebView2 fallback, session lifetime and server push support, energy-aware scheduling cadence, RichEdit fidelity, notification activation, and authenticated update replacement are empirical questions. Record evidence and decisions in the corresponding issues. Signing key provisioning is a prerequisite to enabling self-updates. No fabricated credentials, measurements or claims of complete compatibility.

## Scope boundary

No Android code changes, map, production Linux support, speculative shared FFI or database unless separately justified and agreed. Linux is initially only a synthetic development/test environment. Evaluate GPUI against the Win32 release, original targets, service reliability, UX and maintenance cost before rollout.

## Issue backlog

| Milestone | Issues |
| --- | --- |
| 1 | [#1](https://github.com/rteats/mpei-lite-win/issues/1) |
| 2 | [#2](https://github.com/rteats/mpei-lite-win/issues/2), [#3](https://github.com/rteats/mpei-lite-win/issues/3) |
| 3 | [#4](https://github.com/rteats/mpei-lite-win/issues/4), [#5](https://github.com/rteats/mpei-lite-win/issues/5) |
| Presentation migration | [#18](https://github.com/rteats/mpei-lite-win/issues/18) (after #5 acceptance; independent minimal feasibility spike may run earlier) |
| 4 | [#6](https://github.com/rteats/mpei-lite-win/issues/6), [#7](https://github.com/rteats/mpei-lite-win/issues/7) |
| 5 | [#8](https://github.com/rteats/mpei-lite-win/issues/8), [#9](https://github.com/rteats/mpei-lite-win/issues/9) |
| 6 | [#10](https://github.com/rteats/mpei-lite-win/issues/10) |
| 7 | [#11](https://github.com/rteats/mpei-lite-win/issues/11) |

Within each milestone, follow dependencies and keep PRs independently testable. Planning approval is not evidence that implementation or validation has occurred.
