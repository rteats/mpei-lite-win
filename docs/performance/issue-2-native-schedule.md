# Issue #2: cached schedule startup

The release smoke script creates its own scratch local-app-data directory. It seeds a synthetic selected target, favorite alias, recent targets, and two versioned schedule weeks. A held loopback HTTPS proxy handshake exercises the real shared-runtime request path without exposing university data or requiring access to the university. The fixture checks that a cached week is already visible while that request is pending, that navigating to a historical week is responsive, and that failures with and without a cache allow recovery. It also checks filter isolation, alias search and persistence through an immediate close.

## Reproduce on a Windows desktop

```powershell
cargo build --release --locked
powershell -NoProfile -File scripts/Test-Desktop.ps1 -ScheduleProfile
```

The optional schedule profile measures five warm launches of the release, process creation to visible shell, and process creation to a visible synthetic cached week. It records release executable size, process private and total working set, idle CPU over five seconds, and actual DPI. It does not report cold-cache startup or performance under real university network latency. The fixture runs without touching existing user data; close any running MPEI Lite Win first.

Hosted Windows measurements are runner evidence, not measurements on the project's Windows 10 22H2 development computer. Local human validation should also cover typing in Cyrillic, tab and list navigation, Narrator and high contrast, 200% DPI, a real unauthenticated refresh, and normal disconnect/retry. The full timetable grid and lesson details are deliberately deferred to issue #3.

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
