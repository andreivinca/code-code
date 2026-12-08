//! The terminal's color palette.

use alacritty_terminal::vte::ansi::Rgb;
use gpui_kit::Hsla;

/// Visual Studio's "Campbell"-like palette.
pub(super) fn palette(index: usize) -> Rgb {
    const BASE: [u32; 16] = [
        0x0c0c0c, 0xc50f1f, 0x13a10e, 0xc19c00, 0x3b78ff, 0x881798, 0x3a96dd, 0xcccccc, 0x767676, 0xe74856, 0x16c60c, 0xf9f1a5,
        0x3b78ff, 0xb4009e, 0x61d6d6, 0xf2f2f2,
    ];
    let rgb = |v: u32| Rgb { r: (v >> 16) as u8, g: (v >> 8) as u8, b: v as u8 };
    match index {
        0..16 => rgb(BASE[index]),
        16..232 => {
            let i = index - 16;
            let level = |n: usize| if n == 0 { 0 } else { (55 + n * 40) as u8 };
            Rgb { r: level(i / 36), g: level((i / 6) % 6), b: level(i % 6) }
        }
        232..256 => {
            let v = (8 + (index - 232) * 10) as u8;
            Rgb { r: v, g: v, b: v }
        }
        _ => rgb(0xcccccc),
    }
}

pub(super) fn to_hsla(rgb: Rgb) -> Hsla {
    gpui_kit::rgb(((rgb.r as u32) << 16) | ((rgb.g as u32) << 8) | rgb.b as u32).into()
}
