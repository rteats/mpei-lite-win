# Issue #2: cached schedule startup

The release smoke script creates its own scratch local-app-data directory. It seeds a synthetic selected target, favorite alias, recent targets, and two versioned schedule weeks. A held loopback HTTPS proxy handshake exercises the real shared-runtime request path without exposing university data or requiring access to the university. The fixture checks that a cached week is already visible while that request is pending, that navigating to a historical week is responsive, and that failures with and without a cache allow recovery. It also checks filter isolation, alias search and persistence through an immediate close.

## Reproduce on a Windows desktop

```powershell
cargo build --release --locked
powershell -NoProfile -File scripts/Test-Desktop.ps1 -ScheduleProfile
```

The schedule profile measures five warm launches of the release from process creation to a visible shell and to a visible synthetic cached week. It records executable size, private and total working set, idle CPU over five seconds, and actual DPI. Add `-Profile` to the same invocation for the nine-launch shell-only sample and 15-second idle observation used for issue #1. Both modes use scratch local app data. Close any running MPEI Lite Win first.

## Local Windows 10 validation

Measured on 2026-12-05 at `66d7d7c` on the Redmi Book Pro 15 2023 development laptop with AC connected, AMD Ryzen 7 7840HS with Radeon 780M Graphics, and Windows 10 Pro 22H2 x64 build 19045.6691. The 3200 × 2000 laptop panel ran at 200% scaling. The smoke probe reported 192 DPI and Per-Monitor V2 awareness. The release used Rust 1.99.1 (`58cf8f9c3`), the `x86_64-pc-windows-msvc` target, the locked dependency graph, Cargo release optimizations and the static MSVC CRT. The original external-display configuration was restored after testing.

### Locked release and smoke

`cargo fmt --all -- --check`, `cargo clippy --workspace --all-targets --locked`, `cargo test --workspace --locked` (29 tests) and `cargo build --release --locked` passed. The first release build hit Windows error 5 because an older release was still running. A normal window close released the executable and the retry succeeded.

`Test-Desktop.ps1 -ScheduleProfile` passed the shell and native Schedule smoke at 192 DPI after the repaint fix. The same script also passed at 96 DPI on the fetched revision `078ba9c`. The offline fixture covered cached and historical weeks, responsiveness while the HTTPS request was held, cache preservation on failure, retry on an uncached target, filters and preference persistence.

### Native layout at 200%

The native resize smoke verified control bounds at 1,240 × 900 and 1,520 × 1,080 physical pixels and checked that the results list grew. Desktop inspection used the system menu's Size command to shrink to the 620 × 450 logical-pixel minimum, then grow and shrink again. Search and category labels, the favorite editor, and week controls had separate, visible rows. Ctrl+F focused the search field, Cyrillic input rendered there, and Tab moved focus to the category control.

On `078ba9c`, shrinking left a clipped single line for the cached-week failure message until a refresh repainted it. The fix invalidates the existing status label on layout. Repeating the native resize showed the complete two-line message immediately at the minimum width and a single line again at a wider size. This paint regression was checked with the actual desktop render. The automated test checks control geometry and font fit.

### Performance compared with issue #1

The shell-only sample ran with both `-Profile` and `-ScheduleProfile`. The cached-schedule column uses the subsequent standalone `-ScheduleProfile` run of the same executable. All warm samples used the OS file cache. The cached schedule used a synthetic selected target and an offline loopback proxy.

| Measurement | Issue #1 original | Issue #1 PR #12 retest | Issue #2 shell only | Issue #2 cached schedule |
| --- | ---: | ---: | ---: | ---: |
| Executable size (bytes) | 764,416 | 771,584 | 2,894,336 | 2,894,336 |
| First visible shell, empty settings (ms) | 74 | 103 | 128 | — |
| Warm visible shell, median (observed range, ms) | 46 (35–104) | 46 (41–64) | 140 (126–174) | 112 (101–159) |
| Warm visible cached week, median (observed range, ms) | — | — | — | 201 (175–267) |
| Idle private working set (bytes) | 1,556,480 | 1,310,720 | 2,027,520 | 2,170,880 |
| Idle total working set (bytes) | 12,021,760 | 9,732,096 | 14,675,968 | 15,863,808 |
| Process CPU delta | 0 ms / 15.013 s | 0 ms / 15 s | 93.75 ms / 15.005 s | 78.125 ms / 5.007 s |
| Idle threads / handles | 8 / 193 | 5 / 160 | 8 / 216 | — |

Warm shell-only samples in order were 133, 174, 126, 142, 131, 137, 160, 140 and 152 ms. The standalone schedule run measured shell times of 101, 109, 124, 159 and 112 ms and cached-week times of 175, 182, 202, 267 and 201 ms. The combined run also profiled the cache. Its shell samples were 114, 161, 131, 133 and 103 ms. Its cached-week samples were 197, 264, 227, 224 and 196 ms (224 ms median). That run recorded 2,187,264 bytes of private working set, 15,904,768 bytes total, and 93.75 ms of CPU over 5.001 s.

The comparable shell-only median rose by 94 ms from both [issue #1 measurements](issue-1-windows-10.md). The executable grew by 2,129,920 bytes from the original baseline. The cached-schedule private working set was 0.59 MiB higher than the original shell reading. The 2.76 MiB executable and 2.07 MiB cached private working set fall within the experiment's size and memory targets. The CPU deltas are short observations, and the five-sample maxima are observed tails. The 500 ms startup target calls for a cold-cache measurement.

Final human visual confirmation of the corrected build is pending, along with Narrator, high contrast, live university refresh and reconnect, and desktop compatibility outside the tested Windows 10 build. The full timetable grid and lesson details are tracked in issue #3.

## Hosted Windows evidence

[Windows Server 2022 run 47366234225](https://github.com/rteats/mpei-lite-win/actions/runs/47366234225) tested code commit `95b2d0f` on 2026-12-04 at 96 DPI. All 27 Rust tests, the dependency audit, the locked release build, and the shell and schedule smoke tests passed.

| Measurement | Result |
| --- | --- |
| Visible shell, 5 warm samples | 26, 36, 27, 26, 26 ms; median 26 ms |
| Visible synthetic cached week, same launches | 55, 52, 57, 45, 57 ms; median 55 ms |
| Executable size | 2,887,680 bytes (2.75 MiB) |
| Idle private / total working set | 1,658,880 / 14,172,160 bytes (1.58 / 13.52 MiB) |
| Idle CPU delta | 0 ms reported over 4,998 ms |
| Locked hosted release build | 43.22 s |

The isolated proxy answered offline errors; no measurements cover real-network success or a production cache. These are small-sample runner results, not a direct comparison with the issue #1 laptop baseline.
