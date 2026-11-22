# asyar-launcher

The Asyar Light app: a Cargo workspace whose root package builds `asyar.exe`.

| Path                      | Contents                                                      |
| ------------------------- | ------------------------------------------------------------- |
| `src/main.rs`             | Startup, app state, show/hide, hotkey, tray, UI callbacks     |
| `src/search.rs`           | Ranking apps and built-in commands; usage history             |
| `src/apps.rs`             | Start-menu discovery (`shell:AppsFolder`) and icon rendering  |
| `src/calc.rs`             | Exchange-rate cache and download                              |
| `src/hotkey.rs`           | Recording and parsing the global hotkey                       |
| `src/settings.rs`         | Preferences and the profile folder                            |
| `src/win.rs`              | Win32 helpers: window style, clipboard, launching, login item |
| `ui/app.slint`            | The window (search view and settings view)                    |
| `crates/asyar-calculator` | Math, units, dates, time zones and currency (no I/O)          |
| `crates/asyar-search`     | Tiered fuzzy ranking                                          |

```powershell
$env:ASYAR_LIGHT_PROFILE = 'dev'   # optional: use a throwaway profile
cargo run                          # debug build
cargo build --release              # target\release\asyar.exe
cargo test --workspace             # unit tests
cargo test --workspace -- --ignored  # also hit the real Start menu and rate services
```
