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
