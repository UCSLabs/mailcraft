// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! The tray icon's sign-in mark: seen at the size a tray draws it, and never over the unread dot.

use super::*;

fn changed(before: &egui::IconData, after: &egui::IconData) -> Vec<(usize, usize)> {
    let width = before.width as usize;
    let pairs = before.rgba.as_chunks::<4>().0.iter().zip(after.rgba.as_chunks::<4>().0).enumerate();
    pairs.filter(|(_, (a, b))| a != b).map(|(i, _)| (i % width, i / width)).collect()
}

fn at(icon: &egui::IconData, x: f32, y: f32) -> [u8; 4] {
    let (x, y) = ((x * icon.width as f32) as usize, (y * icon.height as f32) as usize);
    icon.rgba.as_chunks::<4>().0[y * icon.width as usize + x]
}

#[test]
fn each_look_has_an_icon_of_its_own() {
    let look = |unread, sign_in| *Look { unread, sign_in }.of(&[0, 1, 2, 3]);
    assert_eq!([look(false, 0), look(true, 0), look(false, 1), look(true, 7)], [0, 1, 2, 3]);
    let icons = all(crate::tray::icons().unwrap(), false);
    for (i, a) in icons.iter().enumerate() {
        assert!(icons.iter().skip(i + 1).all(|b| a.rgba != b.rgba));
    }
    if let Ok(dir) = std::env::var("MAILCRAFT_SHOTS_DIR") {
        let template = all(crate::tray::template::template_icons(), true);
        for (i, icon) in icons.iter().chain(&template).enumerate() {
            let png = image::RgbaImage::from_raw(icon.width, icon.height, icon.rgba.clone()).unwrap();
            png.save(std::path::Path::new(&dir).join(format!("tray-{i}.png"))).unwrap();
        }
    }
}

#[test]
fn the_mark_is_amber_in_the_bottom_right_and_leaves_the_unread_dot_alone() {
    let [plain, unread] = crate::tray::icons().unwrap();
    let marked_plain = marked(&plain, false);
    let (width, height) = (plain.width as usize, plain.height as usize);
    let touched = changed(&plain, &marked_plain);
    assert!(touched.len() * 100 > width * height * 12, "big enough to be seen in a tray: {}", touched.len());
    assert!(touched.iter().all(|(x, y)| x * 100 >= width * 45 && y * 100 >= height * 45));
    let [r, g, b, a] = at(&marked_plain, CENTER + 0.13, CENTER);
    assert_eq!([r, g, b, a], [245, 165, 20, 255]);
    let [r, g, b, _] = at(&marked_plain, CENTER, CENTER - 0.05);
    assert!(r < 60 && g < 60 && b < 60, "the exclamation mark is dark on it");
    let both = marked(&unread, false);
    let dot = changed(&plain, &unread);
    assert!(changed(&unread, &both).iter().all(|p| !dot.contains(p)), "the dot is as it was");
}

#[test]
fn the_menu_bars_mark_is_alpha_only_and_clear_of_the_dot() {
    let [plain, unread] = crate::tray::template::template_icons();
    let both = marked(&unread, true);
    assert!(both.rgba.as_chunks::<4>().0.iter().all(|p| p[..3] == [0, 0, 0]));
    assert_eq!(at(&both, CENTER + 0.13, CENTER)[3], 255, "the disc is solid");
    assert!(at(&both, CENTER, CENTER - 0.05)[3] < 128, "the exclamation mark is cut out of it");
    let dot = changed(&plain, &unread);
    assert!(changed(&unread, &both).iter().all(|p| !dot.contains(p)));
}

#[test]
fn an_icon_with_nothing_in_it_is_no_trouble() {
    let nothing = egui::IconData { rgba: Vec::new(), width: 0, height: 0 };
    assert!(marked(&nothing, false).rgba.is_empty() && marked(&nothing, true).rgba.is_empty());
}
