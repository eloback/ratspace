use anyhow::{Context, Result, bail};
use crossterm::event::{KeyCode, KeyModifiers};
use smithay::input::keyboard::{Keysym, keysyms};

use crate::{config::MultiplexerBinding, multiplexer::MultiplexerAction};

/// A validated multiplexer key binding ready for input matching.
pub(super) struct KeyBinding {
    /// Key code that triggers this action.
    pub(super) key: KeyCode,
    /// Modifiers required with the key.
    pub(super) modifiers: KeyModifiers,
    /// Action invoked by the key combination.
    pub(super) action: MultiplexerAction,
}

/// Parses the configured multiplexer bindings and rejects unknown keys or modifiers.
pub(super) fn resolve_multiplexer_bindings(
    bindings: &[MultiplexerBinding],
    leader: &str,
) -> Result<Vec<KeyBinding>> {
    let modifiers = parse_modifiers(leader).context("invalid multiplexer leader modifier")?;
    if modifiers.is_empty() {
        bail!("multiplexer leader modifier must not be empty");
    }

    let mut resolved = Vec::with_capacity(bindings.len());
    for binding in bindings {
        let key = parse_key(&binding.key)
            .with_context(|| format!("unknown key {:?} in multiplexer binding", binding.key))?;
        let additional_modifiers = if binding.with.trim().is_empty() {
            KeyModifiers::empty()
        } else {
            parse_modifiers(&binding.with).with_context(|| {
                format!("invalid modifiers for multiplexer key {:?}", binding.key)
            })?
        };
        let modifiers = modifiers | additional_modifiers;

        if resolved
            .iter()
            .any(|existing: &KeyBinding| existing.key == key && existing.modifiers == modifiers)
        {
            bail!("duplicate multiplexer key binding for {:?}", binding.key);
        }

        resolved.push(KeyBinding {
            key,
            modifiers,
            action: binding.action,
        });
    }
    Ok(resolved)
}

/// Converts a configured key name into a Crossterm key.
fn parse_key(key: &str) -> Option<KeyCode> {
    let key = key.trim().to_ascii_lowercase();
    if let Some(number) = key
        .strip_prefix('f')
        .and_then(|number| number.parse::<u8>().ok())
        && (1..=35).contains(&number)
    {
        return Some(KeyCode::F(number));
    }

    Some(match key.as_str() {
        "backspace" => KeyCode::Backspace,
        "tab" => KeyCode::Tab,
        "enter" | "return" => KeyCode::Enter,
        "escape" | "esc" => KeyCode::Esc,
        "home" => KeyCode::Home,
        "left" | "arrowleft" => KeyCode::Left,
        "up" | "arrowup" => KeyCode::Up,
        "right" | "arrowright" => KeyCode::Right,
        "down" | "arrowdown" => KeyCode::Down,
        "pageup" | "page_up" => KeyCode::PageUp,
        "pagedown" | "page_down" => KeyCode::PageDown,
        "end" => KeyCode::End,
        "insert" => KeyCode::Insert,
        "delete" => KeyCode::Delete,
        "space" => KeyCode::Char(' '),
        _ => {
            let mut chars = key.chars();
            let character = chars.next()?;
            if chars.next().is_some() {
                return None;
            }
            KeyCode::Char(character)
        }
    })
}

/// Parses the modifier expression used by a key binding.
pub(super) fn parse_modifiers(expression: &str) -> Result<KeyModifiers> {
    let mut modifiers = KeyModifiers::empty();
    for modifier in expression
        .split('|')
        .map(str::trim)
        .filter(|modifier| !modifier.is_empty())
    {
        modifiers |= match modifier.to_ascii_lowercase().as_str() {
            "control" | "ctrl" => KeyModifiers::CONTROL,
            "alt" => KeyModifiers::ALT,
            "shift" => KeyModifiers::SHIFT,
            "super" | "cmd" | "command" | "meta" => KeyModifiers::SUPER,
            _ => bail!("unknown modifier {modifier:?}"),
        };
    }
    Ok(modifiers)
}

pub(super) fn crossterm_key(sym: Keysym) -> Option<KeyCode> {
    let raw = sym.raw();
    Some(match raw {
        keysyms::KEY_BackSpace => KeyCode::Backspace,
        keysyms::KEY_Tab => KeyCode::Tab,
        keysyms::KEY_Return => KeyCode::Enter,
        keysyms::KEY_Escape => KeyCode::Esc,
        keysyms::KEY_Home => KeyCode::Home,
        keysyms::KEY_Left => KeyCode::Left,
        keysyms::KEY_Up => KeyCode::Up,
        keysyms::KEY_Right => KeyCode::Right,
        keysyms::KEY_Down => KeyCode::Down,
        keysyms::KEY_Page_Up => KeyCode::PageUp,
        keysyms::KEY_Page_Down => KeyCode::PageDown,
        keysyms::KEY_End => KeyCode::End,
        keysyms::KEY_Insert => KeyCode::Insert,
        keysyms::KEY_Delete => KeyCode::Delete,
        keysyms::KEY_F1..=keysyms::KEY_F35 => KeyCode::F((raw - keysyms::KEY_F1 + 1) as u8),
        _ => KeyCode::Char(sym.key_char()?),
    })
}

/// Applies Caps Lock to an ASCII letter, including Shift+Caps Lock inversion.
pub(super) fn apply_caps_lock(key: KeyCode, caps_lock: bool, shift: bool) -> KeyCode {
    if !caps_lock {
        return key;
    }

    match key {
        KeyCode::Char(character) if character.is_ascii_alphabetic() => {
            let character = if shift {
                character.to_ascii_lowercase()
            } else {
                character.to_ascii_uppercase()
            };
            KeyCode::Char(character)
        }
        key => key,
    }
}

/// Returns the target VT for a Ctrl+Alt+F1–F12 key combination.
pub(super) fn vt_switch_target(sym: Option<Keysym>, ctrl: bool, alt: bool) -> Option<u8> {
    if !ctrl || !alt {
        return None;
    }

    let raw = sym?.raw();
    (keysyms::KEY_F1..=keysyms::KEY_F12)
        .contains(&raw)
        .then_some((raw - keysyms::KEY_F1 + 1) as u8)
}
