# Issue #1 native shell baseline

Measured on 2026-12-04 on the Windows development computer. Windows 10 Pro 22H2 x64, build 19045.6691, AMD Ryzen 7 7840HS with Radeon 780M Graphics, 192 DPI (200%). Rust 1.99.1 (58cf8f9c3), x86_64-pc-windows-msvc, standard Cargo release optimizations and static MSVC CRT. The test launched the executable directly with scratch local app data.

| Metric | Result |
| --- | ---: |
| Release executable | 764,416 bytes (0.73 MiB) |
| First launch to visible shell, with empty settings directory | 74 ms |
| Warm launch to visible shell, nine samples | 35–104 ms, median 46 ms |
| Idle private working set | 1,556,480 bytes (1.48 MiB) |
| Idle total working set | 12,021,760 bytes (11.46 MiB) |
| Idle CPU in 15.013 s | 0 ms reported process CPU time |
| Idle thread and handle counts | 8 threads, 193 handles |

Warm launch samples in order were 104, 46, 35, 46, 35, 51, 60, 42 and 47 ms. The timer covered process creation through detection of the visible window. The first launch used the machine's existing OS file cache. The warm maximum is reported as an observed tail for this small sample. Idle measurements came from a warm launch after 2 seconds of settling and 15 seconds of observation. The private working set counts pages with the Shared bit clear in the Windows PSAPI working set snapshot. This baseline measures the shell and settings initialization. Cached-timetable startup, service load, browser/tray states and energy measurements belong to later milestones.

Reproduce on an interactive Windows desktop with the pinned toolchain.

```powershell
cargo build --release --locked
powershell -NoProfile -File scripts/Test-Desktop.ps1 -Profile
```

## Local native checks

- The smoke test exercised all three native tabs, the default Schedule selection, tab arrow navigation and window resizing during the 1.5 s asynchronous delay and 0.75 s blocking worker delay. It rejected a duplicate simulation and verified the independent settings dialog and diagnostics export.
- Closing settings preserved the selected tab. Closing the main window saved the geometry, and the next launch restored it. A duplicate process exited and restored the original minimized window.
- Windows reported Per-Monitor V2 DPI awareness and exposed three named page tabs through Microsoft Active Accessibility. The desktop inspection tool also identified all three tab items and their labels. The standalone .NET UI Automation query did not return all three items. Narrator, monitor transitions, high contrast and human usability remain open.
- Desktop inspection showed readable Cyrillic labels in the main window and settings dialog at 200%. Actual keyboard input exercised Ctrl+2, Ctrl+Tab, Ctrl+Shift+Tab and Alt+F4. Dumpbin listed only Windows system imports for the executable.
- Microsoft documents the immersive dark DWM frame setting from Windows 11 build 22000. The API returned success during a temporary request on the local Windows 10 build. This measured API acceptance only. It establishes neither the rendered caption color under Dark mode nor support for dark native tab, button or menu surfaces. The shell uses Windows' standard rendering and colors. [DWM attributes](https://learn.microsoft.com/en-us/windows/win32/api/dwmapi/ne-dwmapi-dwmwindowattribute) · [Win32 theme guidance](https://learn.microsoft.com/en-us/windows/apps/desktop/modernize/ui/apply-windows-themes)
- Windows 11 and Windows 10 1809 desktop compatibility are unverified. Close-to-tray is part of the background lifecycle milestone, so window close exits after saving in this build. No university endpoints were exercised.

Early validation caught a missing architecture in the Common Controls manifest and runtime shutdown during Windows thread-local teardown. The recorded run followed both fixes and included DPI-scaled window fonts.

## PR #12 review retest

The corrected release was measured on the same Windows 10 machine at 192 DPI with the same pinned compiler and release configuration.

| Metric | Baseline | Review retest |
| --- | ---: | ---: |
| Executable size | 764,416 bytes | 771,584 bytes |
| First launch with empty settings | 74 ms | 103 ms |
| Warm launch median, nine samples | 46 ms | 46 ms |
| Observed warm launch range | 35–104 ms | 41–64 ms |
| Idle private working set | 1,556,480 bytes | 1,310,720 bytes |
| Idle total working set | 12,021,760 bytes | 9,732,096 bytes |
| Process CPU during 15 s idle | 0 ms reported | 0 ms reported |
| Idle threads and handles | 8 / 193 | 5 / 160 |

The executable grew by 7 KiB (0.94%). Warm launch samples were 41, 44, 45, 64, 42, 46, 57, 47 and 50 ms. The warm median was unchanged. The single first launch was 29 ms slower. An intermediate run during concurrent toolchain compilation had a 325 ms warm median and a 629 ms blocked-settings launch. The 200 ms timer bounds the wait for settings once the UI thread can process the timer. OS scheduling and process startup add to end-to-end time.

- An NTFS oplock blocked the actual settings read. The previous binary failed to show a window within 1.5 s. The corrected binary showed a responsive window in 255 ms. The smoke confirmed the late completion through the diagnostics journal, checked that it did not reposition the visible window, and verified that an explicit move was saved. It also checked that closing an untouched fallback window or closing while the read was still blocked preserved previously saved placement.
- Worker tests injected blocking-task panics and rejected submissions. The Windows smoke forced diagnostics writes to fail and checked that both the simulation and export actions re-enabled.
- MSAA returned three named tabs. The native `CUIAutomation8` client also returned all three `TabItem` names through the Windows MSAA proxy. The legacy .NET client classified `SysTabControl32` as a pane with zero children. Removing its process-local provider callback in a separate diagnostic run returned a tab with three children. The discrepancy was in the managed client's provider path. The app continues to use the standard Win32 tab. [Microsoft UI Automation control support](https://learn.microsoft.com/en-us/windows/win32/winauto/uiauto-controlsupport)
- High contrast was enabled temporarily on Windows 10. The running Schedule and BARS tabs, their labels and the Schedule button rendered with readable system contrast colors, and Ctrl+1/Ctrl+2 worked. The original palette and settings were restored. Narrator started, but the environment did not permit a verified speech or reading-order check. Human validation remains pending.

To reproduce the native UI Automation probe, build it in an x64 Visual Studio Native Tools prompt, launch the release, then run the probe while the main window is open.

```bat
cl /nologo /EHsc /utf-8 scripts\Check-UiaTabs.cpp /Fotarget\Check-UiaTabs.obj /Fetarget\Check-UiaTabs.exe ole32.lib oleaut32.lib user32.lib
target\Check-UiaTabs.exe
```
