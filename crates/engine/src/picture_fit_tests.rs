// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
use super::*;

/// A GIF whose canvas is `side` square, holding one 1x1 frame, padded with a comment to `bytes`.
fn gif_on_a_canvas(side: u16, bytes: usize) -> Vec<u8> {
    gif(side, 1, 1, bytes)
}

/// A GIF whose canvas is `side` square, holding `frames` frames `frame` square, padded with a
/// comment to `bytes`.
fn gif(side: u16, frame: u16, frames: usize, bytes: usize) -> Vec<u8> {
    let mut g = b"GIF89a".to_vec();
    g.extend(side.to_le_bytes());
    g.extend(side.to_le_bytes());
    g.extend([0x80, 0, 0, 0, 0, 0, 255, 255, 255]);
    // A comment, in blocks of 255 bytes.
    g.extend([0x21, 0xfe]);
    while g.len() + 300 < bytes {
        g.push(255);
        g.extend([b'x'; 255]);
    }
    g.push(0);
    for _ in 0..frames {
        g.extend([0x2c, 0, 0, 0, 0]);
        g.extend(frame.to_le_bytes());
        g.extend(frame.to_le_bytes());
        g.extend([0, 0x02, 0x02, 0x44, 0x01, 0x00]);
    }
    g.push(0x3b);
    g
}

#[test]
fn a_gif_with_a_frame_larger_than_its_canvas_is_never_drawn_to_count_its_frames() {
    // A 600-pixel canvas passes the budget; its one frame says 16,384 pixels square, which the
    // decoder that counted frames drew at 1 GiB.
    let big = gif(600, 16_384, 1, 300 * 1024);
    assert!(big.len() > signature::MAX_PICTURE_BYTES);
    assert_eq!(gif_frames(&big), 1);
    let started = std::time::Instant::now();
    let _ = fit_signature(big);
    assert!(started.elapsed() < std::time::Duration::from_secs(2), "{:?}", started.elapsed());
    // Frames are counted by their blocks: one, two (a picture that moves, left as it is), and a
    // GIF cut short counts what came before.
    let two = gif(600, 1, 2, 300 * 1024);
    assert_eq!(gif_frames(&two), 2);
    assert_eq!(fit_signature(two.clone()), (two.clone(), None));
    // (Each frame here is 15 bytes, and the trailer one.)
    assert_eq!(gif_frames(&two[..two.len() - 16]), 1);
    assert_eq!(gif_frames(b"GIF89a"), 0);
}

#[test]
fn a_picture_whose_canvas_is_over_the_budget_is_left_as_it_is_without_being_decoded() {
    // A canvas of 16,384 pixels square would take 1 GiB to draw its frames on; small in bytes, it
    // is over a signature's cap, and wider than a message shows.
    let gif = gif_on_a_canvas(16_384, 300 * 1024);
    assert!(gif.len() > signature::MAX_PICTURE_BYTES);
    let started = std::time::Instant::now();
    assert_eq!(fit_signature(gif.clone()), (gif.clone(), None));
    assert_eq!(fit(gif.clone()), (gif, None));
    assert!(started.elapsed() < std::time::Duration::from_secs(2), "{:?}", started.elapsed());
    // Within the budget, one is still made to fit.
    let small = gif_on_a_canvas(2_000, 300 * 1024);
    let (made, ext) = fit_signature(small.clone());
    assert!(ext.is_some() && made.len() <= signature::MAX_PICTURE_BYTES, "{ext:?} {}", made.len());
}

#[test]
fn a_gif_of_no_height_is_left_as_it_is() {
    // The canvas's height, bytes 8 and 9, nothing: saving it again would fail on its pixels.
    let mut flat = gif(600, 1, 1, 300 * 1024);
    flat[8] = 0;
    flat[9] = 0;
    assert_eq!(fit_signature(flat.clone()), (flat.clone(), None));
    assert_eq!(fit(flat.clone()), (flat, None));
}

#[test]
fn a_picture_whose_pixels_take_more_than_the_budget_is_never_decoded_whatever_its_depth() {
    use image::ImageEncoder as _;
    // A 16-bit PNG takes twice the memory of an 8-bit one of the same size: 400 x 400 x 8 bytes,
    // over a budget its canvas at 4 bytes a pixel is under.
    let (w, h) = (400u32, 400u32);
    let pixels: Vec<u8> = (0..w * h * 8).map(|n| (n % 251) as u8).collect();
    let mut png = Vec::new();
    image::codecs::png::PngEncoder::new(&mut png).write_image(&pixels, w, h, image::ExtendedColorType::Rgba16).unwrap();
    let caps = Caps { bytes: 1024, width: 600, scale_wide: false, no_webp: false, alloc: 1_000_000 };
    assert!(u64::from(w * h * 4) < caps.alloc && u64::from(w * h * 8) > caps.alloc);
    assert_eq!(fit_to(png.clone(), &caps), (png.clone(), None));
    // With the budget for it, it is made to fit.
    let roomy = Caps { alloc: 4_000_000, ..caps };
    assert!(fit_to(png, &roomy).1.is_some());
}

