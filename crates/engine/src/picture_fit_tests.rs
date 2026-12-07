// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
use super::*;

/// A GIF whose canvas is `side` square, holding one 1x1 frame, padded with a comment to `bytes`.
fn gif_on_a_canvas(side: u16, bytes: usize) -> Vec<u8> {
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
    g.extend([0x2c, 0, 0, 0, 0, 1, 0, 1, 0, 0, 0x02, 0x02, 0x44, 0x01, 0x00, 0x3b]);
    g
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
