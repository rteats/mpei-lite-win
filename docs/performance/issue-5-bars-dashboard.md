# Issue 5 BARS dashboard performance

Compare against the accepted issue 4 baseline
`56eda3821fbc68424be1e2c6419f5ef812058915`, not a debug build.
The [baseline main run](https://github.com/rteats/mpei-lite-win/actions/runs/47555697504)
reported a 5,388,288-byte regular executable, 49 ms median warm Schedule
shell, 78 ms median to cached week and 1,769,472 bytes idle private working
set on hosted Windows Server 2022 at 96 DPI.

The issue 5 Windows workflow also builds both revisions with the same
locked diagnostic feature on one runner. The shared smoke harness
imports the same offline WebView2 fixture once per revision, verifies
profile cleanup and takes five cache-only process restarts. It measures
the shell, cache-to-visible-data time, process private working set and
a Disciplines → Weekly → Disciplines round trip (issue 5 only).
No BARS service is contacted. These short hosted timings indicate
relative changes, not a guarantee or laptop result.

The runner reports JSON from `scripts/Test-Desktop.ps1 -BarsCachedProfile`
in the Windows job. See the draft PR for the completed run and results.
For local profiling, re-run the standard Schedule checks and use the same
signed-in Windows account and cached records across revisions. Record
100%/200% DPI, release mode, active process/tree memory, startup,
cached-open and report/detail interactions; do not capture private text.
