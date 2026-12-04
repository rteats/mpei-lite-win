# Issue #1 native shell baseline

Measured on 2026-12-04 on the Windows development computer. Windows 10 Pro 22H2 x64, build 19045.6691, AMD Ryzen 7 7840HS with Radeon 780M Graphics, 192 DPI (200%). Rust 1.99.1 (58cf8f9c3), x86_64-pc-windows-msvc, standard Cargo release optimizations and static MSVC CRT. The test launched the executable directly with scratch local app data.

| Metric | Result |
| --- | ---: |
| Release executable | 763,904 bytes (0.73 MiB) |
| First launch to visible shell, with empty settings directory | 73 ms |
| Warm launch to visible shell, nine samples | 36–47 ms, median 39 ms |
| Idle private working set | 1,384,448 bytes (1.32 MiB) |
| Idle total working set | 10,915,456 bytes (10.41 MiB) |
| Idle CPU in 15.013 s | 15.625 ms process CPU time |
| Idle thread and handle counts | 5 threads, 180 handles |

Warm launch samples in order were 47, 41, 45, 39, 45, 36, 39, 38 and 39 ms. The timer covered process creation through detection of the visible window. The first launch was not a cold-cache reboot measurement. The warm maximum is reported as an observed tail for this small sample. Idle measurements came from a warm launch after 2 seconds of settling and 15 seconds of observation. The private working set counts pages with the Shared bit clear in the Windows PSAPI working set snapshot. This baseline measures the shell and settings initialization. Cached-timetable startup, service load, browser/tray states and energy measurements belong to later milestones.

Reproduce on an interactive Windows desktop with the pinned toolchain.

```powershell
cargo build --release --locked
powershell -NoProfile -File scripts/Test-Desktop.ps1 -Profile
```

## Local native checks

- The smoke test exercised all three native tabs, the default Schedule selection, tab arrow navigation and window resizing during the 1.5 s asynchronous delay and 0.75 s blocking worker delay. It rejected a duplicate simulation and verified the independent settings dialog and diagnostics export.
- Closing settings preserved the selected tab. Closing the main window saved the geometry, and the next launch restored it. A duplicate process exited and restored the original minimized window.
- Windows reported Per-Monitor V2 DPI awareness and exposed three named page tabs through Microsoft Active Accessibility. The direct UI Automation TabItem query did not yield three items in this environment. Narrator, keyboard-only usability, monitor transitions, high contrast and human usability remain open.
- Microsoft documents the immersive dark DWM frame setting from Windows 11 build 22000. The API returned success during a temporary request on the local Windows 10 build. This measured API acceptance only. It establishes neither the rendered caption color under Dark mode nor support for dark native tab, button or menu surfaces. The shell uses Windows' standard rendering and colors. [DWM attributes](https://learn.microsoft.com/en-us/windows/win32/api/dwmapi/ne-dwmapi-dwmwindowattribute) · [Win32 theme guidance](https://learn.microsoft.com/en-us/windows/apps/desktop/modernize/ui/apply-windows-themes)
- Windows 11 and Windows 10 1809 desktop compatibility are unverified. Close-to-tray is part of the background lifecycle milestone, so window close exits after saving in this build. No university endpoints were exercised.

Early validation caught a missing architecture in the Common Controls manifest and runtime shutdown during Windows thread-local teardown. The recorded run followed both fixes and included DPI-scaled window fonts.
