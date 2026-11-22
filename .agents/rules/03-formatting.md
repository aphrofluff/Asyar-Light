# Code Formatting & Linters

- Editor format-on-save does not run on files created or edited by agents.
- Before concluding a task, format every touched file:
  - **Rust**: `cargo fmt --all` in `asyar-launcher`
  - **JSON / Markdown / YAML**: `pnpm exec prettier --write <file>` or `pnpm format`
  - **Slint**: keep the existing 4-space style by hand.
