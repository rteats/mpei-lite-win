# Implementation plan

Accepted Q88–Q95. Implement in Codex on the user's Windows development computer. Use GitHub issues and PRs as the progress record. Deliver vertical slices, not speculative infrastructure. Each milestone is usable/testable before proceeding; measure performance and add regression coverage throughout.

| Milestone | Outcome | Acceptance focus |
| --- | --- | --- |
| 1. Native foundation | Runnable native application | Workspace, native tabs, responsive message loop, JSON settings, diagnostics, CI and release build |
| 2. Schedule | Usable unauthenticated timetable client | Search, favorites, weekly grid, details, Moscow time, cache/offline, stale-request regression |
| 3. BARS | Authenticated academic client | Native HTTP/MFA, deputy account routes, encrypted sessions and snapshots, reports, calculator, grade changes, logout isolation |
| 4. Mail | Functional university mailbox | OWA auth, folder discovery, reading/search/paging, compose/drafts/attachments, safe rendering, uncertain-send handling |
| 5. Background lifecycle | Complete desktop lifecycle | Tray, startup toggle, native notifications, adaptive sync, session renewal, power/resume behavior |
| 6. Distribution | Self-updating standalone client | Rolling releases, signed manifests, explicit install consent, verified replacement/recovery |
| 7. Evaluation | Experiment results and adoption decision | Profile actual Windows build, human-test UX, fix regressions, report security and limitations |

## Definition of done

Every issue has explicit acceptance criteria; inspect the Android reference, write failing regression cases where practical, implement the minimum, run formatting/Clippy/tests and release build, verify UI responsiveness where relevant, check private data handling, update documents and disclose unverified behavior. PRs must pass applicable CI; local Windows testing is required for native behavior, not replaced by hosted CI. Do not mark an untested live-auth or UX path verified.

## Investigation gates

Dark-mode coverage, WebView2 fallback, session lifetime and server push support, energy-aware scheduling cadence, RichEdit fidelity, notification activation, and authenticated update replacement are empirical questions. Record evidence and decisions in the corresponding issues. Signing key provisioning is a prerequisite to enabling self-updates. No fabricated credentials, measurements or claims of complete compatibility.

## Scope boundary

No Android code changes, map, Linux support, speculative shared FFI, full competing GUI prototype or database unless separately justified and agreed. At completion evaluate Win32 against its own targets, service reliability, UX and maintenance cost; decide separately whether to continue and whether a shared Rust core makes sense.

## Issue backlog

| Milestone | Issues |
| --- | --- |
| 1 | [#1](https://github.com/rteats/mpei-lite-win/issues/1) |
| 2 | [#2](https://github.com/rteats/mpei-lite-win/issues/2), [#3](https://github.com/rteats/mpei-lite-win/issues/3) |
| 3 | [#4](https://github.com/rteats/mpei-lite-win/issues/4), [#5](https://github.com/rteats/mpei-lite-win/issues/5) |
| 4 | [#6](https://github.com/rteats/mpei-lite-win/issues/6), [#7](https://github.com/rteats/mpei-lite-win/issues/7) |
| 5 | [#8](https://github.com/rteats/mpei-lite-win/issues/8), [#9](https://github.com/rteats/mpei-lite-win/issues/9) |
| 6 | [#10](https://github.com/rteats/mpei-lite-win/issues/10) |
| 7 | [#11](https://github.com/rteats/mpei-lite-win/issues/11) |

Start with #1. Within each milestone, follow dependencies and keep PRs independently testable. Planning approval is not evidence that implementation or validation has occurred.
