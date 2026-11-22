# Mandatory Local CI Verification Matrix

- **Inner loop** while iterating on Rust or Slint: `pnpm check:ci:rust`.
- **Outer loop** before concluding a task, handing off, or pushing: `pnpm check:ci`.

The matrix (see `scripts/check-ci.mjs`) is Prettier, `cargo fmt --check`, Clippy with
`-D warnings`, rustdoc with `-D warnings`, and `cargo test --workspace`, all run from
`asyar-launcher`. GitHub Actions runs the same script on `windows-latest`.

UI changes also need a manual check: run the app with an isolated profile
(`ASYAR_LIGHT_PROFILE=dev cargo run` in `asyar-launcher`), exercise the change, and look at it.
