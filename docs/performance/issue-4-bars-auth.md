# Issue #4: BARS and Schedule startup

These are **hosted Windows Server 2022 results, not laptop measurements or a controlled A/B**. Both runs used locked release builds at actual 96 DPI, the same grouped timetable fixture, scratch app data and the loopback proxy. Five warm launches are a small sample. The cache-ready probe measures visible native control contents rather than displayed frame latency.

| Metric | [Timetable baseline](https://github.com/rteats/mpei-lite-win/actions/runs/47511268686) (`93f31d6`) | [First integrated BARS draft](https://github.com/rteats/mpei-lite-win/actions/runs/47514250192) (`27cb3b8`) |
| --- | ---: | ---: |
| Warm visible Schedule shell, median (range) | 28 ms (26–40) | 32 ms (26–39) |
| Warm cached timetable, median (range) | 54 ms (53–56) | 55 ms (54–57) |
| Idle private working set | 1,708,032 bytes | 1,712,128 bytes |
| Idle CPU reported over roughly 5 seconds | 0 ms | 0 ms |
| Threads while idle | 8 | 8 |
| Standalone executable | 3,105,792 bytes | 4,687,872 bytes |

The warm timing ranges overlap; they do not establish a meaningful startup regression or improvement. The executable grew by 1,582,080 bytes (about 1.51 MiB). The native BARS tab and its protected storage are lazy: the BARS smoke observed zero BARS controls or vault on Schedule startup. Opening an empty BARS vault and reaching the enabled login control took **26 ms** on one hosted launch, without a network request. This is not a real-login benchmark.

See the [local Windows checklist](../bars-auth-handoff.md#user-authorized-live-validation-still-required) for a same-laptop comparison at 100% and 200%. Real sign-in latency and authorized-account compatibility are unmeasured.

## Transport feature comparison

The normal build still uses reqwest's minimal features. The opt-in diagnostic
adds native TLS ALPN, HTTP/2 and gzip. Cargo unifies reqwest across Schedule
and BARS, so Schedule explicitly stays on HTTP/1.x with gzip disabled; in the
diagnostic build its client does still advertise HTTP/1.1 via ALPN. Windows
proxy discovery stays unchanged. The actual Windows normal dependency
graph has **135** packages including the executable; the diagnostic graph
has **146** (+11). No additional TLS backend is active (optional lockfile
entries are not the compiled graph). BARS remains lazily initialized. The
Windows CI job profiles both locked release executables on the same runner
at the same DPI against the same cached Schedule fixture and records the
standalone sizes. These small warm-launch samples do not substitute for
local Windows 10 measurements or establish sustained performance.
