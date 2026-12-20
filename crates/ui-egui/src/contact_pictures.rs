// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! Contacts' own pictures: the photo a contact's card or file carried
//! ([`mailcraft_model::ContactPicture`]), in place of their initials, in People (the list and the
//! card), on the contact form, and beside their mail, over the message being read and in the
//! message list (where that shows pictures, [`crate::sender_images`]).
//!
//! Nothing is asked of anybody: the picture is in the mailbox. Its bytes still came from outside
//! (a card, a file), so they are decoded within the same caps as a message's pictures, as raster
//! pictures only ([`images::decode_raster`]: a contact's picture is a PNG, JPEG or GIF, never a
//! drawing to be read on the window's thread), one picture a frame, once, and kept as a small texture for as long as the
//! contact's picture stays the same; one that isn't a picture within the caps keeps the initials.
//!
//! Beside mail it is shown for whoever the mail is from or to that is one of the contacts, but
//! never for mail in Junk E-mail (or a folder under it), where a forged `From:` is most at home.
//! Beside mail from them, by default only when the server that took the mail in vouches for its
//! sender (DMARC, [`crate::reading::remote::vouched`], as for a sender's picture from the web):
//! anybody can write a `From:`, and a forgery should not wear the real person's face. The owner
//! may turn that check off (`ui.contactPicturesConfirmed`), and the picture is then shown as
//! Outlook shows it, whatever the server said of the sender. Whoever the mail went to is the
//! owner's own word, and needs no server's. Nothing is fetched for it, so it tells nobody anything. A sender's picture from the web keeps its own,
//! stricter rules ([`crate::sender_images`]).

use std::collections::HashMap;
use std::sync::{Arc, Weak};

use mailcraft_model::{Address, Contact, Id, Message};

use crate::MailApp;
use crate::reading::images;

/// Most contacts' pictures kept as textures; those on screen are never let go of for another.
const MAX_KEPT: usize = 200;
/// Longest side a picture is kept at, in pixels: the card's 80-point avatar on a screen of twice
/// the density. (At most 100 KB a texture.)
const SIDE: u32 = 160;
/// Longest side of a picture decoded, in pixels: it is decoded whole on the window's thread.
const MAX_SIDE: u32 = 2048;
/// Longest address looked up: a longer one (a contact's from a file can be long) is nobody's.
const MAX_ADDRESS: usize = 320;

/// One contact's picture, as far as it has come.
enum Look {
    Ready(egui::TextureHandle),
    /// Its bytes are no picture within the caps: the initials stay.
    Broken,
}

/// Contacts' pictures, as textures, and which contact each address is.
#[derive(Default)]
pub struct ContactPictures {
    /// The frame the index was last brought up to date in.
    at: Option<u64>,
    /// The contacts it was made from, compared by their place in memory. Weak: another mailbox
    /// (File › New, File › Open) lets go of the old one's contacts and their pictures at once,
    /// though nothing asks for a picture again. (A weak one keeps its place in memory taken, so
    /// another contact can't come to the same place and pass for it.)
    contacts: Vec<(Id, Weak<Contact>)>,
    /// The contact with a picture that each address (in lower case) is: the first by id.
    by_address: HashMap<String, Id>,
    /// By contact, with the bytes the texture was made from (weak, as `contacts`) and the frame it
    /// was last on screen in.
    looks: HashMap<Id, (Weak<Vec<u8>>, Look, u64)>,
    /// The frame a picture was last decoded in.
    decoded: Option<u64>,
}

impl ContactPictures {
    /// Let go of the textures (the window is out of sight): they are made again when shown.
    pub(crate) fn let_go_of_pictures(&mut self) {
        self.looks.clear();
        self.decoded = None;
    }
}

/// Bring the index of addresses up to date with the mailbox, once a frame: made again only when
/// its contacts changed (each is compared by its place in memory, which a change moves).
fn update(app: &mut MailApp, ctx: &egui::Context) {
    let session = &app.session;
    let at = images::frame(ctx);
    let state = &mut app.contact_pictures;
    if state.at == Some(at) {
        return;
    }
    state.at = Some(at);
    let contacts = &session.mailbox.contacts;
    let same = state.contacts.len() == contacts.len()
        && state.contacts.iter().zip(contacts).all(|((was, kept), (id, now))| was == id && std::ptr::eq(kept.as_ptr(), Arc::as_ptr(now)));
    if same {
        return;
    }
    state.contacts = contacts.iter().map(|(id, c)| (*id, Arc::downgrade(c))).collect();
    state.by_address.clear();
    for c in contacts.values().filter(|c| c.picture.is_some()) {
        for email in &c.emails {
            if let Some(key) = key(&email.value) {
                state.by_address.entry(key).or_insert(c.id);
            }
        }
    }
    // A picture whose contact is gone, or changed, is made again when it is next shown.
    let pictures: HashMap<Id, &Arc<Vec<u8>>> = contacts.values().filter_map(|c| Some((c.id, &c.picture.as_ref()?.data))).collect();
    state.looks.retain(|id, (data, _, _)| pictures.get(id).is_some_and(|now| std::ptr::eq(data.as_ptr(), Arc::as_ptr(now))));
}

/// An address in lower case, as the index keeps it; none for one too long to be anybody's.
fn key(email: &str) -> Option<String> {
    let email = email.trim();
    (!email.is_empty() && email.len() <= MAX_ADDRESS).then(|| email.to_lowercase())
}

/// The picture of the contact `id`, decoded the first time it is shown (one a frame: another
/// waits for the next), `None` while it has none, or none that can be shown.
pub fn of_contact(app: &mut MailApp, ctx: &egui::Context, id: Id) -> Option<egui::TextureHandle> {
    update(app, ctx);
    let data = app.session.mailbox.contact(id)?.picture.as_ref()?.data.clone();
    let frame = images::frame(ctx);
    let state = &mut app.contact_pictures;
    if let Some((kept, look, used)) = state.looks.get_mut(&id)
        && std::ptr::eq(kept.as_ptr(), Arc::as_ptr(&data))
    {
        *used = frame;
        return match look {
            Look::Ready(texture) => Some(texture.clone()),
            Look::Broken => None,
        };
    }
    if state.decoded == Some(frame) {
        ctx.request_repaint();
        return None;
    }
    state.decoded = Some(frame);
    trim(&mut state.looks, frame);
    let fits = images::probe_raster(&data).is_some_and(|[w, h]| w.max(h) <= MAX_SIDE);
    let look = match fits.then(|| images::decode_raster(&data, SIDE, SIDE)).flatten() {
        Some(image) => Look::Ready(ctx.load_texture(format!("mailcraft-contact-picture-{id}"), image, egui::TextureOptions::LINEAR)),
        None => Look::Broken,
    };
    let texture = match &look {
        Look::Ready(texture) => Some(texture.clone()),
        Look::Broken => None,
    };
    state.looks.insert(id, (Arc::downgrade(&data), look, frame));
    texture
}

/// Forget the pictures shown longest ago while there are too many; never one on screen now.
fn trim(looks: &mut HashMap<Id, (Weak<Vec<u8>>, Look, u64)>, frame: u64) {
    while looks.len() >= MAX_KEPT {
        let oldest = looks.iter().filter(|(_, (_, _, used))| *used < frame).min_by_key(|(_, (_, _, used))| *used).map(|(id, _)| *id);
        match oldest {
            Some(id) => drop(looks.remove(&id)),
            None => return,
        }
    }
}

/// The contact with a picture that `address` is, when there is one.
pub fn contact_of(app: &mut MailApp, ctx: &egui::Context, address: &str) -> Option<Id> {
    update(app, ctx);
    let key = key(address)?;
    app.contact_pictures.by_address.get(&key).copied()
}

/// Whom an avatar beside mail stands for: whoever it says sent it, or whoever it went to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Role {
    /// The sender: a stranger's word, until the server vouches for it.
    Sender,
    /// Whoever mail went to (the owner's own mail): the owner's word.
    Recipient,
}

/// The picture of the contact `who` is, beside the mail `m`, as its `role`: never in Junk E-mail,
/// and as its sender, while the owner asks for it (`ui.contactPicturesConfirmed`, on by default),
/// only when the server vouches for them. (By the role the row gives, not by the address: the
/// owner's mail to themselves shows a recipient whose address is the sender's too.)
pub fn on_mail(app: &mut MailApp, ctx: &egui::Context, m: &Message, who: &Address, role: Role) -> Option<egui::TextureHandle> {
    let id = contact_of(app, ctx, &who.email)?;
    if app.session.mailbox.in_junk(m.folder) {
        return None;
    }
    if role == Role::Sender && app.ui.contact_pictures_confirmed && !crate::reading::remote::vouched(app.session.mailbox.account(m.account), m) {
        return None;
    }
    of_contact(app, ctx, id)
}

/// The row of File › Options.
pub fn options(app: &mut MailApp, ui: &mut egui::Ui, t: &crate::theme::Tokens) {
    let mut on = app.ui.contact_pictures_confirmed;
    if ui.checkbox(&mut on, tl!("Show a contact's picture beside their mail only when your mail server confirms it is from them")).changed() {
        let _ = app.run("ui.contactPicturesConfirmed", serde_json::json!({"value": on}));
    }
    let said = tl!(
        "Anybody can write a contact's address as the sender of a message. Off, their picture is shown beside any mail from their address. Never for Junk E-mail."
    );
    ui.label(egui::RichText::new(said).color(t.text_dim));
}

/// `ui.contactPicturesConfirmed`: a `value` that isn't true or false is refused, and the setting
/// stays as it was.
pub(crate) fn ui_command(app: &mut MailApp, id: &str, p: &serde_json::Value) -> Option<Result<serde_json::Value, String>> {
    (id == "ui.contactPicturesConfirmed").then(|| crate::flip(&mut app.ui.contact_pictures_confirmed, p))
}

/// A picture, round, in place of the initials avatar of `radius` at `center`: on the avatars'
/// backdrop, so that one with see-through parts stays readable in the dark, and cut to the
/// circle the initials have. A picture that isn't square is cropped to its middle, not squeezed.
pub fn paint(ui: &egui::Ui, center: egui::Pos2, radius: f32, texture: &egui::TextureHandle) {
    ui.painter().circle_filled(center, radius, crate::theme::Tokens::get(ui.ctx()).avatar_backdrop);
    let [w, h] = texture.size().map(|n| n.max(1) as f32);
    let side = w.min(h);
    let uv = egui::Rect::from_center_size(egui::pos2(0.5, 0.5), egui::vec2(side / w, side / h));
    egui::Image::from_texture(egui::load::SizedTexture::from_handle(texture))
        .uv(uv)
        .corner_radius(radius)
        .paint_at(ui, egui::Rect::from_center_size(center, egui::vec2(radius * 2.0, radius * 2.0)));
}

#[cfg(test)]
#[path = "contact_pictures_tests.rs"]
mod tests;
