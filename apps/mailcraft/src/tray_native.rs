// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! Windows notification area and macOS menu bar, created and owned on the GUI thread.

use std::sync::{Arc, Mutex, PoisonError};

#[cfg(target_os = "windows")]
use tray_icon::menu::MenuEvent;
use tray_icon::menu::{Menu, MenuItem, PredefinedMenuItem};
use tray_icon::{MouseButton, MouseButtonState, TrayIcon, TrayIconBuilder, TrayIconEvent};

#[cfg(target_os = "windows")]
use super::{QUIT, SYNC};
use super::{SHOW, Signals};
use mailcraft_ui_egui::i18n::{self, Lang};

const TOOLTIP: &str = "MailCraft";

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
    icons: Option<[tray_icon::Icon; 2]>,
    badged: bool,
}

impl Backend {
    pub fn start(signals: Arc<Signals>) -> Self {
        let (show, sync, quit) = mailcraft_ui_egui::menubar::tray_text();
        let show = MenuItem::with_id("mailcraft.tray.show", show, true, None);
        let sync = MenuItem::with_id("mailcraft.tray.sync", sync, true, None);
        let quit = MenuItem::with_id("mailcraft.tray.quit", quit, true, None);
        let build = || -> Result<_, Box<dyn std::error::Error>> {
            let [plain, badged] = super::icons().ok_or("MailCraft icon couldn't be read")?;
            let plain = tray_icon::Icon::from_rgba(plain.rgba, plain.width, plain.height)?;
            let badged = tray_icon::Icon::from_rgba(badged.rgba, badged.width, badged.height)?;
            let menu = Menu::new();
            menu.append_items(&[&show, &sync, &PredefinedMenuItem::separator(), &quit])?;
            let icon = TrayIconBuilder::new()
                .with_icon(plain.clone())
                .with_tooltip(TOOLTIP)
                .with_menu(Box::new(menu))
                .with_menu_on_left_click(cfg!(target_os = "macos"))
                .build()?;
            Ok((icon, [plain, badged]))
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
        Self { icon, show, sync, quit, lang: i18n::current(), icons, badged: false }
    }

    pub fn poll(&mut self, badged: bool) {
        if self.badged != badged
            && let (Some(icon), Some([plain, unread])) = (&self.icon, &self.icons)
        {
            match icon.set_icon(Some(if badged { unread } else { plain }.clone())) {
                Ok(()) => self.badged = badged,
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
        return self.icon.as_ref().is_some_and(|icon| icon.rect().is_some() || icon.set_tooltip(Some(TOOLTIP)).is_ok());
        #[cfg(not(target_os = "windows"))]
        return self.icon.is_some();
    }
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
