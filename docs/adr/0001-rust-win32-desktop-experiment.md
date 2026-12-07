# Build the Windows experiment in Rust with Win32

MPEI Lite needs a low-overhead Windows 10 desktop client to evaluate the traditional native desktop application approach. We will build the experiment in the separate `rteats/mpei-lite-win` repository using Rust and Win32, taking the existing Android application's functionality as the reference but excluding the campus map. The Android application retains Jetpack Compose; the experiment does not commit Android to a Rust migration or settle the long-term shared-core strategy.

**Status:** Historical Win32 baseline. [ADR 0009](0009-gpui-shared-presentation.md) supersedes the Win32-only presentation decision and describes the gate for switching releases. The Rust core, Windows production target and Android scope remain unchanged.

## Context

The alternatives considered included Compose Desktop, GPUI, Slint, and other desktop GUI stacks. Direct Win32 was chosen for this experiment to assess native controls and resource consumption without a JVM or a custom cross-platform GUI framework. Performance advantages must be measured, not assumed.

Behavioral reference at the start of the interview: [MPEI Lite Android](https://github.com/rteats/mpei-lite/tree/70d3683f5f12125f6272311ecbbef29a86c3e62c). The precise feature scope, compatibility baseline, performance budget and distribution strategy were still open at the time of this decision.
