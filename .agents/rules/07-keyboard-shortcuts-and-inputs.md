# Keyboard Shortcuts & Input Safety

- In the search field, never hijack standard text editing shortcuts (`Ctrl+Backspace`, `Ctrl+A`, `Ctrl+C`, `Ctrl+V`, `Ctrl+X`, `Ctrl+Z`, Home, End, Left, Right).
- List navigation owns Up, Down, Page Up, Page Down, Enter and Escape. Keys are intercepted in the `capture-key-pressed` handler in `ui/app.slint` and forwarded to `App::nav`.
- Escape steps back one level: close settings, then clear the query, then hide the window.
- `Ctrl+,` opens settings. Do not add destructive actions to the result list.
- While the hotkey recorder is active, every key press goes to the recorder; the global hotkey is unregistered until recording ends.
