---
name: tdd
description: Use when implementing any new feature or fixing any bug in Asyar Light. Triggers on phrases like "add X", "fix Y", "implement Z", "change how W works".
---

# Test-Driven Development

1. **Write the failing test first** next to the code it covers (`#[cfg(test)] mod tests` in the same file). Run it and watch it fail for the right reason.
2. **Make it pass** with the smallest change.
3. **Refactor** with the tests green.

Where tests go:

| Change                                    | Test it in                                   |
| ----------------------------------------- | -------------------------------------------- |
| Ranking, commands, usage                  | `src/search.rs`                              |
| Calculator or currency behaviour          | `crates/asyar-calculator` (pure, no network) |
| Hotkey recording or parsing               | `src/hotkey.rs`                              |
| Settings fields and defaults              | `src/settings.rs`                            |
| Window geometry, selection, scrolling     | pure helpers in `src/main.rs`                |
| Start-menu filtering, icon pixel handling | `src/apps.rs`                                |

Code that needs the real shell, registry or network gets an `#[ignore]`d test and a manual
check with `ASYAR_LIGHT_PROFILE=dev`. Keep Win32 calls thin so the logic around them stays
testable.

Finish with `pnpm check:ci`.
