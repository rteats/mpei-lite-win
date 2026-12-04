# Storage, security and application lifecycle

Accepted Q59–Q70, including JSON settings, database-free file storage and active session maintenance; see [research](storage-session-research.md) and [ADR 0006](adr/0006-file-based-persistence.md).

- Use versioned settings.json, public JSON snapshots and protected account-scoped private files; no embedded database initially.
- Store data under the current user's local application data directory, independent of executable location.
- Use current-user Windows DPAPI for passwords, cookies and tokens, never plaintext in settings/logs/crash exports. Encrypt private academic records, mail content and drafts with established protection; public schedules and ordinary preferences may be unencrypted. Explicitly downloaded attachments are normal user files.
- Separate opt-in saved-password settings for BARS and Mail from secure session persistence.
- BARS and Mail sessions are independent; confirmed expiry of one does not disrupt the other. Preserve cache on transient errors/expiry; explicit logout clears private records per service. Maintain existing sessions through legitimate periodic refreshes or lightweight checks under ADR 0005, avoid duplicate probes and persist renewed cookies. Do not retry credentials indefinitely or bypass server expiry/MFA. Exact timing awaits profiling.
- Detect WebView2 only when needed; offer Microsoft's official installation route if missing; native functionality remains usable.
- Show cache usage and allow per-service clearing without unintentionally deleting drafts, favorites or saved passwords. Bounded mail/attachment retention to be determined.
- Native tray icon; double-click restores main window. Menu: open, refresh, pause/resume sync, settings, exit. Close-to-tray is enabled by default and toggleable; explicit exit terminates. Existing instance restored.
- Optional start at Windows sign-in, off by default. When enabled start in tray without creating the main UI/browser or initializing unused services.
- Structured bounded rotating logs and diagnostic ZIP from first build; safe timing, stages, classifications, resource data and version only. Exclude secrets and private records before logging.
- Atomic writes and appropriate transactional behavior; isolate and recover corrupted caches without full reset. With file-based storage, use atomic replacement and recovery rules rather than assuming a database transaction.

Implementation must verify security, corruption recovery and tray behavior on Windows 10.
