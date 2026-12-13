# Contributing to Luna

Use the project's GitHub Issues page for public bugs and feature requests when available. Use synthetic examples for prompts, provider responses, screenshots, and attachments. The [security guide](SECURITY.md) explains how to start a private report.

1. Follow the [build guide](docs/HANDOFF.md) to install the pinned toolchain and resolve locked dependencies.
2. Keep changes focused. For Rust bridge changes, regenerate and review the Dart and Rust bindings.
3. For a focused change, run only the relevant analyzer or tests and verify the affected feature on an emulator or device when needed. For shader changes, prioritize a build of the shader target and a matched visual smoke test. CI runs the broader Flutter and locked Rust suites.
4. Describe the behavior changed and the checks actually run in the pull request.

Keep Android signing files, local SDK paths, emulator data, logs, generated build outputs, and provider credentials out of commits. Preserve existing third-party license notices.

## Maintenance

See the [architecture and regression map](docs/ARCHITECTURE.md) for module ownership and targeted checks. From PowerShell 7 use `./tool/check.ps1 -Bridge` for cross-layer changes, `./tool/benchmark.ps1` for opt-in synthetic measurements and `./tool/clean.ps1` for a read-only cleanup preview. Keep every new part file and both sides of the bridge with the change. Use `./tool/verify_release.ps1 <archive>` to audit existing assets, not to publish them.

## Interface constraint

不允许出现任何小字注释和多余冗余 UI 噪声。保留操作所需的标签、状态和错误提示。
