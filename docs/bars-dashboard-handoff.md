# Native BARS dashboard, planning and grade changes (issue 5)

Baseline: `56eda3821fbc68424be1e2c6419f5ef812058915`. Behavioral
reference: Android `70d3683f5f12125f6272311ecbbef29a86c3e62c`
(`BarsOverviewPolicy`, `BarsReportPresentation`, discipline detail,
`BarsGradeCalculator`, `BarsAutoPlan`, `BarsAutoPlanner` and
`BarsGradeChanges`).

## Boundaries

- The Win32 dashboard is created only on the first visit to BARS. It uses
  native tabs, a report ListView and native buttons/selectors. Column
  sorting, row and scroll positions, and week selection belong to the
  view; scope changes clear those and any hypothetical scenario.
- The portable core aligns report cells and computes projections. It
  retains actual values and real week numbers; cells that are unavailable
  stay empty. Distinct grade entries, dates and status text are not
  collapsed into a fabricated value.
- The forecast searches for the lowest attainable weighted score at or
  above 4.20 with Android's tie-breaking; the separate automatic planner
  starts at 3 and spends grade steps in decreasing-weight priority. Both
  preserve all official marks and sum the supplied weights without
  normalizing them. Unrealistic, incomplete and oversized input is
  explained instead of being silently repaired. The 4.20 target is a
  discipline score, not a promise of an automatic exam mark. The bounded
  exact forecast runs off the UI thread on the shared runtime.
- The previous verified snapshot is the grade-change baseline. Pending
  changes and the snapshot are committed by the existing serialized DPAPI
  worker in the same encrypted account record. Reading an older issue 4
  record is compatible; the first verified sync initializes its tracker.
  Acknowledgement names the observations that were actually reviewed and
  only clears the indicator after a durable write. Logout and account
  switching use the existing protected cleanup path. No new store,
  authentication flow, transport workaround or server activity was added.
- Hypothetical grades are in-memory only, do not modify official marks and
  are discarded when the discipline's relevant inputs or account/semester
  change. They remain available during offline viewing; restart is not
  promised to preserve them. There's no automatic synchronization or
  notification delivery in this issue; transport research is issue 16.

## Authorized Windows validation

Use the unsigned baseline executable for live testing; verify the
artifact's SHA-256 and do not send credentials, verification codes, private
HTML, student identifiers or grade data to the project.

1. With an authorized cached account, launch on Windows 10 at 100% and
   200% DPI. Open BARS while offline. Verify freshness, column labels,
   keyboard Tab/arrow navigation, the four reports, sorting and the
   current week/attendance alignment. Check a narrow window and high
   contrast. The browser should not start.
2. Open a discipline using Enter. Check assessment, instructor, weights,
   weeks, official grades and dates against Android. Try both forecasts
   and auto planning, including low actual marks, missing weights and
   under-100% weights. Only ungraded activities may take 3–5 in the plan.
3. Switch services and come back; keep the same section and row/detail.
   Refresh online; confirm stable selection and unchanged actual marks,
   and verify stale plans are not reused after a relevant official edit.
   Unplug during refresh: the original data and freshness remain usable.
4. The first verified refresh should not report existing marks as new.
   When a real grade is posted or corrected, confirm the applicable
   discipline/activity is marked. Restart offline before acknowledgement
   and check that it stays marked. Acknowledge, restart, and check it does
   not reappear. Verify logout removes both the snapshot and change state.
5. Export the Settings diagnostic archive. It should contain only the
   existing stage classifications and elapsed times, with no report or
   solver input/output. Live data is never part of hosted CI.

See [hosted measurements](performance/issue-5-bars-dashboard.md). Hosted
Windows 2022 smoke and synthetic fixtures do not establish Windows 10
visual quality, live BARS report parity, or laptop startup costs.
