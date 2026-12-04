# Performance evaluation

Use the existing Windows 10 development computer as the primary measurement environment. No separate weaker-hardware test or Compose Desktop comparison prototype is required for this experiment. Record exact hardware, OS build, compiler and release configuration with results. This does not establish performance on untested machines.

## Measurements

- Optimized release executable size (initial target <= 10 MB).
- Cold startup to visible cached timetable (initial target <= 500 ms); distinguish cold and warm starts, repeat runs, record median and tail latency.
- Schedule-only idle private working set (initial target <= 30 MB), idle CPU near zero, thread/handle counts. Measure browser and tray states separately.
- UI message-loop stalls and interaction latency under network delays, parsing, cache I/O, tab changes and resizing.
- Requests, duplicated work, background wakeups and energy impact. Compare idle baseline, tray with sync off and tray with sync on; account for AC/battery and workload.
- Human assessment of usability, information density, responsiveness and navigation.

Use WPR/WPA, Process Explorer, Task Manager, cargo-bloat and application timing logs as appropriate. Prioritize eliminating unnecessary work and lazy initialization, then optimize measured bottlenecks. No custom profiler, allocator or speculative unsafe optimizations. Keep reproducible procedures and measured results in docs/performance/; deterministic tests in CI, not noisy shared-runner performance gates.

These are initial targets, not measured results or hard release gates. Evaluate the experiment against its own targets, service reliability, human usability and maintenance cost without requiring a second implementation.
