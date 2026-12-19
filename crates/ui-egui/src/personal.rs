// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! The owner's own interface font and icons (File › Options). MailCraft ships none of them: it
//! reads a `.ttf`/`.otf` file and a folder of `<icon name>.svg` files the owner picked. A file
//! that is missing, too large or not what it says is ignored, and the built-in one is drawn.

use std::collections::HashMap;
use std::io::Read;
use std::path::Path;
use std::sync::Arc;

use egui::{Color32, FontData, Rect, pos2};
use serde_json::{Value, json};

use crate::files::{AfterPick, FileDialogRequest};
use crate::reading::svg;
use crate::{MailApp, icons, theme};

/// The most read of a font file, and of one icon.
const MAX_FONT_BYTES: u64 = 20 * 1024 * 1024;
const MAX_ICON_BYTES: u64 = 64 * 1024;

fn read_capped(path: &Path, most: u64) -> Option<Vec<u8>> {
    // (A pipe or a device would never end, or never answer: regular files only.)
    if !std::fs::metadata(path).ok()?.is_file() {
        return None;
    }
    let mut bytes = Vec::new();
    std::fs::File::open(path).ok()?.take(most + 1).read_to_end(&mut bytes).ok()?;
    (bytes.len() as u64 <= most).then_some(bytes)
}

fn font(path: &str) -> Option<Vec<u8>> {
    read_capped(Path::new(path), MAX_FONT_BYTES).filter(|b| theme::is_face(b, 0))
}

/// Install the interface fonts with the owner's face in front of every proportional family.
pub(crate) fn install_font(ctx: &egui::Context, path: &str, japanese: bool) {
    let Some(bytes) = (!path.is_empty()).then(|| font(path)).flatten() else {
        theme::install_fonts_preferring(ctx, japanese);
        return;
    };
    let mut fonts = theme::font_definitions();
    fonts.font_data.insert("Personal".into(), Arc::new(FontData::from_owned(bytes)));
    for (family, names) in fonts.families.iter_mut() {
        if *family != egui::FontFamily::Monospace {
            names.insert(0, "Personal".into());
        }
    }
    ctx.set_fonts(fonts);
}

/// The icons read from the owner's folder, and the textures drawn from them by size.
#[derive(Default)]
struct Icons {
    files: HashMap<&'static str, Vec<u8>>,
    drawn: HashMap<(&'static str, u32), Option<egui::TextureHandle>>,
}

type Shared = Arc<std::sync::Mutex<Icons>>;

fn slot() -> egui::Id {
    egui::Id::unique("mailcraft-personal-icons")
}

/// Read the icons of `folder` (empty: none), replacing what was read before. Says how many.
pub(crate) fn install_icons(ctx: &egui::Context, folder: &str) -> usize {
    let mut read = Icons::default();
    if !folder.is_empty() {
        for name in icons::NAMES {
            let path = Path::new(folder).join(format!("{name}.svg"));
            if let Some(bytes) = read_capped(&path, MAX_ICON_BYTES).filter(|b| svg::probe(b).is_some()) {
                read.files.insert(name, bytes);
            }
        }
    }
    let n = read.files.len();
    ctx.data_mut(|d| d.insert_temp::<Shared>(slot(), Arc::new(std::sync::Mutex::new(read))));
    n
}

/// Paint the owner's icon `name` into `r` in the ink `c`; `false` when they have none by that name.
/// Only its shape is used, so that it follows the theme as the built-in ones do.
pub(crate) fn paint(p: &egui::Painter, r: Rect, name: &str, c: Color32) -> bool {
    let ctx = p.ctx();
    let Some(shared) = ctx.data(|d| d.get_temp::<Shared>(slot())) else { return false };
    let side = (r.width().min(r.height()) * p.pixels_per_point()).round().clamp(1.0, 256.0) as u32;
    let texture = {
        let mut icons = shared.lock().unwrap_or_else(|e| e.into_inner());
        let Some((&name, bytes)) = icons.files.get_key_value(name) else { return false };
        let bytes = bytes.clone();
        icons
            .drawn
            .entry((name, side))
            .or_insert_with(|| {
                let mut image = svg::decode(&bytes, side, side)?;
                for pixel in &mut image.pixels {
                    let a = pixel.a();
                    *pixel = Color32::from_rgba_premultiplied(a, a, a, a);
                }
                Some(ctx.load_texture(format!("icon-{name}-{side}"), image, egui::TextureOptions::LINEAR))
            })
            .clone()
    };
    let Some(texture) = texture else { return false };
    let [w, h] = texture.size();
    let size = egui::vec2(w as f32, h as f32) / p.pixels_per_point();
    let at = Rect::from_center_size(r.center(), size);
    p.image(texture.id(), at, Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)), c);
    true
}

/// `ui.personalFont`, `ui.personalIcons` and the two pickers; `None` for any other command.
pub(crate) fn command(app: &mut MailApp, id: &str, p: &Value) -> Option<Result<Value, String>> {
    if !matches!(id, "ui.personalFont" | "ui.personalIcons" | "ui.chooseFont" | "ui.chooseIconFolder") {
        return None;
    }
    Some(configure(app, id, p))
}

fn configure(app: &mut MailApp, id: &str, p: &Value) -> Result<Value, String> {
    if cfg!(target_arch = "wasm32") || app.session.agent.is_some() {
        return Err(tl!("Your own font and icons can only be chosen by the owner in the desktop app.").into());
    }
    match id {
        "ui.chooseFont" => {
            let after = AfterPick::Export { command: "ui.personalFont".into(), params: json!({}) };
            return crate::files::ask(app, FileDialogRequest::Open { purpose: "personalFont".into() }, after);
        }
        "ui.chooseIconFolder" => {
            let after = AfterPick::Export { command: "ui.personalIcons".into(), params: json!({}) };
            return crate::files::ask(app, FileDialogRequest::Folder, after);
        }
        _ => {}
    }
    let path = p.get("path").and_then(Value::as_str).ok_or_else(|| "`path` is text (empty for the built-in one)".to_string())?;
    if path.len() > 4096 || path.contains('\0') || (!path.is_empty() && !Path::new(path).is_absolute()) {
        return Err(tl!("Choose an absolute local path.").into());
    }
    if id == "ui.personalFont" {
        if !path.is_empty() && font(path).is_none() {
            return Err(tl!("That is not a TrueType or OpenType font of at most 20 MB.").into());
        }
        app.ui.custom_font = path.to_string();
    } else {
        app.ui.icon_folder = path.to_string();
        // Read again even when it is the same folder: its files may have changed.
        app.applied_icons = None;
    }
    Ok(json!({"path": path}))
}

/// File › Options: the two choices, each with its way back.
#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn options(app: &mut MailApp, ui: &mut egui::Ui) {
    let rows = [
        (tl!("Interface font"), app.ui.custom_font.clone(), "ui.chooseFont", "ui.personalFont"),
        (tl!("Icon folder (SVG)"), app.ui.icon_folder.clone(), "ui.chooseIconFolder", "ui.personalIcons"),
    ];
    for (label, current, choose, set) in rows {
        crate::backstage::row(ui, label, |ui| {
            if ui.button(tl!("Choose…")).clicked() {
                let _ = app.run(choose, json!({}));
            }
            if !current.is_empty() {
                if ui.button(tl!("Use the built-in one")).clicked() {
                    let _ = app.run(set, json!({"path": ""}));
                }
                ui.label(Path::new(&current).file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default());
            }
        });
    }
}

#[cfg(test)]
#[path = "personal_tests.rs"]
mod tests;
