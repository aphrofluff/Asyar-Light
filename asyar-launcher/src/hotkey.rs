//! Converting between recorded key presses, the settings string and
//! `global_hotkey::HotKey`.

use global_hotkey::hotkey::HotKey;
use slint::platform::Key;

/// Builds a settings string such as `Ctrl+Shift+K` from a key press seen in
/// the hotkey recorder. Returns `None` for presses that cannot be a hotkey
/// (a modifier on its own, or a plain key without a modifier).
pub fn from_key_press(
    text: &str,
    ctrl: bool,
    alt: bool,
    shift: bool,
    meta: bool,
) -> Option<String> {
    let key = key_name(text)?;
    let function_key =
        key.starts_with('F') && key.len() > 1 && key[1..].chars().all(|c| c.is_ascii_digit());
    if !(ctrl || alt || meta) && !function_key {
        return None;
    }
    let mut parts = Vec::new();
    if ctrl {
        parts.push("Ctrl".to_string());
    }
    if alt {
        parts.push("Alt".to_string());
    }
    if shift {
        parts.push("Shift".to_string());
    }
    if meta {
        parts.push("Win".to_string());
    }
    parts.push(key);
    Some(parts.join("+"))
}

/// The modifiers in the order a hotkey is written: `Ctrl+Alt+Shift+Win+K`.
pub const MODIFIERS: [&str; 4] = ["Ctrl", "Alt", "Shift", "Win"];

/// The name of the modifier key a key event is for, or `None` for any other
/// key. Left and right keys count as the same modifier.
pub fn modifier_name(text: &str) -> Option<&'static str> {
    let c = text.chars().next()?;
    let is = |key: Key| char::from(key) == c;
    if is(Key::Control) || is(Key::ControlR) {
        Some("Ctrl")
    } else if is(Key::Alt) || is(Key::AltGr) {
        Some("Alt")
    } else if is(Key::Shift) || is(Key::ShiftR) {
        Some("Shift")
    } else if is(Key::Meta) || is(Key::MetaR) {
        Some("Win")
    } else {
        None
    }
}

fn key_name(text: &str) -> Option<String> {
    let mut chars = text.chars();
    let c = chars.next()?;
    if chars.next().is_some() {
        return None;
    }
    if c == ' ' {
        return Some("Space".into());
    }
    if c.is_ascii_alphanumeric() {
        return Some(c.to_ascii_uppercase().to_string());
    }
    let named = [
        (Key::F1, "F1"),
        (Key::F2, "F2"),
        (Key::F3, "F3"),
        (Key::F4, "F4"),
        (Key::F5, "F5"),
        (Key::F6, "F6"),
        (Key::F7, "F7"),
        (Key::F8, "F8"),
        (Key::F9, "F9"),
        (Key::F10, "F10"),
        (Key::F11, "F11"),
        (Key::F12, "F12"),
    ];
    if let Some((_, name)) = named.iter().find(|(k, _)| char::from(*k) == c) {
        return Some((*name).to_string());
    }
    match c {
        '`' | ',' | '.' | '/' | ';' | '\'' | '[' | ']' | '\\' | '-' | '=' => Some(c.to_string()),
        _ => None,
    }
}

/// Parses a settings string. `Win` and `Ctrl` are accepted as spelled in the UI.
pub fn parse(label: &str) -> Option<HotKey> {
    let normalized: Vec<String> = label
        .split('+')
        .map(|part| match part.trim() {
            "Win" => "super".to_string(),
            "Ctrl" => "control".to_string(),
            other => other.to_string(),
        })
        .collect();
    normalized.join("+").parse().ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn modifier_keys_are_named_and_others_are_not() {
        let text = |key: Key| char::from(key).to_string();
        assert_eq!(modifier_name(&text(Key::Control)), Some("Ctrl"));
        assert_eq!(modifier_name(&text(Key::ControlR)), Some("Ctrl"));
        assert_eq!(modifier_name(&text(Key::AltGr)), Some("Alt"));
        assert_eq!(modifier_name(&text(Key::ShiftR)), Some("Shift"));
        assert_eq!(modifier_name(&text(Key::Meta)), Some("Win"));
        assert_eq!(modifier_name("k"), None);
        assert_eq!(modifier_name(&text(Key::Escape)), None);
        assert_eq!(modifier_name(""), None);
    }

    #[test]
    fn records_modifier_combinations() {
        assert_eq!(
            from_key_press(" ", false, true, false, false).as_deref(),
            Some("Alt+Space")
        );
        assert_eq!(
            from_key_press("k", true, false, true, false).as_deref(),
            Some("Ctrl+Shift+K")
        );
        assert_eq!(
            from_key_press("1", false, false, false, true).as_deref(),
            Some("Win+1")
        );
    }

    #[test]
    fn rejects_plain_keys_but_allows_function_keys() {
        assert_eq!(from_key_press("a", false, false, false, false), None);
        assert_eq!(from_key_press("a", false, false, true, false), None);
        let f9 = char::from(Key::F9).to_string();
        assert_eq!(
            from_key_press(&f9, false, false, false, false).as_deref(),
            Some("F9")
        );
        let shift_only = char::from(Key::Shift).to_string();
        assert_eq!(from_key_press(&shift_only, false, false, true, false), None);
    }

    #[test]
    fn every_recorded_label_parses() {
        for label in ["Alt+Space", "Ctrl+Shift+K", "Win+1", "F9", "Ctrl+Alt+,"] {
            assert!(parse(label).is_some(), "{label} did not parse");
        }
        assert!(parse("Alt+").is_none());
        assert!(parse("Nonsense+Q").is_none());
    }
}
