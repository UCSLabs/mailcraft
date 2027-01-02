// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0

use egui::{AsIdSalt, Context, Id, IdMap, Rect, Ui, emath::easing};

#[derive(Clone, Default)]
struct VisibleAnimations(IdMap<Track>);

fn cache_id() -> Id {
    Id::unique("message_row_animations")
}

#[derive(Clone)]
struct Track {
    from: f32,
    to: f32,
    started: f64,
    /// Where it was painted last: a change sets out from there, never from where the one before
    /// would have come to by now.
    painted: f32,
    visible: bool,
}

/// Discard rows absent from the main window's pass. Auxiliary windows can repaint independently.
pub(crate) fn release_unseen(ctx: &Context) {
    ctx.data_mut(|data| {
        let id = cache_id();
        if let Some(mut animations) = data.remove_temp::<VisibleAnimations>(id) {
            animations.0.retain(|_, track| std::mem::take(&mut track.visible));
            if !animations.0.is_empty() {
                data.insert_temp(id, animations);
            }
        }
    });
}

pub(super) struct RowMotion {
    ctx: Context,
    row: Option<Id>,
}

impl RowMotion {
    pub(super) fn new(ui: &Ui, rect: Rect, scope: crate::swipe::Scope, key: (u64, u16)) -> Self {
        let row = (ui.style().animation_time > 0.0 && ui.is_rect_visible(rect)).then(|| scope.list.with((scope.opening, scope.folder, key)));
        Self { ctx: ui.ctx().clone(), row }
    }

    pub(super) fn toward(&self, key: &str, on: bool, seconds: f32) -> f32 {
        self.animate(key, f32::from(on), seconds, easing::cubic_out)
    }

    pub(super) fn value(&self, key: impl AsIdSalt, target: f32, seconds: f32) -> f32 {
        self.animate(key, target, seconds, easing::linear)
    }

    fn animate(&self, key: impl AsIdSalt, target: f32, seconds: f32, ease: fn(f32) -> f32) -> f32 {
        let Some(row) = self.row else { return target };
        let (now, dt) = self.ctx.input(|input| (input.time, input.predicted_dt));
        let (value, moving) = self.ctx.data_mut(|data| {
            let tracks = &mut data.get_temp_mut_or_default::<VisibleAnimations>(cache_id()).0;
            let track =
                tracks.entry(row.with(key)).or_insert(Track { from: target, to: target, started: f64::NEG_INFINITY, painted: target, visible: true });
            track.visible = true;
            let progress = |start| crate::motion::progress(start, now, seconds, dt);
            if track.to != target {
                track.from = track.painted;
                track.to = target;
                track.started = now;
            }
            let t = progress(track.started);
            track.painted = egui::lerp(track.from..=track.to, ease(t));
            (track.painted, t < 1.0 && track.from != track.to)
        });
        if moving {
            self.ctx.request_repaint();
        }
        value
    }
}

#[cfg(test)]
pub(super) fn cache_size(ctx: &Context) -> usize {
    ctx.data(|data| data.get_temp::<VisibleAnimations>(cache_id()).map_or(0, |animations| animations.0.len()))
}
