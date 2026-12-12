//! FC-VIEW-04: the decoders, against files written by independent encoders (PIL, ImageMagick):
//! four quadrants red | green over blue | white, 161×119 (large: 1600×1200).

use filecraft_thumbs::{MAX_PIXELS, Thumb, ThumbError, decode, is_picture};

macro_rules! data {
    ($name:literal) => {
        include_bytes!(concat!("data/", $name)).as_slice()
    };
}

fn pixel(t: &Thumb, x: u32, y: u32) -> [u8; 4] {
    let i = ((y * t.width + x) * 4) as usize;
    t.rgba[i..i + 4].try_into().unwrap()
}

/// The colour at the centre of each quadrant: TL, TR, BL, BR.
fn quadrants(t: &Thumb) -> [[u8; 4]; 4] {
    let (w, h) = (t.width, t.height);
    [pixel(t, w / 4, h / 4), pixel(t, w * 3 / 4, h / 4), pixel(t, w / 4, h * 3 / 4), pixel(t, w * 3 / 4, h * 3 / 4)]
}

const RGB: [[u8; 3]; 4] = [[220, 30, 30], [30, 200, 30], [30, 30, 220], [240, 240, 240]];
/// The same after ITU-R 601 grey conversion.
const GRAY: [u8; 4] = [87, 130, 52, 240];

fn near(a: u8, b: u8, tol: u8, what: &str) {
    assert!(a.abs_diff(b) <= tol, "{what}: {a} != {b}");
}

fn check(name: &str, bytes: &[u8], max: u32, size: (u32, u32), colours: [[u8; 3]; 4], alpha: u8, tol: u8) {
    let t = decode(bytes, max).unwrap_or_else(|e| panic!("{name}: {e:?}"));
    assert_eq!((t.width, t.height), size, "{name}");
    assert_eq!(t.rgba.len(), (t.width * t.height * 4) as usize, "{name}");
    for (i, (got, want)) in quadrants(&t).iter().zip(colours).enumerate() {
        for c in 0..3 {
            near(got[c], want[c], tol, &format!("{name} quadrant {i} channel {c} of {got:?}"));
        }
        near(got[3], alpha, 1, &format!("{name} alpha"));
    }
}

fn gray() -> [[u8; 3]; 4] {
    GRAY.map(|g| [g, g, g])
}

#[test]
fn png_of_every_colour_type() {
    for (name, bytes) in
        [("rgb", data!("rgb.png")), ("palette", data!("palette.png")), ("interlaced", data!("interlaced.png")), ("rgb16", data!("rgb16.png"))]
    {
        check(name, bytes, 256, (161, 119), RGB, 255, 3);
    }
    check("rgba", data!("rgba.png"), 256, (161, 119), RGB, 128, 3);
    check("gray", data!("gray.png"), 256, (161, 119), gray(), 255, 3);
    let t = decode(data!("bilevel.png"), 256).unwrap();
    assert_eq!(quadrants(&t)[3], [255, 255, 255, 255]);
}

#[test]
fn jpeg_baseline_progressive_grey_and_restart_markers() {
    for (name, bytes) in [
        ("4:4:4", data!("s444.jpg")),
        ("4:2:0", data!("s420.jpg")),
        ("4:2:2", data!("s422.jpg")),
        ("restart", data!("restart.jpg")),
        ("progressive", data!("progressive.jpg")),
    ] {
        let t = decode(bytes, 256).unwrap_or_else(|e| panic!("{name}: {e:?}"));
        // A small progressive file may be shown from its first scan (one pixel per block).
        assert!(t.width == 161 && t.height == 119 || name == "progressive" && t.width == 21 && t.height == 15, "{name}: {}x{}", t.width, t.height);
        check(name, bytes, 256, (t.width, t.height), RGB, 255, 24);
    }
    check("grey", data!("gray.jpg"), 256, (161, 119), gray(), 255, 12);
}

#[test]
fn large_pictures_are_scaled_to_fit_keeping_the_shape() {
    check("large", data!("large.jpg"), 128, (128, 96), RGB, 255, 24);
    check("large progressive", data!("large-progressive.jpg"), 128, (128, 96), RGB, 255, 24);
    check("png scaled", data!("rgb.png"), 64, (64, 47), RGB, 255, 6);
}

#[test]
fn gif_bmp_and_ppm() {
    for (name, bytes) in [
        ("gif", data!("quad.gif")),
        ("interlaced gif", data!("interlaced.gif")),
        ("bmp", data!("quad.bmp")),
        ("palette bmp", data!("palette.bmp")),
        ("ppm", data!("quad.ppm")),
    ] {
        check(name, bytes, 256, (161, 119), RGB, 255, 6);
    }
}

#[test]
fn what_is_not_a_picture_is_refused() {
    assert_eq!(decode(b"#!/bin/sh\necho no\n", 64), Err(ThumbError::Unsupported));
    assert_eq!(decode(b"", 64), Err(ThumbError::Unsupported));
    assert_eq!(decode(b"<svg xmlns='http://www.w3.org/2000/svg'/>", 64), Err(ThumbError::Unsupported));
    for name in ["a.png", "A.JPG", "x.jpeg", "y.gif", "z.bmp", "p.ppm", "g.pgm"] {
        assert!(is_picture(name), "{name}");
    }
    for name in ["a.svg", "png", "a.pdf", "a.png.sh", ".png"] {
        assert!(!is_picture(name), "{name}");
    }
}

const ALL: [&[u8]; 11] = [
    data!("rgb.png"),
    data!("interlaced.png"),
    data!("palette.png"),
    data!("s420.jpg"),
    data!("restart.jpg"),
    data!("progressive.jpg"),
    data!("quad.gif"),
    data!("interlaced.gif"),
    data!("palette.bmp"),
    data!("quad.ppm"),
    data!("gray.jpg"),
];

/// Cut anywhere, a file gives a picture or an error, never a panic.
#[test]
fn truncated_files_never_panic() {
    for (n, bytes) in ALL.iter().enumerate() {
        let step = (bytes.len() / 600).max(1);
        for len in (0..bytes.len()).step_by(step) {
            let _ = std::panic::catch_unwind(|| decode(&bytes[..len], 64)).unwrap_or_else(|_| panic!("file {n} cut at {len}"));
        }
    }
}

/// Seeded damage (reproducible): flipped bytes anywhere.
#[test]
fn damaged_files_never_panic() {
    let mut seed = 0x9e37_79b9_7f4a_7c15u64;
    let mut next = move || {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        seed
    };
    for (n, bytes) in ALL.iter().enumerate() {
        for round in 0..400 {
            let mut b = bytes.to_vec();
            for _ in 0..1 + next() % 4 {
                let at = (next() as usize) % b.len();
                b[at] = next() as u8;
            }
            let _ = std::panic::catch_unwind(|| decode(&b, 64)).unwrap_or_else(|_| panic!("file {n}, round {round}"));
        }
    }
}

#[test]
fn a_header_claiming_a_huge_picture_is_refused_before_anything_is_allocated() {
    let started = std::time::Instant::now();
    // PNG: IHDR width and height.
    let mut png = data!("rgb.png").to_vec();
    png[16..24].copy_from_slice(&[0, 1, 0x86, 0xa0, 0, 1, 0x86, 0xa0]); // 100000 x 100000
    assert_eq!(decode(&png, 64), Err(ThumbError::TooLarge));
    // GIF: logical screen and the first image descriptor.
    let mut gif = data!("quad.gif").to_vec();
    gif[6..10].copy_from_slice(&[0xff, 0xff, 0xff, 0xff]);
    assert!(matches!(decode(&gif, 64), Err(ThumbError::TooLarge | ThumbError::Damaged(_))));
    // BMP: width and height.
    let mut bmp = data!("quad.bmp").to_vec();
    bmp[18..26].copy_from_slice(&[0xff, 0xff, 0, 0, 0xff, 0xff, 0, 0]);
    assert_eq!(decode(&bmp, 64), Err(ThumbError::TooLarge));
    assert_eq!(decode(b"P6 100000 100000 255\n", 64), Err(ThumbError::TooLarge));
    // JPEG: the frame header's height and width (find SOF0).
    let mut jpg = data!("s444.jpg").to_vec();
    let sof = jpg.windows(2).position(|w| w == [0xff, 0xc0]).unwrap();
    jpg[sof + 5..sof + 9].copy_from_slice(&[0xff, 0xff, 0xff, 0xff]);
    assert_eq!(decode(&jpg, 64), Err(ThumbError::TooLarge));
    assert!(started.elapsed() < std::time::Duration::from_secs(1));
    const { assert!(MAX_PIXELS <= 64_000_000) };
}
