# Working on Luna

Luna is an Android AI character chat app. Flutter owns the UI and interaction, Rust owns storage, recall and model protocols, and Kotlin integrates Android services. Messages and memories live on the device.

Start with [the handoff](docs/HANDOFF.md) for current work, constraints and remaining checks. Use [the architecture map](docs/ARCHITECTURE.md) to locate owners and focused tests. Consult [development history](docs/DEV_SUMMARY.md) only for relevant decisions or evidence.
For fast code navigation, run `python tool/locate.py <topic>` (or `python tool/locate.py` for the 14-domain overview) and read `docs/ARCHITECTURE.md` before scanning. Skip `rust/src/frb_generated.rs`, `lib/src/rust/`, and `docs/DEV_SUMMARY.md` unless inspecting generated bindings or historical decisions.

- Check Git status and read the actual implementation and tests before changing anything. Preserve other work. Address the root cause with a focused diff. Avoid speculative abstractions, silent fallbacks and unrelated cleanup.
- Follow [contribution guidance](CONTRIBUTING.md) and the handoff's data and UI contracts. Keep private and group data separate. Use synthetic fixtures. Never log credentials, use a paid provider or record audio without explicit authorization.
- Run the smallest test or build that exercises the change. For bridge changes regenerate both sides and compare with `./tool/check.ps1 -Bridge`. Keep tests meaningful and name anything left unverified.
- When wrapping up, review the actual diff and leave a concise handoff if behavior, remaining work or evidence changed. Keep machine-specific notes outside this repository. Avoid copying live Git status or duplicating historical logs.
