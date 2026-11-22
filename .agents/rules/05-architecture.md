# Architecture

Asyar Light is one native Windows process. See `AGENTS.md` §5 for the invariants.

| File                      | Owns                                                            |
| ------------------------- | --------------------------------------------------------------- |
| `src/main.rs`             | Startup, the `App` state, UI callbacks, hotkey, tray, show/hide |
| `src/search.rs`           | Ranking apps and built-in commands, usage (frecency)            |
| `src/apps.rs`             | Start-menu discovery via `shell:AppsFolder`, icon rendering     |
| `src/calc.rs`             | Exchange-rate cache and download                                |
| `src/hotkey.rs`           | Recording and parsing the global hotkey                         |
| `src/settings.rs`         | Preferences file and profile folder                             |
| `src/win.rs`              | Win32: window styling, clipboard, launching, login items, theme |
| `ui/app.slint`            | The window: search view and settings view                       |
| `crates/asyar-calculator` | Math, units, dates, time zones, currency conversion (pure)      |
| `crates/asyar-search`     | Tiered fuzzy ranking (pure)                                     |
