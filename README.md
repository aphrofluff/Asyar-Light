<div align="center">
  <img src="./asyar-launcher/icons/app-icon.png" width="112" height="112" alt="Asyar Light app icon">
  <h1>Asyar Light</h1>
  <p>A small, native Windows launcher for opening apps, quick math and currency conversion.</p>
  <p>A fork of <a href="https://github.com/Xoshbin/asyar">Asyar</a>, rebuilt without a web engine.</p>
</div>

## What it does

Press the hotkey (default <kbd>Alt</kbd>+<kbd>Space</kbd>) and start typing.

- **Open apps.** Everything in the Start menu, classic and Store apps alike, ranked by how well the name matches and how often you open it.
- **Calculate.** `3+4*12`, `15% of 80`, `sqrt 2`, `5 ft to cm`, `time in tokyo`, `days until christmas`.
- **Convert currencies.** `120 usd to eur`, `50 gbp`, `0.1 btc to usd`. Rates are cached and refreshed every six hours.

<kbd>Enter</kbd> opens the app or copies the answer. <kbd>Esc</kbd> clears the search, then hides the window. <kbd>Ctrl</kbd>+<kbd>,</kbd> opens settings: hotkey, open at login, theme, default currency and number format.

## Why it is light

One Rust process draws one window with [Slint](https://slint.dev)'s software renderer. There is no browser engine, no Node, no GPU context and no background services. Apps come straight from the shell's Apps folder, icons are rendered only for the rows on screen, and the only network traffic is the public exchange-rate download.

## Install

Download `AsyarLight-<version>-windows-x64.exe` from the [releases](../../releases) and run it. It is a single portable executable; turn on **Open at login** in settings to start it with Windows. Settings and usage history live in `%APPDATA%\org.asyar.light`.

## Build from source

Requirements: Windows 10 or 11, the Rust toolchain from `rust-toolchain.toml` (installed automatically by `rustup`), and Node.js 20+ with pnpm for the formatting tools.

```bash
pnpm install       # Prettier and git hooks
pnpm dev           # run a debug build
pnpm build         # asyar-launcher/target/release/asyar.exe
pnpm check:ci      # formatting, lints, docs and tests
```

## Privacy

Nothing you type leaves your computer. Asyar Light fetches public exchange rates from exchangerate-api.com and CoinGecko and sends nothing else. There is no telemetry, account or update check.

## Licensing

Asyar Light is licensed under the GPL-3.0 license. See [LICENSE](LICENSE).
