//! Paleta de colores.

use alacritty_terminal::term::color::Colors;
use alacritty_terminal::vte::ansi::{Color, NamedColor, Rgb};

pub type Rgba = [u8; 4];

pub const fn hex(v: u32) -> Rgba {
    [(v >> 16) as u8, (v >> 8) as u8, v as u8, 255]
}
pub const fn alpha(c: Rgba, a: u8) -> Rgba {
    [c[0], c[1], c[2], a]
}

pub const BG: Rgba = hex(0x1e1e1e);
pub const FG: Rgba = hex(0xf2f2f2);
pub const BAR: Rgba = hex(0x050505);
pub const SIDE: Rgba = hex(0x121212);
pub const INPUT: Rgba = hex(0x060606);
pub const CARD: Rgba = hex(0x323232);
pub const CARD_EDGE: Rgba = hex(0x5c5c5c);
pub const HOVER: Rgba = hex(0x222222);
pub const ICON: Rgba = hex(0x333333);
pub const ICON_ON: Rgba = hex(0x4c4c4c);
pub const MUTED: Rgba = hex(0x949494);
pub const FAINT: Rgba = hex(0x5e5e5e);
pub const LINE: Rgba = hex(0x3c3c3c);
pub const CHIP: Rgba = hex(0x141414);
pub const CHIP_EDGE: Rgba = hex(0x3a3a3a);
pub const LIME: Rgba = hex(0xd6fbb4);
pub const LILAC: Rgba = hex(0xdcdcff);
pub const CLAUDE: Rgba = hex(0xd97757);
pub const ACCENT: Rgba = hex(0x4fa8e0);
pub const AMBER: Rgba = hex(0xe8b45a);
pub const MATCH: Rgba = hex(0x6b5426);
pub const ERROR: Rgba = hex(0xf58a78);
pub const ERROR_BG: Rgba = hex(0x342826);
pub const SELECTION: Rgba = hex(0x2f4a68);

/// Color de 256 con el que zsh pinta la sugerencia (ver `assets/zshenv.zsh`).
pub const GHOST: u8 = 242;

const ANSI: [Rgba; 16] = [
    hex(0x616161), hex(0xff8272), hex(0xb4fa72), hex(0xfefdc2),
    hex(0xa5d5fe), hex(0xff8ffd), hex(0xd0d1fe), hex(0xf1f1f1),
    hex(0x8e8e8e), hex(0xffc4bd), hex(0xd6fcb9), hex(0xfefdd5),
    hex(0xc1e3fe), hex(0xffb1fe), hex(0xe5e6fe), hex(0xfeffff),
];

fn indexed(i: usize) -> Rgba {
    match i {
        0..=15 => ANSI[i],
        16..=231 => {
            let i = i - 16;
            let v = |n: usize| if n == 0 { 0 } else { (55 + 40 * n) as u8 };
            [v(i / 36), v(i / 6 % 6), v(i % 6), 255]
        },
        232..=255 => {
            let g = (8 + 10 * (i - 232)) as u8;
            [g, g, g, 255]
        },
        _ if i == NamedColor::Background as usize => BG,
        _ if i == NamedColor::Cursor as usize => ACCENT,
        _ if (NamedColor::DimBlack as usize..=NamedColor::DimWhite as usize).contains(&i) => {
            dim(ANSI[i - NamedColor::DimBlack as usize])
        },
        _ if i == NamedColor::DimForeground as usize => dim(FG),
        _ => FG,
    }
}

pub fn dim(c: Rgba) -> Rgba {
    let m = |v: u8| (v as u16 * 2 / 3) as u8;
    [m(c[0]), m(c[1]), m(c[2]), 255]
}

pub fn lookup(i: usize, over: &Colors) -> Rgba {
    over[i].map_or_else(|| indexed(i), |c| [c.r, c.g, c.b, 255])
}

pub fn resolve(c: Color, over: &Colors) -> Rgba {
    match c {
        Color::Spec(Rgb { r, g, b }) => [r, g, b, 255],
        Color::Indexed(i) => lookup(i as usize, over),
        Color::Named(n) => lookup(n as usize, over),
    }
}
