# Separate the portable core from the nonblocking Win32 frontend

[ADR 0009](0009-gpui-shared-presentation.md) changes the planned presentation toolkit and permits synthetic Linux UI testing. The portable core, typed state boundary and nonblocking UI requirements below still apply. The currently shipped Windows frontend remains Win32.

Use a two-crate Cargo workspace with a portable Rust core and a Windows executable. The core owns service state and exposes typed in-process commands, queries and events; Win32 owns presentation state and updates controls only on the UI thread. Use one shared Tokio runtime for asynchronous work, with blocking operations off the UI thread and a small worker configuration determined by profiling.

No synchronization, HTTP, parsing or disk operation may freeze the interface. An outstanding request may disable only its associated action to prevent duplicate submissions; other interactions remain available. Track in-flight work, deduplicate equivalent requests, and handle stale completions and cancellation.

Port behavior rather than Kotlin implementation details, use existing regression cases and sanitized fixtures, and keep Windows-specific services behind necessary adapters. Do not introduce Android bindings, a local HTTP server or speculative abstraction layers during the experiment. Initialize services lazily and release unneeded resources; background notifications must not permanently retain a browser.
