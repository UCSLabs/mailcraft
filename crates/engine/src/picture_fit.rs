// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! Making a picture put in a message fit (#547): one wider than [`MAX_SHOWN_WIDTH`] is scaled
//! down to it, and one still over the cap is saved again smaller (PNG; JPEG as well when it has no
//! transparency and PNG is too big), at a smaller width each try, until it fits. A picture pasted
//! into a signature ([`fit_signature`], #580) is made to fit the signature's smaller caps the same
//! way, as Insert Picture there makes it, and a WebP one is saved again as PNG or JPEG, the kinds
//! a signature takes.
//!
//! A picture that moves (an animated GIF or WebP) is never flattened: it is kept as it is, and
//! the caps refuse it when it is over them. A picture that is no PNG, JPEG, GIF or WebP by its
//! bytes, or that the decoder won't read within its limits, is returned as it is, for the caps
//! to refuse in words.

use std::io::Cursor;

use image::{ImageDecoder as _, ImageEncoder as _, ImageFormat};
use mailcraft_model::pictures::{MAX_PICTURE_BYTES, MAX_SHOWN_WIDTH};
use mailcraft_model::signature;

/// Most bytes of a picture that are read to be made smaller; more is left for the caps to refuse.
const MAX_SOURCE_BYTES: usize = 32 * 1024 * 1024;
/// Most width and height a picture may decode from, and most memory it may take doing so.
const MAX_SIDE: u32 = 16_384;
const MAX_ALLOC: u64 = 256 * 1024 * 1024;
/// Most tries at a smaller size.
const TRIES: usize = 8;

/// What a picture is made to fit.
struct Caps {
    /// Most bytes.
    bytes: usize,
    /// Most width it is saved at when it is saved again.
    width: u32,
    /// A wider one is saved again at that width, however few its bytes.
    scale_wide: bool,
    /// A WebP one is saved again as PNG or JPEG, however few its bytes.
    no_webp: bool,
    /// Most memory decoding it may take.
    alloc: u64,
}

/// `bytes` as they go in the message, and the extension that names them (`None`: unchanged).
pub fn fit(bytes: Vec<u8>) -> (Vec<u8>, Option<&'static str>) {
    fit_to(bytes, &Caps { bytes: MAX_PICTURE_BYTES, width: u32::from(MAX_SHOWN_WIDTH), scale_wide: true, no_webp: false, alloc: MAX_ALLOC })
}

/// `bytes` as they go in a signature, and the extension that names them (`None`: unchanged): one
/// over its cap on a picture's bytes saved again smaller, no wider than a signature shows it.
pub fn fit_signature(bytes: Vec<u8>) -> (Vec<u8>, Option<&'static str>) {
    fit_to(
        bytes,
        &Caps { bytes: signature::MAX_PICTURE_BYTES, width: u32::from(signature::MAX_WIDTH), scale_wide: false, no_webp: true, alloc: MAX_ALLOC },
    )
}

fn fit_to(bytes: Vec<u8>, caps: &Caps) -> (Vec<u8>, Option<&'static str>) {
    // A decoder is somebody else's code reading bytes that may be hostile (a picture written into
    // HTML copied from mail): should it panic, the picture is left as it is, as the reading pane
    // takes it for a damaged one.
    let done = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| shrink(&bytes, caps))).ok().flatten();
    match done {
        Some(done) => (done.0, Some(done.1)),
        None => (bytes, None),
    }
}

/// The smaller picture, when it needed to be and could be.
fn shrink(bytes: &[u8], caps: &Caps) -> Option<(Vec<u8>, &'static str)> {
    if bytes.len() > MAX_SOURCE_BYTES {
        return None;
    }
    let mut reader = image::ImageReader::new(Cursor::new(bytes)).with_guessed_format().ok()?;
    let format = reader.format()?;
    if !matches!(format, ImageFormat::Png | ImageFormat::Jpeg | ImageFormat::Gif | ImageFormat::WebP) {
        return None;
    }
    // The limits go on the reader, before a decoder is made, as the reading pane sets them: making
    // one reads what comes before the pixels. (Not all of that is held to them: a PNG's colour
    // profile is unpacked whatever they say, as it is for the pane.)
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(MAX_SIDE);
    limits.max_image_height = Some(MAX_SIDE);
    limits.max_alloc = Some(caps.alloc);
    reader.limits(limits);
    let decoder = reader.into_decoder().ok()?;
    let (w, h) = decoder.dimensions();
    // A picture of no size, or whose pixels would take more than the budget, is never decoded: it
    // is left as it is, for the caps to refuse. The decoder says how many bytes its pixels take (a
    // 16-bit PNG twice an 8-bit one's), which not every decoder holds to its limits; a GIF's frames
    // are drawn on a canvas of its whole size.
    let canvas = u64::from(w).saturating_mul(u64::from(h)).saturating_mul(4);
    if w == 0 || h == 0 || decoder.total_bytes() > caps.alloc || canvas > caps.alloc {
        return None;
    }
    let wide = caps.scale_wide && w > caps.width;
    let webp = caps.no_webp && format == ImageFormat::WebP;
    if bytes.len() <= caps.bytes && !wide && !webp {
        return None;
    }
    if moves(bytes, format) {
        return None;
    }
    let img = image::DynamicImage::from_decoder(decoder).ok()?;
    // (As decoded, which is what is saved again.)
    let (w, h) = (img.width(), img.height());
    if w == 0 || h == 0 {
        return None;
    }
    let opaque = !img.color().has_alpha();
    let mut width = w.min(caps.width);
    // (A picture saved again only for its kind, a small WebP, is tried at its own width.)
    let first = width;
    for _ in 0..TRIES {
        if width < 16 && width != first {
            return None;
        }
        let height = u32::try_from(u64::from(h) * u64::from(width) / u64::from(w.max(1))).ok()?.max(1);
        let small = if width == w { img.clone() } else { img.resize_exact(width, height, image::imageops::FilterType::Triangle) };
        let mut png = Vec::new();
        let encoder = image::codecs::png::PngEncoder::new(&mut png);
        if opaque {
            encoder.write_image(small.to_rgb8().as_raw(), width, height, image::ExtendedColorType::Rgb8).ok()?;
        } else {
            encoder.write_image(small.to_rgba8().as_raw(), width, height, image::ExtendedColorType::Rgba8).ok()?;
        }
        if png.len() <= caps.bytes {
            return Some((png, "png"));
        }
        if opaque {
            let mut jpeg = Vec::new();
            image::codecs::jpeg::JpegEncoder::new_with_quality(&mut jpeg, 85)
                .write_image(small.to_rgb8().as_raw(), width, height, image::ExtendedColorType::Rgb8)
                .ok()?;
            if jpeg.len() <= caps.bytes {
                return Some((jpeg, "jpg"));
            }
        }
        width = width * 2 / 3;
    }
    None
}

/// Whether the picture has more than one frame.
fn moves(bytes: &[u8], format: ImageFormat) -> bool {
    match format {
        ImageFormat::Gif => gif_frames(bytes) > 1,
        ImageFormat::WebP => image::codecs::webp::WebPDecoder::new(Cursor::new(bytes)).is_ok_and(|d| d.has_animation()),
        _ => false,
    }
}

/// How many frames a GIF has (two at the most: that is all that is asked), counted by walking its
/// blocks: nothing of it is decoded, so a frame larger than its canvas, of any size, takes no
/// memory. A GIF that ends early or holds a block of no kind it knows counts what came before.
fn gif_frames(b: &[u8]) -> usize {
    // The blocks of data that follow, each its length and then its bytes, to the empty one: where
    // they end.
    let sub_blocks = |mut i: usize| -> Option<usize> {
        loop {
            let n = usize::from(*b.get(i)?);
            i = i.checked_add(1)?;
            if n == 0 {
                return Some(i);
            }
            i = i.checked_add(n)?;
        }
    };
    // A colour table after a block whose packed field is `packed`: its length.
    let table = |packed: u8| if packed & 0x80 != 0 { 3usize << ((packed & 7) + 1) } else { 0 };
    let Some(&screen) = b.get(10) else { return 0 };
    let mut at = 13 + table(screen);
    let mut frames = 0;
    while frames < 2 {
        at = match b.get(at) {
            // An extension: its label, then its blocks.
            Some(0x21) => match at.checked_add(2).and_then(sub_blocks) {
                Some(next) => next,
                None => break,
            },
            // A frame: its descriptor, its colour table, the code size, then its blocks.
            Some(0x2c) => {
                frames += 1;
                let Some(&packed) = b.get(at + 9) else { break };
                match (at + 10 + table(packed)).checked_add(1).and_then(sub_blocks) {
                    Some(next) => next,
                    None => break,
                }
            }
            _ => break,
        };
    }
    frames
}

#[cfg(test)]
#[path = "picture_fit_tests.rs"]
mod picture_fit_tests;
