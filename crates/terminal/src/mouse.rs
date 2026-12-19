//! What the mouse sends to a program that asked for it (xterm's protocols).

use vt100::{MouseProtocolEncoding as Encoding, MouseProtocolMode as Mode};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Button {
    Left,
    Middle,
    Right,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Mouse {
    Down(Button),
    Up(Button),
    /// Moved to another cell, with a button held or without.
    Move(Option<Button>),
    WheelUp,
    WheelDown,
}

/// The bytes of one event at a cell (from 0); `None` when the program did not ask for it.
pub fn encode(mode: Mode, encoding: Encoding, what: Mouse, row: u16, col: u16, (shift, alt, ctrl): (bool, bool, bool)) -> Option<Vec<u8>> {
    let silent = match mode {
        Mode::None => true,
        Mode::Press => matches!(what, Mouse::Up(_) | Mouse::Move(_)),
        Mode::PressRelease => matches!(what, Mouse::Move(_)),
        Mode::ButtonMotion => what == Mouse::Move(None),
        Mode::AnyMotion => false,
    };
    if silent {
        return None;
    }
    let number = |b: Button| match b {
        Button::Left => 0,
        Button::Middle => 1,
        Button::Right => 2,
    };
    let sgr = encoding == Encoding::Sgr;
    let mut code = match what {
        Mouse::Down(b) => number(b),
        // The old encodings do not say which button was let go.
        Mouse::Up(b) => {
            if sgr {
                number(b)
            } else {
                3
            }
        }
        Mouse::Move(b) => 32 + b.map_or(3, number),
        Mouse::WheelUp => 64,
        Mouse::WheelDown => 65,
    };
    if mode != Mode::Press {
        code += 4 * u32::from(shift) + 8 * u32::from(alt) + 16 * u32::from(ctrl);
    }
    let (x, y) = (u32::from(col) + 1, u32::from(row) + 1);
    Some(match encoding {
        Encoding::Sgr => format!("\x1b[<{code};{x};{y}{}", if matches!(what, Mouse::Up(_)) { 'm' } else { 'M' }).into_bytes(),
        Encoding::Utf8 => {
            let mut s = String::from("\x1b[M");
            s.extend([code, x, y].iter().filter_map(|n| char::from_u32(n + 32)));
            s.into_bytes()
        }
        // One byte each: what lies beyond column or row 223 cannot be said.
        Encoding::Default => {
            let byte = |n: u32| u8::try_from(n + 32).ok();
            let mut v = b"\x1b[M".to_vec();
            v.extend([byte(code)?, byte(x)?, byte(y)?]);
            v
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn programs_get_what_they_asked_for() {
        const N: (bool, bool, bool) = (false, false, false);
        let s = |m, e, w, r, c, k| encode(m, e, w, r, c, k).map(|b| String::from_utf8_lossy(&b).replace('\x1b', "^"));
        let some = |t: &str| Some(t.to_owned());
        assert_eq!(s(Mode::None, Encoding::Sgr, Mouse::Down(Button::Left), 0, 0, N), None);
        assert_eq!(s(Mode::PressRelease, Encoding::Sgr, Mouse::Down(Button::Right), 4, 9, N), some("^[<2;10;5M"));
        assert_eq!(s(Mode::PressRelease, Encoding::Sgr, Mouse::Up(Button::Left), 4, 299, N), some("^[<0;300;5m"));
        assert_eq!(s(Mode::PressRelease, Encoding::Sgr, Mouse::Move(Some(Button::Left)), 0, 0, N), None);
        assert_eq!(s(Mode::ButtonMotion, Encoding::Sgr, Mouse::Move(Some(Button::Left)), 0, 1, N), some("^[<32;2;1M"));
        assert_eq!(s(Mode::ButtonMotion, Encoding::Sgr, Mouse::Move(None), 0, 1, N), None);
        assert_eq!(s(Mode::AnyMotion, Encoding::Sgr, Mouse::Move(None), 0, 1, N), some("^[<35;2;1M"));
        assert_eq!(s(Mode::PressRelease, Encoding::Sgr, Mouse::WheelUp, 0, 0, (false, false, true)), some("^[<80;1;1M"));
        assert_eq!(s(Mode::Press, Encoding::Default, Mouse::Down(Button::Left), 0, 0, N), some("^[M !!"));
        assert_eq!(s(Mode::Press, Encoding::Default, Mouse::Up(Button::Left), 0, 0, N), None);
        assert_eq!(s(Mode::PressRelease, Encoding::Default, Mouse::Up(Button::Left), 0, 0, N), some("^[M#!!"));
        assert_eq!(s(Mode::PressRelease, Encoding::Default, Mouse::Down(Button::Left), 0, 300, N), None, "cannot be said");
    }
}
