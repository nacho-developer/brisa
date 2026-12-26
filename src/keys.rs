//! Traducción de teclas y ratón a secuencias de terminal.

use alacritty_terminal::term::TermMode;
use winit::keyboard::{Key, ModifiersState, NamedKey};

/// `text`: lo que produce la tecla con todos los modificadores.
/// `base`: la tecla sin modificadores.
pub fn encode(key: &Key, base: &Key, text: Option<&str>, mods: ModifiersState, mode: TermMode) -> Option<Vec<u8>> {
    let (shift, alt, ctrl) = (mods.shift_key(), mods.alt_key(), mods.control_key());
    if let Key::Named(n) = key {
        let m = 1 + shift as u8 + 2 * alt as u8 + 4 * ctrl as u8;
        let s: String = match n {
            // Shift/Option+Intro: salto de línea en zsh, Claude Code, etc.
            NamedKey::Enter if shift || alt => "\x1b\r".into(),
            NamedKey::Enter => "\r".into(),
            NamedKey::Backspace if alt => "\x1b\x7f".into(),
            NamedKey::Backspace if ctrl => "\x08".into(),
            NamedKey::Backspace => "\x7f".into(),
            NamedKey::Tab if shift => "\x1b[Z".into(),
            NamedKey::Tab => "\t".into(),
            NamedKey::Escape => "\x1b".into(),
            NamedKey::Space if ctrl => "\0".into(),
            NamedKey::Space => text.unwrap_or(" ").into(),
            // Option+flechas: moverse por palabras.
            NamedKey::ArrowLeft if m == 3 => "\x1bb".into(),
            NamedKey::ArrowRight if m == 3 => "\x1bf".into(),
            NamedKey::ArrowUp => cursor('A', m, mode),
            NamedKey::ArrowDown => cursor('B', m, mode),
            NamedKey::ArrowRight => cursor('C', m, mode),
            NamedKey::ArrowLeft => cursor('D', m, mode),
            NamedKey::Home => cursor('H', m, mode),
            NamedKey::End => cursor('F', m, mode),
            NamedKey::Insert => tilde(2, m),
            NamedKey::Delete => tilde(3, m),
            NamedKey::PageUp => tilde(5, m),
            NamedKey::PageDown => tilde(6, m),
            NamedKey::F1 => fkey('P', m),
            NamedKey::F2 => fkey('Q', m),
            NamedKey::F3 => fkey('R', m),
            NamedKey::F4 => fkey('S', m),
            NamedKey::F5 => tilde(15, m),
            NamedKey::F6 => tilde(17, m),
            NamedKey::F7 => tilde(18, m),
            NamedKey::F8 => tilde(19, m),
            NamedKey::F9 => tilde(20, m),
            NamedKey::F10 => tilde(21, m),
            NamedKey::F11 => tilde(23, m),
            NamedKey::F12 => tilde(24, m),
            _ => return None,
        };
        return Some(s.into_bytes());
    }
    if ctrl && let Key::Character(c) = base {
        let c = c.chars().next()?.to_ascii_lowercase();
        let b = match c {
            'a'..='z' | '[' | '\\' | ']' => c as u8 & 0x1f,
            '2' | '@' => 0,
            '6' | '^' => 0x1e,
            '-' | '/' | '_' => 0x1f,
            _ => return text.filter(|t| !t.is_empty()).map(|t| t.as_bytes().to_vec()),
        };
        return Some(if alt { vec![0x1b, b] } else { vec![b] });
    }
    text.filter(|t| !t.is_empty()).map(|t| t.as_bytes().to_vec())
}

fn cursor(c: char, m: u8, mode: TermMode) -> String {
    match m {
        1 if mode.contains(TermMode::APP_CURSOR) => format!("\x1bO{c}"),
        1 => format!("\x1b[{c}"),
        _ => format!("\x1b[1;{m}{c}"),
    }
}

fn tilde(n: u8, m: u8) -> String {
    if m == 1 { format!("\x1b[{n}~") } else { format!("\x1b[{n};{m}~") }
}

fn fkey(c: char, m: u8) -> String {
    if m == 1 { format!("\x1bO{c}") } else { format!("\x1b[1;{m}{c}") }
}

/// Evento de ratón. `button`: 0/1/2 botones, 3 ninguno, +32 movimiento, 64/65 rueda.
pub fn mouse(button: u8, pressed: bool, col: usize, row: usize, mods: ModifiersState, mode: TermMode) -> Vec<u8> {
    let b = button + 8 * mods.alt_key() as u8 + 16 * mods.control_key() as u8;
    if mode.contains(TermMode::SGR_MOUSE) {
        let end = if pressed { 'M' } else { 'm' };
        return format!("\x1b[<{b};{};{}{end}", col + 1, row + 1).into_bytes();
    }
    if col > 222 || row > 222 {
        return Vec::new();
    }
    let b = if pressed { b } else { 3 };
    vec![0x1b, b'[', b'M', 32 + b, 33 + col as u8, 33 + row as u8]
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ch(c: &str) -> Key {
        Key::Character(c.into())
    }

    #[test]
    fn keys() {
        let none = ModifiersState::empty();
        let (ctrl, alt) = (ModifiersState::CONTROL, ModifiersState::ALT);
        let m = TermMode::NONE;
        let up = Key::Named(NamedKey::ArrowUp);
        assert_eq!(encode(&up, &up, None, none, m).unwrap(), b"\x1b[A");
        assert_eq!(encode(&up, &up, None, none, TermMode::APP_CURSOR).unwrap(), b"\x1bOA");
        assert_eq!(encode(&up, &up, None, ctrl, m).unwrap(), b"\x1b[1;5A");
        assert_eq!(encode(&ch("c"), &ch("c"), Some("\x03"), ctrl, m).unwrap(), b"\x03");
        // Teclado español: Option produce símbolos.
        assert_eq!(encode(&ch("@"), &ch("2"), Some("@"), alt, m).unwrap(), b"@");
        assert_eq!(encode(&ch("ñ"), &ch("ñ"), Some("ñ"), none, m).unwrap(), "ñ".as_bytes());
    }

    #[test]
    fn mouse_reports() {
        let none = ModifiersState::empty();
        assert_eq!(mouse(0, false, 4, 9, none, TermMode::SGR_MOUSE), b"\x1b[<0;5;10m");
        assert_eq!(mouse(0, true, 0, 0, none, TermMode::NONE), b"\x1b[M !!");
    }
}
