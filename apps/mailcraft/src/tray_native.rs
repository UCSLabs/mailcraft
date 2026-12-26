// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! Windows notification area and macOS menu bar, created and owned on the GUI thread.

use std::sync::{Arc, Mutex, PoisonError};

#[cfg(target_os = "windows")]
use tray_icon::menu::MenuEvent;
use tray_icon::menu::{Menu, MenuItem, PredefinedMenuItem};
use tray_icon::{MouseButton, MouseButtonState, TrayIcon, TrayIconBuilder, TrayIconEvent};

use super::mark::{self, Look};
#[cfg(target_os = "windows")]
use super::{QUIT, SYNC};
use super::{SHOW, Signals};
use mailcraft_ui_egui::i18n::{self, Lang};
use mailcraft_ui_egui::menubar::tray_tooltip;

/// Whose icon is in the tray now. tray-icon keeps the first click handler it is given for the whole
/// run, so the handler looks here: an icon made again answers its clicks too.
static CLICKS: Mutex<Option<Arc<Signals>>> = Mutex::new(None);

pub(super) fn take_clicks(signals: Arc<Signals>) {
    *CLICKS.lock().unwrap_or_else(PoisonError::into_inner) = Some(signals);
}

pub(super) fn clicked() {
    let signals = CLICKS.lock().unwrap_or_else(PoisonError::into_inner).clone();
    if let Some(signals) = signals {
        signals.send(SHOW);
    }
}

pub struct Backend {
    icon: Option<TrayIcon>,
    show: MenuItem,
    sync: MenuItem,
    quit: MenuItem,
    lang: Lang,
    icons: Option<[tray_icon::Icon; 4]>,
    /// What the icon and its tooltip say now.
    look: Look,
    tooltip: String,
}

impl Backend {
    pub fn start(signals: Arc<Signals>) -> Self {
        let (show, sync, quit) = mailcraft_ui_egui::menubar::tray_text();
        let show = MenuItem::with_id("mailcraft.tray.show", show, true, None);
        let sync = MenuItem::with_id("mailcraft.tray.sync", sync, true, None);
        let quit = MenuItem::with_id("mailcraft.tray.quit", quit, true, None);
        let build = || -> Result<_, Box<dyn std::error::Error>> {
            #[cfg(target_os = "macos")]
            let icons = super::template_icons();
            #[cfg(not(target_os = "macos"))]
            let icons = super::icons().ok_or("MailCraft icon couldn't be read")?;
            let [plain, unread, sign_in, both] = mark::all(icons, cfg!(target_os = "macos"));
            let icons = [to_icon(plain)?, to_icon(unread)?, to_icon(sign_in)?, to_icon(both)?];
            let first = Look::default().of(&icons).clone();
            let menu = Menu::new();
            menu.append_items(&[&show, &sync, &PredefinedMenuItem::separator(), &quit])?;
            let builder = TrayIconBuilder::new();
            #[cfg(target_os = "macos")]
            let builder = builder.with_icon_templated(first);
            #[cfg(not(target_os = "macos"))]
            let builder = builder.with_icon(first);
            let icon = builder.with_tooltip(tray_tooltip(0)).with_menu(Box::new(menu)).with_menu_on_left_click(cfg!(target_os = "macos")).build()?;
            Ok((icon, icons))
        };
        let (icon, icons) = match build() {
            Ok((icon, icons)) => (Some(icon), Some(icons)),
            Err(e) => {
                log::warn!("system tray unavailable; closing will exit MailCraft: {e}");
                (None, None)
            }
        };
        signals.online(icon.is_some());
        // muda has one global menu handler. The macOS app menu dispatches our ids too.
        #[cfg(target_os = "windows")]
        {
            let signals = signals.clone();
            MenuEvent::set_event_handler(Some(Arc::new(move |event: MenuEvent| {
                if let Some(action) = menu_action(event.id.as_ref()) {
                    signals.send(action);
                }
            })));
        }
        take_clicks(signals);
        TrayIconEvent::set_event_handler(Some(|event| {
            if matches!(event, TrayIconEvent::Click { button: MouseButton::Left, button_state: MouseButtonState::Up, .. }) {
                clicked();
            }
        }));
        Self { icon, show, sync, quit, lang: i18n::current(), icons, look: Look::default(), tooltip: tray_tooltip(0) }
    }

    pub fn poll(&mut self, look: Look) {
        if self.look != look
            && let (Some(icon), Some(icons)) = (&self.icon, &self.icons)
        {
            let next = Some(look.of(icons).clone());
            #[cfg(target_os = "macos")]
            let updated = icon.set_icon_templated(next);
            #[cfg(not(target_os = "macos"))]
            let updated = icon.set_icon(next);
            match updated {
                Ok(()) => self.look = look,
                Err(e) => log::debug!("tray icon couldn't be updated: {e}"),
            }
        }
        let lang = i18n::current();
        if self.lang != lang {
            self.lang = lang;
            let (show, sync, quit) = mailcraft_ui_egui::menubar::tray_text();
            self.show.set_text(show);
            self.sync.set_text(sync);
            self.quit.set_text(quit);
        }
        // (The shell takes no change while the taskbar is away: asked again until it does.)
        let tooltip = tray_tooltip(look.sign_in);
        if self.tooltip != tooltip
            && let Some(icon) = &self.icon
            && icon.set_tooltip(Some(&tooltip)).is_ok()
        {
            self.tooltip = tooltip;
        }
    }
    pub fn ready(&self) -> bool {
        self.icon.is_some()
    }

    /// The icon is in the tray itself. On Windows the icon can be made before the taskbar is up
    /// (at sign-in): it is put in place when the taskbar comes. Until then, and once the taskbar
    /// is gone, the shell knows of no place for it and refuses to change it. One among the hidden
    /// icons may have no place either, but the shell still takes a change to it (its tooltip, to
    /// what it is already), and the owner can still click it.
    pub fn placed(&self) -> bool {
        #[cfg(target_os = "windows")]
        return self.icon.as_ref().is_some_and(|icon| icon.rect().is_some() || icon.set_tooltip(Some(&self.tooltip)).is_ok());
        #[cfg(not(target_os = "windows"))]
        return self.icon.is_some();
    }
}

/// macOS draws the icon at 2 pixels per point, so the 36 px artwork is 18 points high and stays
/// sharp on Retina displays; elsewhere the scale is not used.
fn to_icon(icon: egui::IconData) -> Result<tray_icon::Icon, tray_icon::BadIcon> {
    let scale = if cfg!(target_os = "macos") { 2.0 } else { 1.0 };
    tray_icon::Icon::from_rgba_with_scale(icon.rgba, icon.width, icon.height, scale)
}

#[cfg(target_os = "windows")]
fn menu_action(id: &str) -> Option<u8> {
    match id {
        "mailcraft.tray.show" => Some(SHOW),
        "mailcraft.tray.quit" => Some(QUIT),
        "mailcraft.tray.sync" => Some(SYNC),
        _ => None,
    }
}
