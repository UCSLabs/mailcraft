// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! The taskbar icon's overlay (Windows): a red dot for new mail, or the number of unread messages
//! in the Inboxes, as File > Options > Desktop alerts chooses. The window decides what it should
//! be ([`mailcraft_ui_egui::MailApp::taskbar_overlay`]); this only shows it, and tells Windows only
//! when that changes.
//!
//! The overlay is an icon Windows puts at the button's lower corner. Painting into the icon
//! cannot leave the icon's square. The dot is drawn here; the count's figures are set in the
//! interface's own Inter SemiBold, in a white ring that keeps the badge apart from the icon.

use mailcraft_ui_egui::alerts::TaskbarBadge;

/// What the overlay shows, with the words a screen reader hears for it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum Shown {
    #[default]
    Nothing,
    /// The red dot for new mail.
    Dot { words: String },
    /// A red disc with the figures of [`label`] in white.
    Count { label: String, words: String },
}

/// The figures the icon shows for `count` unread messages: nothing at zero, and "99+" above 99,
/// which is as many as the 16-pixel overlay holds.
pub fn label(count: usize) -> Option<String> {
    match count {
        0 => None,
        1..=99 => Some(count.to_string()),
        _ => Some("99+".to_string()),
    }
}

/// What the overlay shows for `badge`.
pub fn shown(badge: TaskbarBadge, words: String) -> Shown {
    match badge {
        TaskbarBadge::Nothing => Shown::Nothing,
        TaskbarBadge::Dot => Shown::Dot { words },
        TaskbarBadge::Count(n) => label(n).map_or(Shown::Nothing, |label| Shown::Count { label, words }),
    }
}

/// What was last handed to the taskbar, and whether a failure was already said.
pub struct Icons {
    /// What the button shows, and the side of its icon. Only Windows reads it back.
    #[cfg(target_os = "windows")]
    shown: (Shown, i32),
    #[cfg(target_os = "windows")]
    said: bool,
    /// The dot's icon and its side, built again only for another size. winsafe 0.0.29 has no
    /// `CreateIconIndirect`, so the bytes are loaded through a file that is removed as soon as the
    /// icon exists.
    #[cfg(target_os = "windows")]
    dot: Option<(i32, winsafe::guard::DestroyIconGuard)>,
    /// The counts' icons, each built the first time it is shown, by figures and size: at most
    /// [`KEPT`], so a hundred of them at most for one size.
    #[cfg(target_os = "windows")]
    counts: Vec<((String, i32), winsafe::guard::DestroyIconGuard)>,
    /// When a failed call may be tried again. A broken shell is not asked on every frame.
    #[cfg(target_os = "windows")]
    retry_at: Option<std::time::Instant>,
    /// When the same overlay is sent again. The shell drops it when it recreates the taskbar
    /// button (Explorer restarting), and the window is not told, so an overlay that is on is put
    /// back now and then.
    #[cfg(target_os = "windows")]
    reassert_at: Option<std::time::Instant>,
}

impl Icons {
    pub fn new() -> Icons {
        Icons {
            #[cfg(target_os = "windows")]
            shown: (Shown::Nothing, 0),
            #[cfg(target_os = "windows")]
            said: false,
            #[cfg(target_os = "windows")]
            dot: None,
            #[cfg(target_os = "windows")]
            counts: Vec::new(),
            #[cfg(target_os = "windows")]
            retry_at: None,
            #[cfg(target_os = "windows")]
            reassert_at: None,
        }
    }

    /// Show `want` on the taskbar button of the main window, `main` (never a message or reminder
    /// window's). Windows only: elsewhere the taskbar button is not the window's to mark. A refusal
    /// is said once and tried again after a few seconds. Answers when to look again (a retry, or the
    /// overlay put back), for a window that draws no frame by itself while it is in the background.
    pub fn apply(&mut self, want: Shown, main: Option<&winit::window::Window>) -> Option<std::time::Instant> {
        #[cfg(target_os = "windows")]
        {
            self.hand(want, main)
        }
        #[cfg(not(target_os = "windows"))]
        {
            let _ = (want, main);
            None
        }
    }
}

/// A failure is said once.
#[cfg(target_os = "windows")]
fn note(said: &mut bool, err: &str) {
    if !*said {
        log::warn!("taskbar overlay: {err}");
        *said = true;
    }
}

/// How long a failed call waits before the shell is asked again.
#[cfg(target_os = "windows")]
const RETRY: std::time::Duration = std::time::Duration::from_secs(3);

/// How long an overlay that is on stays before it is sent again. The shell forgets an overlay
/// when Explorer restarts; one call a half-minute puts it back, and a change does not wait for
/// that.
#[cfg(target_os = "windows")]
const REASSERT: std::time::Duration = std::time::Duration::from_secs(30);

/// How many counts' icons are kept before they are all let go of and built again as needed.
#[cfg(target_os = "windows")]
const KEPT: usize = 128;

/// Whether the overlay is sent. A failed call waits out `retry_at` even when the overlay should
/// change. The same overlay is sent again only once `reassert_at` is due; a different one, or the same
/// at another side (the window went to a screen of another scale), is sent at once. Nothing shown is
/// not sent again.
#[cfg(any(test, target_os = "windows"))]
fn send_overlay(
    shown: (&Shown, i32),
    want: (&Shown, i32),
    now: std::time::Instant,
    retry_at: Option<std::time::Instant>,
    reassert_at: Option<std::time::Instant>,
) -> bool {
    if retry_at.is_some_and(|at| now < at) {
        return false;
    }
    if *want.0 == Shown::Nothing {
        return *shown.0 != Shown::Nothing;
    }
    shown != want || reassert_at.is_some_and(|at| now >= at)
}

/// The system's number for `window`.
#[cfg(target_os = "windows")]
fn number(window: &winit::window::Window) -> Option<isize> {
    use winit::raw_window_handle::{HasWindowHandle as _, RawWindowHandle};
    match window.window_handle().ok()?.as_raw() {
        RawWindowHandle::Win32(handle) => Some(handle.hwnd.get()),
        _ => None,
    }
}

/// The top-level window with that number, as winsafe has it (it makes one of a bare number only in
/// `unsafe` code, so the window is looked up).
#[cfg(target_os = "windows")]
fn numbered(number: isize) -> Option<winsafe::HWND> {
    let mut found = None;
    // (Ending the look-up early is an error to Windows.)
    let _ = winsafe::EnumWindows(|hwnd| {
        if hwnd.ptr().addr() == number.cast_unsigned() {
            found = Some(hwnd);
        }
        found.is_none()
    });
    found
}

/// The side of a small icon on a screen of that `scale`, which the overlay is drawn at: 16 at 100 %,
/// 20 at 125 %, 24 at 150 %.
#[cfg(target_os = "windows")]
fn small_icon_side(scale: f64) -> i32 {
    let dpi = (scale.clamp(1.0, 8.0) * 96.0).round() as u32;
    winsafe::GetSystemMetricsForDpi(winsafe::co::SM::CXSMICON, dpi).ok().filter(|side| (16..=64).contains(side)).unwrap_or(16)
}

#[cfg(target_os = "windows")]
impl Icons {
    fn hand(&mut self, want: Shown, main: Option<&winit::window::Window>) -> Option<std::time::Instant> {
        let now = std::time::Instant::now();
        let side = main.map_or(self.shown.1, |main| small_icon_side(main.scale_factor()));
        if send_overlay((&self.shown.0, self.shown.1), (&want, side), now, self.retry_at, self.reassert_at) {
            match main.and_then(number).and_then(numbered) {
                // No window to mark yet: looked for again in a few seconds, not on every frame.
                None => self.retry_at = Some(now + RETRY),
                Some(hwnd) => match self.set_overlay(&hwnd, &want, side) {
                    Ok(()) => {
                        self.retry_at = None;
                        self.reassert_at = (want != Shown::Nothing).then(|| now + REASSERT);
                        self.shown = (want, side);
                    }
                    Err(e) => {
                        self.retry_at = Some(std::time::Instant::now() + RETRY);
                        note(&mut self.said, &e);
                    }
                },
            }
        } else if self.retry_at.is_some_and(|at| now >= at) {
            // What failed isn't wanted any more: nothing is waited for.
            self.retry_at = None;
        }
        self.retry_at.or(self.reassert_at)
    }

    /// The overlay `want` on the main window's taskbar button, its icon `side` pixels square.
    fn set_overlay(&mut self, hwnd: &winsafe::HWND, want: &Shown, side: i32) -> Result<(), String> {
        use winsafe::prelude::*;
        let list = winsafe::CoCreateInstance::<winsafe::ITaskbarList3>(
            &winsafe::co::CLSID::TaskbarList,
            None::<&winsafe::IUnknown>,
            winsafe::co::CLSCTX::INPROC_SERVER,
        )
        .map_err(|e| e.to_string())?;
        list.HrInit().map_err(|e| e.to_string())?;
        let words = match want {
            Shown::Nothing => "",
            Shown::Dot { words } | Shown::Count { words, .. } => words,
        };
        list.SetOverlayIcon(hwnd, self.icon(want, side)?, words).map_err(|e| e.to_string())
    }

    /// The icon of `want`, `side` pixels square: the one kept, or made now. None for nothing.
    fn icon(&mut self, want: &Shown, side: i32) -> Result<Option<&winsafe::HICON>, String> {
        match want {
            Shown::Nothing => Ok(None),
            Shown::Dot { .. } => {
                if self.dot.as_ref().is_none_or(|(at, _)| *at != side) {
                    self.dot = Some((side, drawn_icon(side, dot_rgba)?));
                }
                Ok(self.dot.as_ref().map(|(_, icon)| &**icon))
            }
            Shown::Count { label, .. } => {
                let key = (label.clone(), side);
                if !self.counts.iter().any(|(k, _)| *k == key) {
                    if self.counts.len() >= KEPT {
                        self.counts.clear();
                    }
                    self.counts.push((key.clone(), drawn_icon(side, |edge| count_rgba(label, edge))?));
                }
                Ok(self.counts.iter().find(|(k, _)| *k == key).map(|(_, icon)| &**icon))
            }
        }
    }
}

/// An icon `side` pixels square of the picture `rgba` draws at that side: drawn and loaded at one
/// size, so it is never stretched.
#[cfg(target_os = "windows")]
fn drawn_icon(side: i32, rgba: impl Fn(usize) -> Vec<u8>) -> Result<winsafe::guard::DestroyIconGuard, String> {
    let edge = usize::try_from(side).unwrap_or(16);
    load_icon(&ico(edge, &rgba(edge)), side)
}

/// An icon, loaded from a file that exists only for that load. The name is not a fixed one, and
/// the file is removed once the icon is in memory.
#[cfg(target_os = "windows")]
fn load_icon(bytes: &[u8], side: i32) -> Result<winsafe::guard::DestroyIconGuard, String> {
    use std::io::Write;
    use winsafe::prelude::*;
    let mut file = tempfile::Builder::new().prefix("mailcraft-icon-").suffix(".ico").tempfile().map_err(|e| e.to_string())?;
    file.write_all(bytes).map_err(|e| e.to_string())?;
    // (Closed before Windows reads it, and removed however the load ends.)
    let path = file.into_temp_path();
    let text = path.to_str().ok_or_else(|| "the overlay's icon couldn't be kept".to_string())?;
    winsafe::HINSTANCE::NULL
        .LoadImageIcon(winsafe::IdOicStr::from_str(text), winsafe::SIZE { cx: side, cy: side }, winsafe::co::LR::LOADFROMFILE)
        .map_err(|e| e.to_string())
}

/// The dot's picture, `side` pixels square, for [`ico`]: a red dot on a clear square. At 16 pixels
/// its edge is hard, as it was drawn first; at a larger side it is the same dot with a smooth edge.
#[cfg(any(test, target_os = "windows"))]
fn dot_rgba(side: usize) -> Vec<u8> {
    let side = side.clamp(*SIDES.start(), *SIDES.end());
    let pixel = |at: usize| match dot_cover(at % side, at / side, side) {
        0 => [0; 4],
        cover => [220, 32, 32, cover],
    };
    (0..side * side).flat_map(pixel).collect()
}

/// How much of the pixel `(x, y)` of `side` across the dot covers. The dot is that of the 16-pixel
/// square, a radius of four pixels and a half around the middle of its pixel (7, 7).
#[cfg(any(test, target_os = "windows"))]
fn dot_cover(x: usize, y: usize, side: usize) -> u8 {
    if side == 16 {
        let (dx, dy) = (x.abs_diff(7), y.abs_diff(7));
        return if dx * dx + dy * dy <= 16 { 255 } else { 0 };
    }
    /// Points looked at in a pixel, each way.
    const POINTS: usize = 4;
    let from_middle = |pixel: usize, point: usize| (pixel as f32 + (point as f32 + 0.5) / POINTS as f32) * 16.0 / side as f32 - 7.5;
    let inside = (0..POINTS * POINTS)
        .filter(|i| {
            let (dx, dy) = (from_middle(x, i % POINTS), from_middle(y, i / POINTS));
            dx * dx + dy * dy <= 4.5 * 4.5
        })
        .count();
    u8::try_from(inside * 255 / (POINTS * POINTS)).unwrap_or(255)
}

/// The smallest and largest side an icon is drawn at.
#[cfg(any(test, target_os = "windows"))]
const SIDES: std::ops::RangeInclusive<usize> = 16..=64;

/// An `.ico` file of one 32-bit picture, `side` pixels square, from `rgba` (rows top to bottom,
/// straight alpha). A side out of [`SIDES`], or too few bytes, gives the clear square.
#[cfg(any(test, target_os = "windows"))]
fn ico(side: usize, rgba: &[u8]) -> Vec<u8> {
    let side = side.clamp(*SIDES.start(), *SIDES.end());
    let pixel = |x: usize, y: usize| -> [u8; 4] {
        let at = (y * side + x) * 4;
        match rgba.get(at..at + 4) {
            Some(&[r, g, b, a]) => [b, g, r, a],
            _ => [0, 0, 0, 0],
        }
    };
    let mask_row = side.div_ceil(32) * 4;
    let xor = side * side * 4;
    let image = 40 + xor + mask_row * side;
    let mut bytes = Vec::with_capacity(22 + image);
    // ICONDIR, then its one entry: a side of 64 fits a byte.
    bytes.extend_from_slice(&[0, 0, 1, 0, 1, 0]);
    bytes.extend_from_slice(&[u8::try_from(side).unwrap_or(0), u8::try_from(side).unwrap_or(0), 0, 0]);
    bytes.extend_from_slice(&1u16.to_le_bytes());
    bytes.extend_from_slice(&32u16.to_le_bytes());
    bytes.extend_from_slice(&u32::try_from(image).unwrap_or(0).to_le_bytes());
    bytes.extend_from_slice(&22u32.to_le_bytes());
    // BITMAPINFOHEADER: the height counts the picture and its mask.
    let edge = i32::try_from(side).unwrap_or(16);
    bytes.extend_from_slice(&40u32.to_le_bytes());
    bytes.extend_from_slice(&edge.to_le_bytes());
    bytes.extend_from_slice(&edge.saturating_mul(2).to_le_bytes());
    bytes.extend_from_slice(&1u16.to_le_bytes());
    bytes.extend_from_slice(&32u16.to_le_bytes());
    bytes.extend_from_slice(&0u32.to_le_bytes());
    bytes.extend_from_slice(&u32::try_from(xor).unwrap_or(0).to_le_bytes());
    bytes.extend_from_slice(&[0u8; 16]);
    for y in (0..side).rev() {
        for x in 0..side {
            bytes.extend_from_slice(&pixel(x, y));
        }
    }
    for y in (0..side).rev() {
        let mut row = vec![0u8; mask_row];
        for x in 0..side {
            if pixel(x, y)[3] == 0
                && let Some(cell) = row.get_mut(x / 8)
            {
                *cell |= 1 << (7 - (x % 8));
            }
        }
        bytes.extend_from_slice(&row);
    }
    bytes
}

/// The count's disc: a red that white figures read on (contrast 4.8 to 1, past WCAG's 4.5).
#[cfg(any(test, target_os = "windows"))]
const RED: [u8; 3] = [207, 58, 66];

/// The ring around the disc, which keeps it apart from the program's icon under it and from the
/// taskbar, light or dark.
#[cfg(any(test, target_os = "windows"))]
const RING: [u8; 3] = [255, 255, 255];

/// The figures' face: the interface's own Inter SemiBold, already in the program
/// (`assets/fonts/Inter-SemiBold.ttf`, ATTRIBUTION.md).
#[cfg(any(test, target_os = "windows"))]
fn face() -> Option<skrifa::FontRef<'static>> {
    skrifa::FontRef::new(mailcraft_print::INTER_SEMIBOLD).ok()
}

/// A glyph's outline as straight edges, in pixels, y downwards.
#[cfg(any(test, target_os = "windows"))]
#[derive(Default)]
struct Edges {
    edges: Vec<[f32; 4]>,
    start: (f32, f32),
    at: (f32, f32),
}

/// How many straight pieces a curve is drawn with: plenty at 64 pixels.
#[cfg(any(test, target_os = "windows"))]
const PIECES: usize = 12;

/// Edges at most: a few figures' outlines.
#[cfg(any(test, target_os = "windows"))]
const MOST_EDGES: usize = 20_000;

#[cfg(any(test, target_os = "windows"))]
impl Edges {
    fn to(&mut self, x: f32, y: f32) {
        // (Font units are y upwards; a picture's rows go down.)
        let (x0, y0) = self.at;
        if self.edges.len() < MOST_EDGES && (x0, y0) != (x, -y) {
            self.edges.push([x0, y0, x, -y]);
        }
        self.at = (x, -y);
    }
}

#[cfg(any(test, target_os = "windows"))]
impl skrifa::outline::OutlinePen for Edges {
    fn move_to(&mut self, x: f32, y: f32) {
        self.start = (x, -y);
        self.at = (x, -y);
    }
    fn line_to(&mut self, x: f32, y: f32) {
        self.to(x, y);
    }
    fn quad_to(&mut self, cx: f32, cy: f32, x: f32, y: f32) {
        let (x0, y0) = (self.at.0, -self.at.1);
        for i in 1..=PIECES {
            let t = i as f32 / PIECES as f32;
            let u = 1.0 - t;
            self.to(u * u * x0 + 2.0 * u * t * cx + t * t * x, u * u * y0 + 2.0 * u * t * cy + t * t * y);
        }
    }
    fn curve_to(&mut self, cx0: f32, cy0: f32, cx1: f32, cy1: f32, x: f32, y: f32) {
        let (x0, y0) = (self.at.0, -self.at.1);
        for i in 1..=PIECES {
            let t = i as f32 / PIECES as f32;
            let u = 1.0 - t;
            let (a, b, c, d) = (u * u * u, 3.0 * u * u * t, 3.0 * u * t * t, t * t * t);
            self.to(a * x0 + b * cx0 + c * cx1 + d * x, a * y0 + b * cy0 + c * cy1 + d * y);
        }
    }
    fn close(&mut self) {
        let (x, y) = self.start;
        self.to(x, -y);
    }
}

/// The outline of `label` set in the figures' face at `size` pixels, its pen starting at 0 on
/// the baseline, `tracking` pixels between figures; none when a figure isn't in the face.
#[cfg(any(test, target_os = "windows"))]
fn set(label: &str, size: f32, tracking: f32) -> Option<Vec<[f32; 4]>> {
    use skrifa::MetadataProvider;
    use skrifa::instance::{LocationRef, Size};
    let font = face()?;
    let outlines = font.outline_glyphs();
    let metrics = font.glyph_metrics(Size::new(size), LocationRef::default());
    let mut all = Vec::new();
    let mut pen_x = 0.0f32;
    for c in label.chars() {
        let glyph = font.charmap().map(c)?;
        let outline = outlines.get(glyph)?;
        let mut edges = Edges::default();
        outline.draw(skrifa::outline::DrawSettings::unhinted(Size::new(size), LocationRef::default()), &mut edges).ok()?;
        all.extend(edges.edges.into_iter().map(|[x0, y0, x1, y1]| [x0 + pen_x, y0, x1 + pen_x, y1]));
        pen_x += metrics.advance_width(glyph).unwrap_or(size * 0.6) + tracking;
    }
    Some(all)
}

/// The box `edges` cover: left, top, right, bottom.
#[cfg(any(test, target_os = "windows"))]
fn ink(edges: &[[f32; 4]]) -> Option<[f32; 4]> {
    let mut b: Option<[f32; 4]> = None;
    for [x0, y0, x1, y1] in edges {
        for (x, y) in [(*x0, *y0), (*x1, *y1)] {
            b = Some(match b {
                None => [x, y, x, y],
                Some([l, t, r, bt]) => [l.min(x), t.min(y), r.max(x), bt.max(y)],
            });
        }
    }
    b
}

/// How much of each pixel of a `side` square `edges` cover (non-zero winding): 16 rows of
/// samples to a pixel, each row's spans measured exactly across.
#[cfg(any(test, target_os = "windows"))]
fn coverage(edges: &[[f32; 4]], side: usize) -> Vec<f32> {
    const ROWS: usize = 16;
    let mut cover = vec![0.0f32; side * side];
    let mut crossings: Vec<(f32, i32)> = Vec::new();
    for sub in 0..side * ROWS {
        let y = (sub as f32 + 0.5) / ROWS as f32;
        let row = sub / ROWS;
        crossings.clear();
        for &[x0, y0, x1, y1] in edges {
            let dir = if y0 <= y && y1 > y {
                1
            } else if y1 <= y && y0 > y {
                -1
            } else {
                continue;
            };
            crossings.push((x0 + (y - y0) * (x1 - x0) / (y1 - y0), dir));
        }
        crossings.sort_by(|a, b| a.0.total_cmp(&b.0));
        let mut winding = 0;
        let mut from = 0.0f32;
        for &(x, dir) in &crossings {
            let was = winding;
            winding += dir;
            if was == 0 && winding != 0 {
                from = x;
            } else if was != 0 && winding == 0 {
                let (a, b) = (from.max(0.0), x.min(side as f32));
                let mut px = a.floor().max(0.0) as usize;
                while (px as f32) < b && px < side {
                    let overlap = b.min(px as f32 + 1.0) - a.max(px as f32);
                    if overlap > 0.0
                        && let Some(c) = cover.get_mut(row * side + px)
                    {
                        *c += overlap / ROWS as f32;
                    }
                    px += 1;
                }
            }
        }
    }
    for c in &mut cover {
        *c = c.clamp(0.0, 1.0);
    }
    cover
}

/// The figures of `label` in a disc `room` pixels across in the middle of a `side` square, as
/// coverage: one figure a little over half the disc tall, two a little under, three as wide as
/// fits. One figure and "99+" have their ink box in the middle of the disc (a lone "1" its upright,
/// half a pixel right of it, hinted to whole pixels); two figures the middle of their ink (within [`CENTRED`]), at whichever
/// place there keeps their strokes sharpest. Empty when a figure isn't in the face.
#[cfg(any(test, target_os = "windows"))]
fn figures(label: &str, side: usize, room: f32) -> Vec<f32> {
    let none = vec![0.0; side.saturating_mul(side)];
    if label.is_empty() || label.chars().count() > 4 {
        return none;
    }
    // The height of a lining figure ("1": flat top and foot) per pixel of size.
    let Some(one) = set("1", 100.0, 0.0).as_deref().and_then(ink) else { return none };
    let figure = (one[3] - one[1]) / 100.0;
    if figure <= 0.0 {
        return none;
    }
    // (How tall, how wide at most, and how much closer together than the face sets them.)
    let (tall, wide, closer) = match label.chars().count() {
        1 => (0.58, 0.70, 0.0),
        2 => (0.50, 0.76, 0.0),
        _ => (0.46, 0.82, 0.04),
    };
    let tracking = |size: f32| -size * closer;
    let tall = (room * tall).round().max(5.0);
    let mut size = tall / figure;
    let Some(edges) = set(label, size, tracking(size)) else { return none };
    let Some(b) = ink(&edges) else { return none };
    let wide = room * wide;
    if b[2] - b[0] > wide {
        size *= wide / (b[2] - b[0]);
    }
    let Some(edges) = set(label, size, tracking(size)) else { return none };
    let Some(b) = ink(&edges) else { return none };
    let centre = side as f32 / 2.0;
    // A first place: the box of the figures in the middle.
    let height = figure * size;
    let (dx, dy) = (centre - (b[0] + b[2]) / 2.0, centre + height / 2.0);
    let place = |dx: f32, dy: f32| render(&edges, dx, dy, side);
    if label.chars().count() != 2 {
        // One figure, or "99+": the box of their ink (the first inked column to the last, the top
        // of the figures to the baseline) in the middle of the disc, moved onto whole pixels only
        // when that is less than a quarter of a pixel; otherwise left between two, smoothed.
        let snap = |edge: f32| {
            let by = edge.round() - edge;
            if by.abs() < 0.25 { by } else { 0.0 }
        };
        let dy = dy + snap(dy - height);
        // A lone "1" has its upright half a pixel right of the disc's middle, where the eye puts
        // the middle of a "1" (chosen by eye against its flag). The upright is made a whole number
        // of pixels wide (odd when that place is a pixel's middle, even when it is between two)
        // so that it is sharp; when that would change its weight by more than three quarters of
        // a pixel, it keeps its width, its edges smoothed, in the same place.
        if label == "1"
            && let Some((left, right)) = stem(&edges, height)
        {
            let at = centre + ONE_RIGHT;
            let (width, wanted) = (right - left, stem_width(right - left, at));
            if (wanted - width).abs() > 0.75 {
                return render(&edges, at - (left + right) / 2.0, dy, side);
            }
            let hinted = warp(&edges, left, right, wanted - width);
            return render(&hinted, at - (left + wanted / 2.0), dy, side);
        }
        return place(dx + snap(b[0] + dx), dy);
    }
    // Two figures: their ink's middle on the disc's, which balances a pair like "42" whose box
    // has more ink on one side.
    let Some((cx, cy)) = ink_centre(&place(dx, dy), side) else { return none };
    let (dx, dy) = (dx + centre - cx, dy + centre - cy);
    // Then, of the places within a quarter of a pixel of that, the one with the fewest
    // part-covered pixels (strokes on whole pixels) whose ink is still in the middle.
    let blur = |c: &[f32]| c.iter().map(|v| v * (1.0 - v)).sum::<f32>();
    let steps = [-0.25f32, -0.125, 0.0, 0.125, 0.25];
    let mut best: Option<(f32, Vec<f32>)> = None;
    for sx in steps {
        for sy in steps {
            let tried = place(dx + sx, dy + sy);
            let Some((cx, cy)) = ink_centre(&tried, side) else { continue };
            if (cx - centre).abs() > CENTRED || (cy - centre).abs() > CENTRED {
                continue;
            }
            let b = blur(&tried);
            if best.as_ref().is_none_or(|(least, _)| b < *least) {
                best = Some((b, tried));
            }
        }
    }
    best.map_or_else(|| place(dx, dy), |(_, c)| c)
}

/// `edges` moved by (`dx`, `dy`), as coverage of a `side` square. Small figures are thin: their
/// edges are filled out a little, so they hold their own on red.
#[cfg(any(test, target_os = "windows"))]
fn render(edges: &[[f32; 4]], dx: f32, dy: f32, side: usize) -> Vec<f32> {
    let placed: Vec<[f32; 4]> = edges.iter().map(|[x0, y0, x1, y1]| [x0 + dx, y0 + dy, x1 + dx, y1 + dy]).collect();
    let mut c = coverage(&placed, side);
    if side <= 20 {
        for v in &mut c {
            *v = v.powf(0.7);
        }
    }
    c
}

/// The upright of a figure: its left and right sides, the two outermost upright edges longer
/// than half the figure's `height`; none when it has none.
#[cfg(any(test, target_os = "windows"))]
fn stem(edges: &[[f32; 4]], height: f32) -> Option<(f32, f32)> {
    let uprights: Vec<f32> =
        edges.iter().filter(|[x0, y0, x1, y1]| (x1 - x0).abs() < 0.01 && (y1 - y0).abs() > height * 0.5).map(|[x0, ..]| *x0).collect();
    let left = uprights.iter().copied().reduce(f32::min)?;
    let right = uprights.iter().copied().reduce(f32::max)?;
    (right - left > 0.3).then_some((left, right))
}

/// How far right of the disc's middle a lone "1" has its upright, in pixels.
#[cfg(any(test, target_os = "windows"))]
const ONE_RIGHT: f32 = 0.5;

/// The whole number of pixels an upright `width` wide is drawn at, to have its middle at `at`: the
/// nearest even number when `at` is between two pixels, the nearest odd one when it is a pixel's
/// middle, so that both its sides fall between pixels.
#[cfg(any(test, target_os = "windows"))]
fn stem_width(width: f32, at: f32) -> f32 {
    if at.fract() == 0.0 { (2.0 * (width / 2.0).round()).max(2.0) } else { (2.0 * ((width - 1.0) / 2.0).round() + 1.0).max(1.0) }
}

/// `edges` with what lies between `left` and `right` stretched by `by` across, and what lies right
/// of it moved along with it.
#[cfg(any(test, target_os = "windows"))]
fn warp(edges: &[[f32; 4]], left: f32, right: f32, by: f32) -> Vec<[f32; 4]> {
    let span = right - left;
    let x = |x: f32| {
        if x <= left {
            x
        } else if x >= right || span <= 0.0 {
            x + by
        } else {
            x + by * (x - left) / span
        }
    };
    edges.iter().map(|[x0, y0, x1, y1]| [x(*x0), *y0, x(*x1), *y1]).collect()
}

/// How far the figures' ink may sit from the disc's middle, in pixels.
#[cfg(any(test, target_os = "windows"))]
const CENTRED: f32 = 0.2;

/// The middle of `cover`'s ink (each pixel weighted by how much of it is covered), in pixels from
/// the square's top left; none when nothing is covered.
#[cfg(any(test, target_os = "windows"))]
fn ink_centre(cover: &[f32], side: usize) -> Option<(f32, f32)> {
    let (mut sum, mut x, mut y) = (0.0f32, 0.0f32, 0.0f32);
    for (i, c) in cover.iter().enumerate() {
        sum += c;
        x += c * ((i % side) as f32 + 0.5);
        y += c * ((i / side) as f32 + 0.5);
    }
    (sum > 0.0).then(|| (x / sum, y / sum))
}

/// The count's picture: a white ring, a red disc inside it, and the figures of `label` in white,
/// in a `side` square, edges smoothed. RGBA, rows top to bottom, straight alpha.
#[cfg(any(test, target_os = "windows"))]
fn count_rgba(label: &str, side: usize) -> Vec<u8> {
    let side = side.clamp(*SIDES.start(), *SIDES.end());
    let centre = side as f32 / 2.0;
    let ring = side as f32 / 16.0;
    let (outer, inner) = (centre, centre - ring);
    let lit = figures(label, side, inner * 2.0);
    let mut out = Vec::with_capacity(side * side * 4);
    for y in 0..side {
        for x in 0..side {
            let (dx, dy) = (x as f32 + 0.5 - centre, y as f32 + 0.5 - centre);
            let d = (dx * dx + dy * dy).sqrt();
            let a_ring = (outer - d + 0.5).clamp(0.0, 1.0);
            let a_disc = (inner - d + 0.5).clamp(0.0, 1.0);
            let a_text = lit.get(y * side + x).copied().unwrap_or(0.0) * a_disc;
            // Layer over layer, premultiplied: the ring, the disc, the figures.
            let mut px = [0.0f32; 4];
            for (colour, a) in [(RING, a_ring), (RED, a_disc), ([255, 255, 255], a_text)] {
                for (p, c) in px.iter_mut().zip(colour) {
                    *p = f32::from(c) / 255.0 * a + *p * (1.0 - a);
                }
                px[3] = a + px[3] * (1.0 - a);
            }
            let alpha = px[3];
            let straight = |v: f32| if alpha > 0.0 { (v / alpha * 255.0).round().clamp(0.0, 255.0) as u8 } else { 0 };
            out.extend_from_slice(&[straight(px[0]), straight(px[1]), straight(px[2]), (alpha * 255.0).round().clamp(0.0, 255.0) as u8]);
        }
    }
    out
}

#[cfg(test)]
#[path = "taskbar_count_tests.rs"]
mod taskbar_count_tests;
