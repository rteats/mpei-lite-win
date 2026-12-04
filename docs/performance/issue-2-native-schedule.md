# Issue #2: cached schedule startup

The release smoke script creates its own scratch local-app-data directory. It seeds a synthetic selected target, favorite alias, recent targets, and two versioned schedule weeks. A held loopback HTTPS proxy handshake exercises the real shared-runtime request path without exposing university data or requiring access to the university. The fixture checks that a cached week is already visible while that request is pending, that navigating to a historical week is responsive, and that failures with and without a cache allow recovery. It also checks filter isolation, alias search and persistence through an immediate close.

## Reproduce on a Windows desktop

```powershell
cargo build --release --locked
powershell -NoProfile -File scripts/Test-Desktop.ps1 -ScheduleProfile
```

The optional schedule profile measures five warm launches of the release, process creation to visible shell, and process creation to a visible synthetic cached week. It records release executable size, process private and total working set, idle CPU over five seconds, and actual DPI. It does not report cold-cache startup or performance under real university network latency. The fixture runs without touching existing user data; close any running MPEI Lite Win first.

Hosted Windows measurements are runner evidence, not measurements on the project's Windows 10 22H2 development computer. Local human validation should also cover typing in Cyrillic, tab and list navigation, Narrator and high contrast, 200% DPI, a real unauthenticated refresh, and normal disconnect/retry. The full timetable grid and lesson details are deliberately deferred to issue #3.
