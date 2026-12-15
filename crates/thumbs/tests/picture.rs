//! D-42 c: the F3 picture viewer decodes whole pictures in full size: PNG, BMP, PNM (own
//! decoders), JPEG with `zune-jpeg` (progressive too), GIF with every frame of an animation,
//! WebP with `image-webp` (lossy, lossless, animated). Fixtures written by PIL.

use filecraft_thumbs::{Picture, ThumbError, decode_picture, is_picture};

macro_rules! data {
    ($name:literal) => {
        include_bytes!(concat!("data/", $name)).as_slice()
    };
}

fn px(p: &Picture, frame: usize, x: u32, y: u32) -> [u8; 4] {
    let i = ((y * p.width + x) * 4) as usize;
    p.frames[frame].rgba[i..i + 4].try_into().unwrap()
}

fn near(a: [u8; 4], b: [u8; 4], tol: u8) -> bool {
    a.iter().zip(b).all(|(x, y)| x.abs_diff(y) <= tol)
}

#[test]
fn pictures_are_decoded_in_full_size() {
    let p = decode_picture(data!("large.jpg")).unwrap();
    assert_eq!((p.width, p.height, p.frames.len()), (1600, 1200, 1), "no downscaling like a thumbnail");
    let p = decode_picture(data!("wide-progressive.jpg")).unwrap();
    assert_eq!((p.width, p.height), (3000, 8), "progressive JPEG in full, not from its DC scan");
    assert!(near(px(&p, 0, 1500, 4), [30, 160, 90, 255], 6), "{:?}", px(&p, 0, 1500, 4));
    let p = decode_picture(data!("rgba.png")).unwrap();
    assert_eq!((p.width, p.height), (161, 119));
    let p = decode_picture(data!("quad.bmp")).unwrap();
    assert_eq!((p.width, p.height), (161, 119));
}

#[test]
fn webp_lossy_lossless_and_animated() {
    let p = decode_picture(data!("lossy.webp")).unwrap();
    assert_eq!((p.width, p.height, p.frames.len()), (6, 4, 1));
    assert!(near(px(&p, 0, 3, 2), [200, 100, 50, 255], 8), "{:?}", px(&p, 0, 3, 2));
    let p = decode_picture(data!("lossless.webp")).unwrap();
    assert_eq!(px(&p, 0, 0, 0)[3], 0, "transparent pixel");
    assert_eq!(px(&p, 0, 2, 1), [10, 20, 30, 255]);
    let p = decode_picture(data!("anim.webp")).unwrap();
    assert_eq!(p.frames.len(), 2);
    assert_eq!(p.frames.iter().map(|f| f.delay_ms).collect::<Vec<_>>(), [150, 250]);
    assert_eq!(px(&p, 0, 0, 0), [255, 0, 0, 255]);
    assert_eq!(px(&p, 1, 3, 3), [0, 0, 255, 255]);
}

#[test]
fn gif_animations_keep_every_frame_with_its_delay_composed_on_the_canvas() {
    let p = decode_picture(data!("anim.gif")).unwrap();
    assert_eq!((p.width, p.height), (4, 2));
    assert_eq!(p.frames.iter().map(|f| f.delay_ms).collect::<Vec<_>>(), [100, 200, 300]);
    assert_eq!([px(&p, 0, 0, 0), px(&p, 1, 3, 1), px(&p, 2, 2, 0)], [[255, 0, 0, 255], [0, 255, 0, 255], [0, 0, 255, 255]]);
    // The second frame draws one pixel over the first (disposal: keep).
    let p = decode_picture(data!("overlay.gif")).unwrap();
    assert_eq!(p.frames.len(), 2);
    assert_eq!(px(&p, 1, 0, 0), [0, 255, 0, 255]);
    assert_eq!(px(&p, 1, 3, 1), [255, 0, 0, 255], "the rest of frame one shows through");
    // A still GIF is one frame.
    assert_eq!(decode_picture(data!("quad.gif")).unwrap().frames.len(), 1);
}

#[test]
fn damaged_and_unknown_input_is_an_error_not_a_panic() {
    assert_eq!(decode_picture(b"plain text"), Err(ThumbError::Unsupported));
    for cut in [10, 30] {
        assert!(decode_picture(&data!("lossy.webp")[..cut]).is_err());
        assert!(decode_picture(&data!("anim.gif")[..cut]).is_err());
        assert!(decode_picture(&data!("progressive.jpg")[..cut]).is_err());
    }
    assert!(is_picture("photo.webp") && is_picture("x.WEBP"), "WebP files are pictures now");
}
