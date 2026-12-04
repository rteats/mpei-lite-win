# Ship a standalone executable with authenticated updates

Publish a single rolling latest release from main, with the x64 standalone executable and an update manifest. Use an embedded public verification key and signed manifests for authenticated updates, without purchasing an Authenticode certificate for the experiment. Installation requires user consent; validate signature, version, asset identity and digest before replacement, preserve user data and recover on failure. Initial download trust is separate from updater trust, and unsigned binaries may trigger SmartScreen warnings. Do not bypass Windows protections.

Use GitHub Releases and a minimal replacement mechanism that runs after the main executable exits; never interrupt an outstanding mail send. See [development and distribution](../development-workflow.md).
