# Issue #3 timetable performance

## Warm shell startup investigation

The recorded 192 DPI shell-only median rose from 46 ms in issue #1 to 140 ms in issue #2. The measurements below compare those release snapshots again on the same Redmi Book Pro 15 2023 with the AMD Ryzen 7 7840HS, Windows 10 Pro 22H2 x64 build 19045.6691 and the external display at its current 96 DPI. Both used the pinned Rust 1.99.1 toolchain, locked release builds and their own scratch local app data. [Issue #1 baseline](issue-1-windows-10.md) · [Issue #2 baseline](issue-2-native-schedule.md)

Built `f895b40` (issue #1 merge) and `49a0d2f` (issue #2 merge) from separate Git archives. Reused the process launch and visible-window probe from `Test-Desktop.ps1` with empty Schedule state. Discarded the first launch of each binary, alternated which binary went first in each pair, and allowed 150 ms between a normal close and the next launch. Each row reports 13 warm OS-cache launches per build.

| Stock release measurement | Issue #1 | Issue #2 |
| --- | ---: | ---: |
| Visible shell median (observed range) | 30.66 ms (29.44–32.41) | 63.80 ms (60.96–92.05) |
| In-process `Started` journal entry median | 43 ms | 90 ms |

WPR `GeneralProfile` capture failed with `0xc5585011` because the profiling policy could not be enabled. An additional A/B run used scratch-only `Instant` checkpoints in `ui.rs`. The code recorded timestamps around worker creation, common controls, HWND creation, Schedule construction, settings delivery, initial layout, `ShowWindow` and `UpdateWindow`. It wrote those timestamps once after the first synchronous paint. The instrumented shells reached visibility in 30.95 and 62.77 ms median across 13 warm launches each.

| In-process stage median | Issue #1 | Issue #2 |
| --- | ---: | ---: |
| Shared runtime and worker initialization | 0.072 ms | 0.105 ms |
| Top-level window and menu creation | 7.567 ms | 7.682 ms |
| Shell tab and other shared child controls | 3.236 ms | 3.162 ms |
| Schedule worker hookup and child controls | — | 21.163 ms |
| Settings submission to `show_initial` | 0.238 ms | 0.298 ms |
| Initial placement, scaled fonts and layout | 2.657 ms | 16.272 ms |
| `run` entry to `ShowWindow` entry | 13.846 ms | 49.225 ms |
| `ShowWindow` call | 24.548 ms | 35.051 ms |
| `ShowWindow` return to `UpdateWindow` return | 3.156 ms | 4.413 ms |

The stock visible-shell median increased by 33.14 ms. In the stage profile, time before `ShowWindow` increased by 35.38 ms, with the largest changes in Schedule setup and initial layout. Shared runtime setup and settings delivery each took under 1 ms. The external probe can see a visible window before `ShowWindow` returns. The checkpoint data identifies where the regression occurs under the current 96 DPI setup, while the larger historical 192 DPI increase remains unexplained. An independent issue #2 run of `Test-Desktop.ps1 -ScheduleProfile -Profile` on the same 96 DPI display measured 65 ms shell-only, 108 ms to a visible synthetic cached week, 1,638,400 bytes private working set and 2,894,848 bytes executable.

## Hosted native timetable profile

[Windows CI run 47503778788](https://github.com/rteats/mpei-lite-win/actions/runs/47503778788/job/145623394158#step:11:1), 2026-12-05, code head `b6111ec`. Windows Server 2022 at 96 DPI, locked release, synthetic selected group with a populated 9-row/8-column grid and a loopback proxy. "Cached grid" means the native control was visible and returned the expected item and column counts. The OS cache was not flushed. The first seeded launch held the refresh connection; samples 1–5 reused the fixture with the offline proxy rejecting requests.

| Measurement | Hosted result |
| --- | ---: |
| First seeded shell / cached grid | 42 / 130 ms |
| Warm shell, 5 launches | 47, 49, 50, 49, 50 ms; median **49 ms** |
| Warm cached grid, same launches | 76, 79, 79, 79, 79 ms; median **79 ms** |
| Loaded resize round trip during held refresh, 16 samples | median **6.06 ms**, range 5.62–8.98 ms |
| Idle private / total working set | 1,761,280 / 14,659,584 bytes (1.68 / 13.98 MiB) |
| Idle CPU delta | 0 ms reported over 5,003 ms |
| Release executable | 3,088,896 bytes (2.95 MiB) |

The round trip is a resize and synchronous message response, not displayed frame latency. These are measurements of issue #3 on a hosted runner, not measurements on the Redmi laptop or a controlled before-and-after comparison with the startup investigation above.

## Local Windows sign-off still required

The hosted smoke uses synthetic data and an isolated offline loopback proxy. It can exercise the populated native grid, late completions, keyboard activation, alias persistence and minimum-size resizing without a university account. Synthetic 96/192-DPI tests check Win32 rectangles, text and high-contrast color selection without changing the runner's display or theme. These do not replace a real Windows 10 22H2 or Windows 11 desktop session.

On the intended Windows laptop, close any running copy before launching a locked build of this draft branch. At **100% and 200%**, check the 620 × 450 logical-pixel minimum, resizing with the sidebar both expanded and collapsed, horizontal and vertical grid scrolling, the date picker and lesson details. If possible, move the open window between monitors of different DPI. Try both mouse and keyboard (Tab/Shift+Tab, arrows and Enter), Windows Contrast themes and Narrator. Check long subject and room names, aliases, an off-slot start and Sunday period 7. Use all four arrows in a sparse week, including a wrap to an offscreen lesson. For a +N cell, check the native list, returning from details with the chosen entry still selected, and copying both the full slot and selected text from an individual lesson.

With a real public schedule, confirm source/freshness, retry after reconnect, refresh with the grid scrolled and a lesson selected, and lecturer/room links including ambiguous matches. Check that Moscow's current day and lesson progress remain correct when the desktop time zone is different. The calendar should only change the viewed week once committed.

Run the fixture-backed release profile separately at each display setting:

```powershell
cargo build --release --locked
powershell -NoProfile -File scripts/Test-Desktop.ps1 -ScheduleProfile
```

Record Windows build, display scale and resolution, availability of cached data, sample count, shell and cached-grid timings, working set and resize samples. The script uses scratch app data; record real-schedule or cold-cache measurements separately. The earlier WPR and startup-stage investigation above remains the baseline for the issue #1-to-#2 shell change.
