//! The 256 colours programs ask for by number (xterm's values).

const BASIC: [(u8, u8, u8); 16] = [
    (0x00, 0x00, 0x00),
    (0xcd, 0x31, 0x31),
    (0x0d, 0xbc, 0x79),
    (0xe5, 0xe5, 0x10),
    (0x24, 0x72, 0xc8),
    (0xbc, 0x3f, 0xbc),
    (0x11, 0xa8, 0xcd),
    (0xe5, 0xe5, 0xe5),
    (0x66, 0x66, 0x66),
    (0xf1, 0x4c, 0x4c),
    (0x23, 0xd1, 0x8b),
    (0xf5, 0xf5, 0x43),
    (0x3b, 0x8e, 0xea),
    (0xd6, 0x70, 0xd6),
    (0x29, 0xb8, 0xdb),
    (0xff, 0xff, 0xff),
];

/// Red, green and blue of colour `n`.
pub fn rgb(n: u8) -> (u8, u8, u8) {
    match n {
        0..=15 => BASIC[usize::from(n)],
        16..=231 => {
            let level = |v: u8| if v == 0 { 0 } else { 55 + 40 * v };
            let n = n - 16;
            (level(n / 36), level(n / 6 % 6), level(n % 6))
        }
        _ => {
            let v = 8 + 10 * (n - 232);
            (v, v, v)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::rgb;

    #[test]
    fn the_cube_and_the_greys() {
        assert_eq!((rgb(16), rgb(231), rgb(196)), ((0, 0, 0), (255, 255, 255), (255, 0, 0)));
        assert_eq!((rgb(232), rgb(255)), ((8, 8, 8), (238, 238, 238)));
    }
}
