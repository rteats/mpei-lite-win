# Storage and session maintenance research

Q59 and Q64 resolved: JSON settings (not INI), file-based persistence, and active session maintenance accepted.

## Q59: file-based persistence

The Android reference (70d3683f5f12125f6272311ecbbef29a86c3e62c) uses FileScheduleCache, BarsSnapshotStore and MailCache with JSON/structured snapshots and atomic file writes. MailCache encrypts account-scoped folder lists, bodies and drafts. No general-purpose database is required by that existing implementation.

Use settings.json for preferences and JSON files for structured public schedule data and per-account DPAPI-protected structured files for credentials, sessions, academic snapshots, folder summaries, cached bodies and drafts. Avoid legacy Win32 profile APIs, which Microsoft documents as compatibility APIs with registry mapping. Keep settings/schema versioned, bounded reads, atomic replacement and serialized per-file writers; use opaque safe path keys and avoid plaintext temporary files. File-level atomicity is not a multi-file transaction; ensure recovery of checkpoints and snapshots with idempotent ordering. Scan bounded cached mail summaries in memory; introduce a database only if measurements demonstrate a need. Exact limits and file organization remain implementation details.

- [Microsoft GetPrivateProfileString](https://learn.microsoft.com/en-us/windows/win32/api/winbase/nf-winbase-getprivateprofilestring)
- [Microsoft CryptProtectData](https://learn.microsoft.com/en-us/windows/win32/api/dpapi/nf-dpapi-cryptprotectdata)
- [redb documentation](https://docs.rs/redb/latest/redb/) (possible later alternative)

## Q64: maintain authenticated sessions

Android reference: OwaSessionHealth schedules a network-constrained 30-minute WorkManager probe even when Mail is closed; OwaAuthProbe POSTs sessiondata.ashx and notes the request MAY extend the remote idle timeout; MpeiNeoApp checks mail every 15 minutes while started; MailNotifications polls at configurable 15/30/60 minutes (default 30). OwaMailRepository and OwaAuthProbe apply Set-Cookie renewals. BarsHttpClient saves verified sessions after successful refreshMain and restores/validates sessions. These facts do not establish that the university has no session expiry or that Windows polling will prevent it.

Accepted: coalesce legitimate data refresh and lightweight session health checks under ADR 0005, with independent service state and persisted cookie renewal. Avoid duplicate probes after a recent successful refresh; honor cookie attributes, origin and expiry, classify transient failures separately from confirmed expiry. No wake from sleep, no browser kept alive for periodic checks, pause on battery saver, and no repeated background credential submissions or bypass of MFA/server-imposed limits. Verify sessions after resume if due. Measure actual timeout and renewal behavior and energy cost before fixing intervals.
