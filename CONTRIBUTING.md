# Contributing to Asyar Light

Thanks for helping. Asyar Light is deliberately small: it opens apps, calculates, and converts currencies. Changes that keep it fast and focused are the most welcome.

## Setup

1. Install [Rust](https://rustup.rs) (the pinned toolchain in `rust-toolchain.toml` installs itself) and Node.js 20+ with pnpm.
2. `pnpm install` at the repository root for Prettier and the pre-commit hook.
3. Run the app with an isolated profile so you never touch your real settings:

   ```powershell
   $env:ASYAR_LIGHT_PROFILE = 'dev'; pnpm dev
   ```

## Layout

- **`asyar-launcher/`**: the app (Rust + Slint) and its two pure crates, `asyar-calculator` and `asyar-search`.
- **`benchmarks/windows/`**: the runtime harness used to measure memory, CPU and disk use.
- **`scripts/check-ci.mjs`**: the verification matrix that CI also runs.

## Before you open a pull request

- Write tests first for behaviour changes (see `.agents/skills/tdd/SKILL.md`).
- Run `pnpm check:ci`; it must pass.
- For UI changes, run the app and check both light and dark themes.
- Measure with `benchmarks/windows` if your change could affect startup, memory or idle CPU, and include the numbers.

## Code of conduct

This project follows the [Code of Conduct](CODE_OF_CONDUCT.md).
