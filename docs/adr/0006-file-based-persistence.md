# Use file-based persistence without an embedded database

Use versioned JSON for settings and structured public schedule data, and current-user DPAPI-protected structured files for credentials, session material, academic snapshots, mail cache and drafts. The Android reference already uses file snapshots, so an embedded database would add complexity without a demonstrated workload need. Keep storage boundaries portable, use atomic replacement and bounded reads, and introduce a database only if profiling demonstrates a concrete need.

See [storage and session research](../storage-session-research.md) for alternatives and recovery considerations.
