# BARS behavior contract

Reference: Android revision [70d3683](https://github.com/rteats/mpei-lite/tree/70d3683f5f12125f6272311ecbbef29a86c3e62c). Relevant sources include BarsHttpClient, BarsNativeAuthViewModel, BarsAuthenticatedRoutes, BarsGradeCalculator, BarsAutoPlan, BarsGradeChanges and BarsOverviewPolicy.

- Restore and verify saved sessions; native HTTP authentication first, WebView2 only if required. Distinguish expired sessions from transient network or parsing errors.
- Preserve verification-code delivery (including MAX), separate delivery and confirmation, disable duplicate requests, respect server limits and classify failures.
- Support student and deputy group-leader landing flows; access only the authenticated user's own academic records. Never guess a student when identity is ambiguous. Group administration is out of scope.
- Validate trusted HTTPS origins and student-scoped routes; main and summary must refer to the same student.
- Preserve all four overview sections: Дисциплины, По неделям, Посещаемость, Контрольные. Use native tables where appropriate, meaningful sorting and last-update time.
- Port discipline details, weighted grade calculation and automatic grade planning including the 4.2 target. Match Android results for identical inputs.
- Detect new and corrected grades only within the same student and semester. First successful sync establishes baseline; highlight changes until acknowledged.
- Preserve cached records when offline or session expires, clearly show freshness/login requirement; explicit logout clears private records and account switches never expose the prior student's grades.
- Native Windows notifications for newly detected grades, independently toggleable from Mail, click opens relevant discipline. No additional background process.
- Diagnostics contain safe classified stages/errors and numeric HTTP statuses, never passwords, verification codes, cookies, student IDs or private records.

## Background synchronization

The adaptive approach is accepted in [ADR 0005](adr/0005-power-aware-background-sync.md). Exact intervals remain subject to energy profiling. See [research](background-sync-research.md).
