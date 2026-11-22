---
name: dev-environment
description: Reference for the Asyar Light repository layout, running and testing the app locally, CI, and releases. Use when setting up the project, running the app, debugging the build, touching CI workflows, or cutting a release.
---

# Asyar Light Development Environment

## Layout

- `asyar-launcher/`: the app. A Cargo workspace whose root package builds `asyar.exe`.
  - `src/`: Rust sources (see `.agents/rules/05-architecture.md`).
  - `ui/app.slint`: the UI, compiled by `build.rs` through `slint-build`.
  - `crates/asyar-calculator`, `crates/asyar-search`: pure library crates.
  - `icons/icon.ico`: embedded as resource 1, used by the exe and the tray icon.
- `benchmarks/windows/`: the runtime harness used for performance audits.
- `scripts/check-ci.mjs`: the CI matrix, run locally and in GitHub Actions.
- Root `package.json`: only Prettier, husky and lint-staged for docs and config.

## Everyday commands

```bash
pnpm install                     # dev tooling (Prettier, git hooks)
pnpm dev                         # cargo run (debug build)
pnpm build                       # optimized build: asyar-launcher/target/release/asyar.exe
pnpm check:ci                    # full verification matrix
```

Run against a throwaway profile so testing never touches your real settings, usage or login entry:

```powershell
$env:ASYAR_LIGHT_PROFILE = 'dev'; cargo run --manifest-path asyar-launcher/Cargo.toml
```

The app starts visible when launched directly and hidden with `--autostart`. Launching the exe
again shows the running instance. Logs go to `%APPDATA%\org.asyar.light[.<profile>]\asyar.log`.

## Releases

Push a `v*` tag. `.github/workflows/release-launcher.yml` runs the CI matrix on Windows, builds
the release exe and attaches `AsyarLight-<tag>-windows-x64.exe` to the GitHub release.
