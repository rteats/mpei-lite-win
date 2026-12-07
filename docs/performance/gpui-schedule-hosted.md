# Hosted GPUI Schedule first-run comparison

Compare the actual optimized GPUI Schedule executable with the unchanged Win32 app rebuilt from the same commit, not the small GPUI feasibility window or an assumed historical release binary. The Windows draft job records the exact executable sizes, SHA-256 digests, platform, raw pairs and summary. No app, publishing, update-feed or runtime settings change.

## Reproduce

On an unlocked Windows x64 desktop, build both executables through the pinned Cargo release commands used by the GPUI workflow. No other instance should be running. Use the existing smoke driver and report tool from the repository root:

```powershell
./experiments/gpui-smoke/smoke-windows.ps1 `
  -Executable experiments/gpui-smoke/target/release/mpei-gpui-schedule.exe `
  -BaselineExecutable target/release/mpei-lite-win.exe `
  -Schedule -CompareSchedule -MeasureSettledIdle -Samples 5 -IdleSeconds 2 -NoScreenshots `
  -OutputDirectory gpui-performance-windows
python experiments/gpui-smoke/report_windows_performance.py `
  gpui-performance-windows/windows-metrics.json `
  --require-settled --output gpui-performance-windows/windows-comparison.json
```

The driver alternates which executable runs first, opens only one process at a time, and uses an empty disposable APPDATA and LOCALAPPDATA per run, without credentials or service input. It measures to a visible native window for both. The GPUI render trace is separate and is not a Win32 paint measurement. The targeted comparison performs no keyboard or mouse steps after taking the idle readings; separate smoke cases cover native input.

The launch-adjacent CPU sample begins right after the visible window (and first render trace for GPUI). With `-MeasureSettledIdle`, the same process then waits eight seconds without input; a separate ten-second CPU delta excludes launch and that wait. `--require-settled` rejects a legacy, incomplete or invalid settled sample. The original short comparison remains available by omitting both switches.

The report shows median and observed maximum from five pairs. Idle CPU is expressed as a percentage of one logical core. Working-set readings are process memory, not GPU memory. The hosted runner uses normal OS caching, and the processes may perform different first-run work; this is not a cold-cache controlled benchmark or a matched timetable rendering workload.

Use exact runner results as a first indication of cost, not a threshold. Device startup to a cached timetable, input responsiveness, physical GPU and power behavior, and the existing [performance targets](README.md) remain for the consolidated Windows acceptance round.
