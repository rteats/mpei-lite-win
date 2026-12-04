# Establish behavioral parity before sharing implementation

The Windows experiment will implement the Android application's observable behavior in Rust, guided by a written behavioral contract and corresponding regression tests. Keep the Rust core independent of Win32 so Android could consume it later, but do not modify the Android project or introduce UniFFI during this experiment. This deliberately accepts temporary implementation duplication to avoid coupling the experiment to an Android migration.

The Android repository at the reference revision in ADR 0001 is the initial source of behavior; intentional desktop differences must be documented. This decision does not imply a guarantee of current or future parity before the tests exist.
