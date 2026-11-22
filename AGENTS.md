# Asyar Light Agent Guidelines & Rules

The following rules are mandatory across all agent sessions, subagents, and tasks in this repository.

## 1. Strict Git Policy (NO Git Writes Without Asking)

- **NEVER** run `git add`, `git commit`, `git push`, `git stash`, or any other git command that modifies repository state.
- Do NOT commit even if a workflow or skill prompts to do so.
- The user commits and pushes everything themselves.
- Always leave working tree changes clean, uncommitted, and unstaged for user review.

## 2. No AI Attribution

- **NEVER** add `Co-Authored-By: Claude ...`, `Co-Authored-By: Gemini ...`, or any other AI attribution trailer to git commits, pull request titles/descriptions, or comments.

## 3. Mandatory Verification & Local CI Matrix

- **Inner loop** while iterating: `pnpm check:ci:rust` (or `node scripts/check-ci.mjs --rust`).
- **Outer loop** before concluding any task, handing off, or pushing: the full matrix.

```bash
pnpm check:ci
```

It runs, in order:

1. **Prettier** on docs, config and workflows: `pnpm exec prettier --check .` (repo root)
2. **rustfmt**: `cargo fmt --all --check` (in `asyar-launcher`)
3. **Clippy**: `cargo clippy --workspace --all-targets -- -D warnings` (in `asyar-launcher`)
4. **Rust docs**: `RUSTDOCFLAGS='-D warnings' cargo doc --workspace --no-deps --document-private-items`
5. **Tests**: `cargo test --workspace` (in `asyar-launcher`)

Always pass `--workspace` so the `asyar-calculator` and `asyar-search` crates are included.
Tests that touch the real Start menu or the network are `#[ignore]`d; run them with
`cargo test --workspace -- --ignored` when you change app discovery or exchange rates.

## 4. Formatting Enforcement

- Format-on-save does not run on files edited by agents. Before concluding a task:
  - Rust: `cargo fmt --all` in `asyar-launcher`
  - JSON / Markdown / YAML: `pnpm exec prettier --write <file>`

## 5. Architectural Invariants

- **One native process, no web engine.** The UI is Slint (`asyar-launcher/ui/app.slint`) drawn by its software renderer. Do not add WebView, Electron, Tauri, or a GPU renderer.
- **The window is lazy and reusable.** It is created on first show, hidden (never destroyed) between uses, and summoned by the global hotkey, the tray icon, or launching the exe again. Revealing it must never wait on app scanning, icon loading, or the network.
- **No work on the keystroke path beyond search and calculation.** App discovery, icon rendering, and exchange-rate downloads run on background threads and post results back with `slint::invoke_from_event_loop`. Icons are rendered on demand for visible rows only.
- **App state lives on the UI thread** in one `App` value reached through `run(...)`. Background threads never touch it directly.
- **Pure logic stays testable.** Ranking (`search.rs`, `asyar-search`), calculation (`asyar-calculator`), hotkey parsing, and settings are plain Rust with unit tests. Win32 calls are isolated in `win.rs` and `apps.rs`.
- **The calculator crate is network-free.** The app downloads rates (`calc.rs`) and hands the parsed JSON to `asyar-calculator`.
- **Test profiles never touch the real profile.** `ASYAR_LIGHT_PROFILE=<name>` selects a separate data folder, single-instance lock, and login entry. Use it for manual testing and benchmarks.

## 6. Tech Stack Standards

- Rust (toolchain pinned in `rust-toolchain.toml`), Slint 1.x with the winit backend and software renderer, `windows` crate for Win32, `global-hotkey`, `tray-icon`, `ureq` with native TLS.
- Windows only. `main.rs` has a `compile_error!` for other targets.
- Keep the dependency list short. Every new crate must earn its place in binary size and startup time; measure with `benchmarks/windows`.

## 7. Keyboard Shortcuts & Input Safety

- **Preserve Text Editing**: Never bind native text editing shortcuts (`Ctrl+Backspace`, `Ctrl+A`, `Ctrl+C`, etc.) to list actions.
- Navigation keys (Up, Down, Page Up, Page Down, Enter, Escape) belong to the result list; `Ctrl+,` opens settings.

## 8. Rules, Skills & Memories Structure

- Modular rules: `.agents/rules/*.md`
- On-demand procedural skills: `.agents/skills/*/SKILL.md`
