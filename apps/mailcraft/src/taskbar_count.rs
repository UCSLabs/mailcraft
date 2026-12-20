// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! The taskbar icon's overlay (Windows): a red dot for new mail, or the number of unread messages
//! in the Inboxes, as File > Options > Desktop alerts chooses. The window decides what it should
//! be ([`mailcraft_ui_egui::MailApp::taskbar_overlay`]); this only shows it, and tells Windows only
//! when that changes.
//!
//! The overlay is an icon Windows puts at the button's lower corner. Painting into the icon
//! cannot leave the icon's square. The dot and the figures are drawn here, in code.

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
    /// What the button shows. Only Windows reads it back.
    #[cfg(target_os = "windows")]
    shown: Shown,
    #[cfg(target_os = "windows")]
    said: bool,
    /// The main window. Learned while it is in front, and, before it ever has been, found among
    /// this process's own top-level windows, so mail that arrives first still gets a dot. A
    /// compose or reminder window is another window of this process; only a window with no owner
    /// is kept, and the overlay is only ever put on that handle.
    #[cfg(target_os = "windows")]
    main: Option<winsafe::HWND>,
    /// The dot's icon, built once. winsafe 0.0.29 has no `CreateIconIndirect`, so the bytes are
    /// loaded through a file that is removed as soon as the icon exists.
    #[cfg(target_os = "windows")]
    dot: Option<winsafe::guard::DestroyIconGuard>,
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
            shown: Shown::Nothing,
            #[cfg(target_os = "windows")]
            said: false,
            #[cfg(target_os = "windows")]
            main: None,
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

    /// Show `want` on the main window's taskbar button. `in_front` is the main window. Windows
    /// only: elsewhere the taskbar button is not the window's to mark. A refusal is said once and
    /// tried again after a few seconds. Answers when to look again (a retry, or the overlay put
    /// back), for a window that draws no frame by itself while it is in the background.
    pub fn apply(&mut self, want: Shown, in_front: bool) -> Option<std::time::Instant> {
        #[cfg(target_os = "windows")]
        {
            self.hand(want, in_front)
        }
        #[cfg(not(target_os = "windows"))]
        {
            let _ = (want, in_front);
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
/// change. The same overlay is sent again only once `reassert_at` is due; a different one is sent
/// at once. Nothing shown is not sent again.
#[cfg(any(test, target_os = "windows"))]
fn send_overlay(
    shown: &Shown,
    want: &Shown,
    now: std::time::Instant,
    retry_at: Option<std::time::Instant>,
    reassert_at: Option<std::time::Instant>,
) -> bool {
    if retry_at.is_some_and(|at| now < at) {
        return false;
    }
    if shown == want { *want != Shown::Nothing && reassert_at.is_some_and(|at| now >= at) } else { true }
}

#[cfg(target_os = "windows")]
fn ours(hwnd: &winsafe::HWND) -> bool {
    let (_, owner) = hwnd.GetWindowThreadProcessId();
    owner == std::process::id()
}

/// A window another of this process owns (a compose or reminder window) is not the main one.
#[cfg(target_os = "windows")]
fn unowned(hwnd: &winsafe::HWND) -> bool {
    hwnd.GetWindow(winsafe::co::GW::OWNER).is_err()
}

/// The side of a small icon for `hwnd`'s monitor, which the overlay is drawn at: 16 at 100 %,
/// 20 at 125 %, 24 at 150 %.
#[cfg(target_os = "windows")]
fn small_icon_side(hwnd: &winsafe::HWND) -> i32 {
    winsafe::GetSystemMetricsForDpi(winsafe::co::SM::CXSMICON, hwnd.GetDpiForWindow()).ok().filter(|side| (16..=64).contains(side)).unwrap_or(16)
}

#[cfg(target_os = "windows")]
impl Icons {
    fn remember_main(&mut self) {
        let Some(hwnd) = winsafe::HWND::GetForegroundWindow() else { return };
        if ours(&hwnd) && unowned(&hwnd) {
            self.main = Some(hwnd);
        }
    }

    /// A top-level window of this process that nobody owns: the main window, even when it has
    /// never been in front.
    fn find_main() -> Option<winsafe::HWND> {
        let mut found = None;
        let _ = winsafe::EnumWindows(|hwnd| {
            if found.is_none() && ours(&hwnd) && unowned(&hwnd) && hwnd.IsWindowVisible() {
                found = Some(hwnd);
            }
            found.is_none()
        });
        found
    }

    fn hand(&mut self, want: Shown, in_front: bool) -> Option<std::time::Instant> {
        if in_front {
            self.remember_main();
        }
        let now = std::time::Instant::now();
        if send_overlay(&self.shown, &want, now, self.retry_at, self.reassert_at) {
            if self.main.is_none() {
                self.main = Self::find_main();
            }
            match self.main.take().filter(|hwnd| hwnd.IsWindow()) {
                // No window to mark yet: looked for again in a few seconds, not on every frame.
                None => self.retry_at = Some(now + RETRY),
                Some(hwnd) => {
                    let sent = self.set_overlay(&hwnd, &want);
                    self.main = Some(hwnd);
                    match sent {
                        Ok(()) => {
                            self.retry_at = None;
                            self.reassert_at = (want != Shown::Nothing).then(|| now + REASSERT);
                            self.shown = want;
                        }
                        Err(e) => {
                            self.retry_at = Some(std::time::Instant::now() + RETRY);
                            note(&mut self.said, &e);
                        }
                    }
                }
            }
        }
        self.retry_at.or(self.reassert_at)
    }

    /// The overlay `want` on the main window's taskbar button.
    fn set_overlay(&mut self, hwnd: &winsafe::HWND, want: &Shown) -> Result<(), String> {
        use winsafe::prelude::*;
        let list = winsafe::CoCreateInstance::<winsafe::ITaskbarList3>(
            &winsafe::co::CLSID::TaskbarList,
            None::<&winsafe::IUnknown>,
            winsafe::co::CLSCTX::INPROC_SERVER,
        )
        .map_err(|e| e.to_string())?;
        list.HrInit().map_err(|e| e.to_string())?;
        match want {
            Shown::Nothing => list.SetOverlayIcon(hwnd, None, "").map_err(|e| e.to_string()),
            Shown::Dot { words } => {
                if self.dot.is_none() {
                    self.dot = Some(load_icon(&dot_icon(), 16)?);
                }
                let Some(icon) = self.dot.as_ref() else {
                    return Err("the dot's icon couldn't be made".to_string());
                };
                list.SetOverlayIcon(hwnd, Some(icon), words).map_err(|e| e.to_string())
            }
            Shown::Count { label, words } => {
                let side = small_icon_side(hwnd);
                let key = (label.clone(), side);
                if !self.counts.iter().any(|(k, _)| *k == key) {
                    if self.counts.len() >= KEPT {
                        self.counts.clear();
                    }
                    let edge = usize::try_from(side).unwrap_or(16);
                    let icon = load_icon(&ico(edge, &count_rgba(label, edge)), side)?;
                    self.counts.push((key.clone(), icon));
                }
                let Some((_, icon)) = self.counts.iter().find(|(k, _)| *k == key) else {
                    return Err("the count's icon couldn't be made".to_string());
                };
                list.SetOverlayIcon(hwnd, Some(icon), words).map_err(|e| e.to_string())
            }
        }
    }
}

/// An icon, loaded from a file that exists only for that load. The name is not a fixed one, and
/// the file is removed once the icon is in memory.
#[cfg(target_os = "windows")]
fn load_icon(bytes: &[u8], side: i32) -> Result<winsafe::guard::DestroyIconGuard, String> {
    use std::io::Write;
    use winsafe::prelude::*;
    /// Removes the icon file however the load ends, including a failed write.
    struct RemoveFile(std::path::PathBuf);
    impl Drop for RemoveFile {
        fn drop(&mut self) {
            let _ = std::fs::remove_file(&self.0);
        }
    }
    let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0);
    let path = std::env::temp_dir().join(format!("mailcraft-dot-{}-{nanos}.ico", std::process::id()));
    let mut file = std::fs::OpenOptions::new().write(true).create_new(true).open(&path).map_err(|e| e.to_string())?;
    let remove = RemoveFile(path);
    file.write_all(bytes).map_err(|e| e.to_string())?;
    drop(file);
    let text = remove.0.to_str().ok_or_else(|| "the overlay's icon couldn't be kept".to_string())?;
    winsafe::HINSTANCE::NULL
        .LoadImageIcon(winsafe::IdOicStr::from_str(text), winsafe::SIZE { cx: side, cy: side }, winsafe::co::LR::LOADFROMFILE)
        .map_err(|e| e.to_string())
}

/// A 16×16 icon: a red dot on a clear square. The corner pixels are clear.
#[cfg(any(test, target_os = "windows"))]
fn dot_icon() -> Vec<u8> {
    const SIDE: usize = 16;
    let xor = SIDE * SIDE * 4;
    let mask = 4 * SIDE;
    let image = 40 + xor + mask;
    let mut bytes = Vec::with_capacity(22 + image);
    bytes.extend_from_slice(&[0, 0, 1, 0, 1, 0, SIDE as u8, SIDE as u8, 0, 0]);
    bytes.extend_from_slice(&1u16.to_le_bytes());
    bytes.extend_from_slice(&32u16.to_le_bytes());
    bytes.extend_from_slice(&(image as u32).to_le_bytes());
    bytes.extend_from_slice(&22u32.to_le_bytes());
    bytes.extend_from_slice(&40u32.to_le_bytes());
    bytes.extend_from_slice(&(SIDE as i32).to_le_bytes());
    bytes.extend_from_slice(&((SIDE as i32) * 2).to_le_bytes());
    bytes.extend_from_slice(&1u16.to_le_bytes());
    bytes.extend_from_slice(&32u16.to_le_bytes());
    bytes.extend_from_slice(&0u32.to_le_bytes());
    bytes.extend_from_slice(&(xor as u32).to_le_bytes());
    bytes.extend_from_slice(&[0u8; 16]);
    for y in (0..SIDE).rev() {
        for x in 0..SIDE {
            if dot_pixel(x, y) {
                bytes.extend_from_slice(&[32, 32, 220, 255]);
            } else {
                bytes.extend_from_slice(&[0, 0, 0, 0]);
            }
        }
    }
    for y in (0..SIDE).rev() {
        let mut row = [0u8; 4];
        for x in 0..SIDE {
            if !dot_pixel(x, y)
                && let Some(cell) = row.get_mut(x / 8)
            {
                *cell |= 1 << (7 - (x % 8));
            }
        }
        bytes.extend_from_slice(&row);
    }
    bytes
}

/// Whether `(x, y)` is inside the dot. The middle of the 16×16 square, a small radius.
#[cfg(any(test, target_os = "windows"))]
fn dot_pixel(x: usize, y: usize) -> bool {
    let dx = x as i32 - 7;
    let dy = y as i32 - 7;
    dx * dx + dy * dy <= 16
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

/// Figures drawn on a grid, `#` for a lit cell: each a few cells wide, all as tall as the font.
#[cfg(any(test, target_os = "windows"))]
struct Font {
    rows: usize,
    glyphs: &'static [(char, &'static [&'static str])],
}

/// Figures three cells wide and five tall: they fit "99+" into 16 pixels.
#[cfg(any(test, target_os = "windows"))]
const SMALL: Font = Font {
    rows: 5,
    glyphs: &[
        ('0', &["###", "#.#", "#.#", "#.#", "###"]),
        ('1', &[".#.", "##.", ".#.", ".#.", "###"]),
        ('2', &["###", "..#", "###", "#..", "###"]),
        ('3', &["###", "..#", ".##", "..#", "###"]),
        ('4', &["#.#", "#.#", "###", "..#", "..#"]),
        ('5', &["###", "#..", "###", "..#", "###"]),
        ('6', &["###", "#..", "###", "#.#", "###"]),
        ('7', &["###", "..#", "..#", "..#", "..#"]),
        ('8', &["###", "#.#", "###", "#.#", "###"]),
        ('9', &["###", "#.#", "###", "..#", "###"]),
        ('+', &["...", ".#.", "###", ".#.", "..."]),
    ],
};

/// Rounder figures four cells wide and seven tall, for two figures in 16 pixels.
#[cfg(any(test, target_os = "windows"))]
const TALL: Font = Font {
    rows: 7,
    glyphs: &[
        ('0', &[".##.", "#..#", "#..#", "#..#", "#..#", "#..#", ".##."]),
        ('1', &["..#.", ".##.", "..#.", "..#.", "..#.", "..#.", ".###"]),
        ('2', &[".##.", "#..#", "...#", "..#.", ".#..", "#...", "####"]),
        ('3', &[".##.", "#..#", "...#", ".##.", "...#", "#..#", ".##."]),
        ('4', &["...#", "..##", ".#.#", "#..#", "####", "...#", "...#"]),
        ('5', &["####", "#...", "###.", "...#", "...#", "#..#", ".##."]),
        ('6', &[".##.", "#...", "#...", "###.", "#..#", "#..#", ".##."]),
        ('7', &["####", "...#", "..#.", "..#.", ".#..", ".#..", ".#.."]),
        ('8', &[".##.", "#..#", "#..#", ".##.", "#..#", "#..#", ".##."]),
        ('9', &[".##.", "#..#", "#..#", ".###", "...#", "...#", ".##."]),
        ('+', &["...", "...", ".#.", "###", ".#.", "...", "..."]),
    ],
};

#[cfg(any(test, target_os = "windows"))]
impl Font {
    fn glyph(&self, c: char) -> Option<&'static [&'static str]> {
        self.glyphs.iter().find(|(g, _)| *g == c).map(|(_, rows)| *rows)
    }

    /// How many cells wide `label` is, a cell between figures; none when a figure isn't drawn.
    fn width(&self, label: &str) -> Option<usize> {
        let mut cells = 0usize;
        for (i, c) in label.chars().enumerate() {
            let glyph = self.glyph(c)?;
            cells = cells.saturating_add(glyph.first().map_or(0, |row| row.len())).saturating_add(usize::from(i > 0));
        }
        Some(cells)
    }
}

/// Which pixels of a `side` square are the figures of `label`, row by row: in the font and at the
/// whole-pixel scale that make them tallest while their box stays inside the disc with a pixel to
/// spare, and no taller than two thirds of it. Whole pixels keep the figures sharp at every size.
#[cfg(any(test, target_os = "windows"))]
fn figures(label: &str, side: usize) -> Vec<bool> {
    let mut lit = vec![false; side.saturating_mul(side)];
    let centre = side as f32 / 2.0;
    let room = centre - 1.0;
    let inside = |x: usize, y: usize| {
        let (dx, dy) = (x as f32 - centre, y as f32 - centre);
        dx * dx + dy * dy <= room * room
    };
    // (height, rounder font, font, scale, width)
    let mut best: Option<(usize, bool, &Font, usize, usize)> = None;
    for (font, round) in [(&SMALL, false), (&TALL, true)] {
        let Some(cells) = font.width(label) else { continue };
        for scale in 1..=8usize {
            let (w, h) = (cells.saturating_mul(scale), font.rows.saturating_mul(scale));
            if w > side || h.saturating_mul(3) > side.saturating_mul(2) {
                continue;
            }
            let (x0, y0) = ((side - w) / 2, (side - h) / 2);
            if !(inside(x0, y0) && inside(x0 + w, y0) && inside(x0, y0 + h) && inside(x0 + w, y0 + h)) {
                continue;
            }
            if best.is_none_or(|(bh, bround, ..)| (h, round) > (bh, bround)) {
                best = Some((h, round, font, scale, w));
            }
        }
    }
    let Some((h, _, font, scale, w)) = best else { return lit };
    let (mut x, y0) = ((side - w) / 2, (side - h) / 2);
    for c in label.chars() {
        let Some(glyph) = font.glyph(c) else { return lit };
        let columns = glyph.first().map_or(0, |row| row.len());
        for (r, row) in glyph.iter().enumerate() {
            for (col, cell) in row.bytes().enumerate() {
                if cell != b'#' {
                    continue;
                }
                for dy in 0..scale {
                    for dx in 0..scale {
                        let (px, py) = (x + col * scale + dx, y0 + r * scale + dy);
                        if px < side
                            && let Some(spot) = lit.get_mut(py * side + px)
                        {
                            *spot = true;
                        }
                    }
                }
            }
        }
        x += (columns + 1) * scale;
    }
    lit
}

/// The red of the dot and of the count's disc.
#[cfg(any(test, target_os = "windows"))]
const RED: [u8; 3] = [220, 32, 32];

/// The count's picture: a red disc filling a `side` square, its edge smoothed, with the figures of
/// `label` in white. RGBA, rows top to bottom, straight alpha.
#[cfg(any(test, target_os = "windows"))]
fn count_rgba(label: &str, side: usize) -> Vec<u8> {
    let side = side.clamp(*SIDES.start(), *SIDES.end());
    let lit = figures(label, side);
    let centre = side as f32 / 2.0;
    const SAMPLES: usize = 4;
    let mut out = Vec::with_capacity(side * side * 4);
    for y in 0..side {
        for x in 0..side {
            // How much of the pixel the disc covers, from a few points across it.
            let mut covered = 0usize;
            for sy in 0..SAMPLES {
                for sx in 0..SAMPLES {
                    let u = x as f32 + (sx as f32 + 0.5) / SAMPLES as f32 - centre;
                    let v = y as f32 + (sy as f32 + 0.5) / SAMPLES as f32 - centre;
                    covered += usize::from(u * u + v * v <= centre * centre);
                }
            }
            let alpha = (covered * 255 / (SAMPLES * SAMPLES)) as u8;
            let white = lit.get(y * side + x).copied().unwrap_or(false) && alpha > 0;
            let [r, g, b] = if white { [255, 255, 255] } else { RED };
            out.extend_from_slice(&[r, g, b, alpha]);
        }
    }
    out
}

#[cfg(test)]
#[path = "taskbar_count_tests.rs"]
mod taskbar_count_tests;
