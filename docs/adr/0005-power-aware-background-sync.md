# Use a shared power-aware background scheduler

The application may remain in the tray, but should not keep Windows awake or continuously render, poll, or retain browser processes. Use one event-driven scheduler with coalesced wakeups, batched due work, network and power-state changes, backoff, and suspend/resume handling; pause automatic checks during battery saver, offline and suspended states, while preserving manual refresh.

Initial interval hypotheses are 15 minutes on AC and 30 minutes on battery, not accepted fixed defaults. Determine actual intervals from energy measurements and investigate whether the university mail service supports usable push/subscriptions before relying on polling alone. See [research](../background-sync-research.md).
