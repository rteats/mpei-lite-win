# Background synchronization research (Q45)

Status: adaptive scheduling approach accepted (Q45); exact intervals remain pending profiling. No Windows battery benchmark has been run.

Windows 10 supports coalescable timers and power notifications. Prefer an event-driven shared scheduler, a coalesced timer for genuinely periodic requests, network connectivity events as hints, and power/suspend/resume notifications; do not keep the browser alive for background checks or wake the machine from sleep. No busy waits or high-resolution timers. Batch due service work, bound retries with backoff, suspend when authentication expires, and avoid catch-up bursts after resume. Manual refresh remains available.

Provisional policy for both BARS and Mail: 15 minutes on AC, 30 minutes on battery, pause during battery saver or offline/suspended states, one overdue refresh after resume/connectivity restoration. These numbers are hypotheses, not accepted defaults. The Android reference uses periodic OWA polling; investigate whether server push/subscriptions are available for the actual university service and authentication flow before committing to polling alone.

Measure on Windows 10 laptop using WPR/WPA or equivalent power diagnostics: idle baseline vs tray with sync off vs tray with sync on, CPU wakeups, network traffic, working set and energy over comparable runs; control power state and workload. No zero-impact claim.

## References

- [Microsoft: About Power Management](https://learn.microsoft.com/en-us/windows/win32/power/about-power-management)
- [SetCoalescableTimer](https://learn.microsoft.com/en-us/windows/win32/api/winuser/nf-winuser-setcoalescabletimer)
- [SetWaitableTimerEx](https://learn.microsoft.com/en-us/windows/win32/api/synchapi/nf-synchapi-setwaitabletimerex)
- [RegisterPowerSettingNotification](https://learn.microsoft.com/en-us/windows/win32/api/winuser/nf-winuser-registerpowersettingnotification)
- [Power Setting GUIDs](https://learn.microsoft.com/en-us/windows/win32/power/power-setting-guids)
- [System Power Status](https://learn.microsoft.com/en-us/windows/win32/api/winbase/ns-winbase-system_power_status)
