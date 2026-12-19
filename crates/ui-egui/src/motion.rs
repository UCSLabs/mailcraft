// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! Animations (#1183): File › Options › General › Animations plays them, stops them, or follows
//! the system's setting (Windows' Animation effects, read by the desktop app through
//! [`crate::Services::animations_enabled`]; where the system says nothing, they play;
//! while drawing in software, "system" stops them too). Off, egui's own
//! animations (menus, collapsing sections, hover fades) take no time, scrolling to a place jumps there, and the search bar over the list appears at once. A spinner that says something is
//! still going on keeps turning: it is news, not decoration.
//!
//! The window's own animations (buttons fading under the pointer and giving when pressed, markers
//! gliding to what was chosen, a pane's content coming in when it changes) are built from the
//! helpers at the end of this file, which follow the same choice.

/// How often the system's setting is asked again while the window runs, in seconds.
const RECHECK: f64 = 5.0;

/// The owner's choice, kept in `ui.json` by its code; anything else read there is the default.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Motion {
    /// As the system says (the default).
    #[default]
    System,
    On,
    Off,
}

impl Motion {
    pub const ALL: [Motion; 3] = [Motion::System, Motion::On, Motion::Off];

    /// The value `ui.animations` takes and gives.
    pub fn code(self) -> &'static str {
        match self {
            Motion::System => "system",
            Motion::On => "on",
            Motion::Off => "off",
        }
    }

    pub fn from_code(code: &str) -> Option<Motion> {
        Motion::ALL.into_iter().find(|m| m.code() == code.trim())
    }

    /// Its name in Options (English; the caller translates it).
    pub fn label(self) -> &'static str {
        match self {
            Motion::System => "Use system setting",
            Motion::On => "Always play",
            Motion::Off => "Never play",
        }
    }

    /// Whether animations play, with `system` the system's answer (`None`: it has none).
    pub fn plays(self, system: Option<bool>) -> bool {
        match self {
            Motion::System => system.unwrap_or(true),
            Motion::On => true,
            Motion::Off => false,
        }
    }
}

impl<'de> serde::Deserialize<'de> for Motion {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let v = <serde_json::Value as serde::Deserialize>::deserialize(d)?;
        Ok(v.as_str().and_then(Motion::from_code).unwrap_or_default())
    }
}

impl serde::Serialize for Motion {
    fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(self.code())
    }
}

/// The system's answer as last asked, and what egui was last told.
#[derive(Default)]
pub struct Tracker {
    /// When the system was last asked (egui's clock), and what it said.
    asked: Option<(f64, Option<bool>)>,
    /// Whether animations play, as last installed in egui's styles.
    pub(crate) applied: Option<bool>,
    /// What the styles had before animations were stopped, given back when they play again.
    kept: Option<(f32, egui::style::ScrollAnimation)>,
}

impl Tracker {
    /// Whether animations play now, with `choice` the owner's: the system is asked (every few
    /// seconds at most) only while the choice is to follow it.
    pub fn plays(&mut self, choice: Motion, now: f64, ask: Option<&dyn Fn() -> bool>) -> bool {
        let system = if choice == Motion::System { self.system(now, ask) } else { None };
        choice.plays(system)
    }

    /// Tells egui's styles whether animations play, when that changed. While they play, the styles
    /// are left as they are: stopping them keeps what they had, and playing again gives it back.
    pub fn apply(&mut self, ctx: &egui::Context, plays: bool) {
        if self.applied == Some(plays) {
            return;
        }
        self.applied = Some(plays);
        let set = |time: f32, scroll: egui::style::ScrollAnimation| {
            ctx.all_styles_mut(|s| {
                s.animation_time = time;
                s.scroll_animation = scroll;
            });
        };
        if plays {
            if let Some((time, scroll)) = self.kept.take() {
                set(time, scroll);
            }
        } else {
            if self.kept.is_none() {
                let style = ctx.global_style();
                self.kept = Some((style.animation_time, style.scroll_animation));
            }
            set(0.0, egui::style::ScrollAnimation::none());
        }
    }

    /// The system's answer, asked again every few seconds at most.
    pub fn system(&mut self, now: f64, ask: Option<&dyn Fn() -> bool>) -> Option<bool> {
        let ask = ask?;
        match self.asked {
            Some((at, answer)) if now >= at && now - at < RECHECK => answer,
            _ => {
                let answer = Some(ask());
                self.asked = Some((now, answer));
                answer
            }
        }
    }
}

/// How long a fade of `seconds` takes in `ui` now: none when animations are off.
pub fn fade(ui: &egui::Ui, seconds: f32) -> f32 {
    if ui.style().animation_time > 0.0 { seconds } else { 0.0 }
}

// The window's own small animations. Each is short, so the window answers at once and the change
// only shows how it happened; each settles within a quarter of a second and asks for no frames
// after that; and with animations off each is where it ends at once. None of them moves what can
// be clicked: they change colours, opacity and what is painted, never the layout. And each is a
// change that is seen happening: what wasn't drawn in the last pass (a dialog closed, a module
// behind File, a row out of view, the hover of a button that was greyed) is where it ends when it
// is drawn again, as the first time.

/// How long the pointer's coming and going over a button takes to show, in seconds.
pub const HOVER: f32 = 0.10;
/// How long a press takes to show.
pub const PRESS: f32 = 0.06;
/// How long a marker (the chosen tab's underline, a selection) takes to glide to its new place.
pub const GLIDE: f32 = 0.18;
/// How long what a pane shows takes to come in when it changes.
pub const APPEAR: f32 = 0.18;
/// How far a pane's content starts below its place, in points, as it comes in.
pub const RISE: f32 = 6.0;

/// 0 → 1, eased, as `on` turns true; back to 0 as it turns false. Turned round on its way (the
/// pointer leaves a button before its fade is over), it goes back from where it was painted, never
/// from where the same point on the other way's curve would be. Jumps when animations are off.
/// The first time `id` is seen, and after a pass without it, it is where `on` says.
pub fn toward(ui: &egui::Ui, id: egui::Id, on: bool, seconds: f32) -> f32 {
    glide(ui, id.with("motion.toward"), if on { 1.0 } else { 0.0 }, seconds)
}

/// [`toward`] where there is a context and no `Ui` yet, `seconds` already what [`fade`] makes of
/// them (none when animations are off).
pub(crate) fn toward_in(ctx: &egui::Context, id: egui::Id, on: bool, seconds: f32) -> f32 {
    glide_in(ctx, id.with("motion.toward").with("motion.glide"), if on { 1.0 } else { 0.0 }, seconds)
}

/// [`toward`] for one of many things that come and go as a view changes, such as the pieces of
/// events in a calendar that pages from week to week: its fade is kept under `scope`, with those of
/// the others drawn in the same pass, and let go of once a pass draws it no more. Off, it is where
/// it ends, and nothing is kept.
pub fn toward_drawn(ui: &egui::Ui, scope: egui::Id, id: egui::Id, on: bool, seconds: f32) -> f32 {
    let target = if on { 1.0 } else { 0.0 };
    let seconds = fade(ui, seconds);
    let ctx = ui.ctx();
    let scope = scope.with("motion.drawn");
    if seconds <= 0.0 {
        ctx.data_mut(|d| d.remove::<Drawn>(scope));
        return target;
    }
    let (now, dt) = ctx.input(|i| (i.time, i.predicted_dt));
    let pass = ctx.cumulative_pass_nr();
    let (value, moving) = ctx.data_mut(|d| {
        let kept = d.get_temp_mut_or_default::<Drawn>(scope);
        if kept.pass != pass {
            // A new pass: what the one before drew can be taken up; anything older is gone.
            let drawn = std::mem::take(&mut kept.now);
            kept.last = if kept.pass.checked_add(1) == Some(pass) { drawn } else { egui::IdMap::default() };
            kept.pass = pass;
        }
        let mut track = kept.now.get(&id).or_else(|| kept.last.get(&id)).copied().unwrap_or(Track::at_rest(target, pass));
        let shown = track.step(target, pass, now, seconds, dt);
        kept.now.insert(id, track);
        shown
    });
    if moving {
        ctx.request_repaint();
    }
    value
}

/// What [`toward_drawn`] keeps under a scope: the fades of the pass `pass`, and of the one before.
#[derive(Clone, Default)]
struct Drawn {
    pass: u64,
    now: egui::IdMap<Track>,
    last: egui::IdMap<Track>,
}

/// How far the pointer is over `resp` (0 → 1), fading in and out.
pub fn hovered(ui: &egui::Ui, resp: &egui::Response) -> f32 {
    toward(ui, resp.id.with("motion.hover"), resp.hovered(), HOVER)
}

/// How far `resp` is pressed (0 → 1).
pub fn pressed(ui: &egui::Ui, resp: &egui::Response) -> f32 {
    toward(ui, resp.id.with("motion.press"), resp.is_pointer_button_down_on(), PRESS)
}

/// `a` mixed toward `b` by `t` (0: `a`, 1: `b`). Colours are premultiplied, so mixing from
/// [`egui::Color32::TRANSPARENT`] is `b` at opacity `t`.
pub fn mix(a: egui::Color32, b: egui::Color32, t: f32) -> egui::Color32 {
    let t = if t.is_finite() { t.clamp(0.0, 1.0) } else { 1.0 };
    a.lerp_to_gamma(b, t)
}

/// A button's fill as the pointer comes, goes and presses it: `rest` (often
/// [`egui::Color32::TRANSPARENT`]), `hover` under the pointer, `pressed` while held down.
pub fn fill(ui: &egui::Ui, resp: &egui::Response, rest: egui::Color32, hover: egui::Color32, pressed: egui::Color32) -> egui::Color32 {
    mix(mix(rest, hover, hovered(ui, resp)), pressed, self::pressed(ui, resp))
}

/// `r` drawn a little smaller while pressed (`pressed` 0 → 1), about its centre: the button gives
/// under the pointer. Only what is painted changes; what can be clicked stays `r`.
pub fn pushed(r: egui::Rect, pressed: f32) -> egui::Rect {
    let p = if pressed.is_finite() { pressed.clamp(0.0, 1.0) } else { 0.0 };
    // (At most a point and a half each way, less on small buttons.)
    let by = (r.size().min_elem() * 0.04).clamp(0.0, 1.5) * p;
    r.shrink(by)
}

/// Where a glide is going, from where and since when; where it was painted last, and in which pass.
#[derive(Clone, Copy, Debug)]
struct Track {
    from: f32,
    to: f32,
    at: f64,
    painted: f32,
    pass: u64,
}

impl Track {
    /// Still at `target`.
    fn at_rest(target: f32, pass: u64) -> Track {
        Track { from: target, to: target, at: f64::NEG_INFINITY, painted: target, pass }
    }

    /// Where it is painted in `pass`, at `now`, on its way to `target`, eased, and whether it is
    /// still on its way. When `target` is somewhere else than before, it sets out from where it
    /// was painted last: what the eye saw, not where it would have come to by now. Not painted
    /// in the last pass, it is at `target`.
    fn step(&mut self, target: f32, pass: u64, now: f64, seconds: f32, dt: f32) -> (f32, bool) {
        if unseen(self.pass, pass) {
            *self = Track::at_rest(target, pass);
        } else if (self.to - target).abs() > 0.01 {
            *self = Track { from: if self.painted.is_finite() { self.painted } else { target }, to: target, at: now, ..*self };
        }
        self.pass = pass;
        let t = progress(self.at, now, seconds, dt);
        self.painted = if t >= 1.0 { self.to } else { self.from + (self.to - self.from) * egui::emath::easing::cubic_out(t) };
        (self.painted, t < 1.0)
    }
}

/// Whether what was last drawn in the pass `last` was out of sight in the one before `pass`.
fn unseen(last: u64, pass: u64) -> bool {
    last.saturating_add(1) < pass
}

/// How far (0 → 1, linear) a change made at `at` has come by `now`, taking `seconds`. A frame
/// is counted half ahead, as egui's own animations do, so the first frame already moves.
pub(crate) fn progress(at: f64, now: f64, seconds: f32, dt: f32) -> f32 {
    if seconds <= 0.0 || !seconds.is_finite() || now < at {
        return 1.0;
    }
    let dt = if dt.is_finite() { dt.clamp(0.0, 1.0) } else { 0.0 };
    let gone = (now - at) as f32 + dt * 0.5;
    if gone.is_finite() { (gone / seconds).clamp(0.0, 1.0) } else { 1.0 }
}

/// A value (a marker's place or width) that glides, eased, to `target` whenever that changes;
/// the first time `id` is seen, and after a pass without it, it is at `target` already. Jumps when
/// animations are off.
pub fn glide(ui: &egui::Ui, id: egui::Id, target: f32, seconds: f32) -> f32 {
    glide_in(ui.ctx(), id.with("motion.glide"), target, fade(ui, seconds))
}

/// [`glide`] under `id` as it is, `seconds` already what [`fade`] makes of them.
fn glide_in(ctx: &egui::Context, id: egui::Id, target: f32, seconds: f32) -> f32 {
    if !target.is_finite() {
        return target;
    }
    if seconds <= 0.0 {
        // (Off, it is where it ends, moved or not, and keeps nothing, so that it stays there when
        // animations are turned on just after: a glide they stopped halfway isn't taken up again.)
        ctx.data_mut(|d| d.remove::<Track>(id));
        return target;
    }
    let (now, dt) = ctx.input(|i| (i.time, i.predicted_dt));
    let pass = ctx.cumulative_pass_nr();
    let (value, moving) = ctx.data_mut(|d| d.get_temp_mut_or_insert_with(id, || Track::at_rest(target, pass)).step(target, pass, now, seconds, dt));
    if moving {
        ctx.request_repaint();
    }
    value
}

/// A rectangle (a selection's highlight, a tab's underline) that glides to `target` whenever it
/// changes, as [`glide`] does each of its edges.
pub fn glide_rect(ui: &egui::Ui, id: egui::Id, target: egui::Rect, seconds: f32) -> egui::Rect {
    egui::Rect::from_min_max(
        egui::pos2(glide(ui, id.with(0), target.min.x, seconds), glide(ui, id.with(1), target.min.y, seconds)),
        egui::pos2(glide(ui, id.with(2), target.max.x, seconds), glide(ui, id.with(3), target.max.y, seconds)),
    )
}

/// What [`appear`] keeps: what was shown, since when, and in which pass it was last drawn.
#[derive(Clone, Copy, Debug)]
struct Shown {
    key: u64,
    at: f64,
    pass: u64,
}

/// How far (0 → 1, eased) what `id` shows has come in since `key` (what it shows: a message's id,
/// the module) last changed. The first time `id` is seen, and after a pass without it, it is in
/// already: a window that opens doesn't fade in what it shows, only a change does. 1 at once when
/// animations are off.
pub fn appear(ui: &egui::Ui, id: egui::Id, key: impl std::hash::Hash + std::fmt::Debug, seconds: f32) -> f32 {
    let key = egui::Id::unique(key).value();
    let seconds = fade(ui, seconds);
    let ctx = ui.ctx();
    let (now, dt) = ctx.input(|i| (i.time, i.predicted_dt));
    let pass = ctx.cumulative_pass_nr();
    let id = id.with("motion.appear");
    let shown = ctx.data_mut(|d| {
        let there = Shown { key, at: f64::NEG_INFINITY, pass };
        let shown = d.get_temp_mut_or_insert_with(id, || there);
        // (Off, what it shows is in at once, changed or not, and stays in when animations are
        // turned on just after: a change they stopped halfway isn't taken up again.)
        if seconds <= 0.0 || unseen(shown.pass, pass) {
            *shown = there;
        } else if shown.key != key {
            *shown = Shown { key, at: now, pass };
        }
        shown.pass = pass;
        *shown
    });
    let t = progress(shown.at, now, seconds, dt);
    if t >= 1.0 {
        return 1.0;
    }
    ctx.request_repaint();
    egui::emath::easing::cubic_out(t)
}

/// Fades in what `ui` goes on to show when `key` changes (see [`appear`]), from a quarter of its
/// opacity: the module that comes in front, the message the reading pane shows. Only opacity
/// changes, so everything can be clicked where it is from the first frame.
pub fn fade_in(ui: &mut egui::Ui, id: egui::Id, key: impl std::hash::Hash + std::fmt::Debug) {
    let shown = appear(ui, id, key, APPEAR);
    if shown < 1.0 {
        ui.multiply_opacity(0.25 + 0.75 * shown);
    }
}

/// How far below its place (in points) something coming in with `shown` (from [`appear`] or
/// [`toward`]) is painted: [`RISE`] at the start, nothing once it is in. For what is painted by
/// hand (a bar's text, a marker), or moved by [`shift`]; never for what is laid out.
pub fn rise(shown: f32) -> f32 {
    let s = if shown.is_finite() { shown.clamp(0.0, 1.0) } else { 1.0 };
    RISE * (1.0 - s)
}

/// How long a page that opens over the window (File) takes to come in, and the window to come
/// back when it closes.
pub const OPEN: f32 = 0.22;

/// Where the next thing painted in `ui`'s layer goes: what is painted from here on can be moved
/// with [`shift`].
pub fn mark(ui: &egui::Ui) -> egui::layers::ShapeIdx {
    ui.ctx().graphics_mut(|g| g.entry(ui.layer_id()).next_idx())
}

/// Moves what was painted in `ui`'s layer since `from` (from [`mark`]) by `by`: only where it is
/// painted, so what can be clicked stays where it was laid out. For something coming in that
/// slides into its place within a fifth of a second; nothing at all when `by` is next to nothing.
pub fn shift(ui: &egui::Ui, from: egui::layers::ShapeIdx, by: egui::Vec2) {
    if !by.is_finite() || by.length_sq() < 0.0001 {
        return;
    }
    ui.ctx().graphics_mut(|g| {
        let list = g.entry(ui.layer_id());
        let end = list.next_idx();
        // (Only a range that is there: one marked in another layer or pass is left alone.)
        if from.0 <= end.0 {
            list.transform_range(from, end, egui::emath::TSTransform::from_translation(by));
        }
    });
}

/// Shows what `add` lays out in `ui`, coming in when `key` changes (see [`appear`]): fading in from
/// a quarter of its opacity as it rises [`RISE`] points into its place (only what is painted
/// moves). The message being written that takes the reading pane's place, say.
pub fn rise_in<R>(ui: &mut egui::Ui, id: egui::Id, key: impl std::hash::Hash + std::fmt::Debug, add: impl FnOnce(&mut egui::Ui) -> R) -> R {
    let shown = appear(ui, id, key, APPEAR);
    let opacity = ui.opacity();
    if shown < 1.0 {
        ui.multiply_opacity(0.25 + 0.75 * shown);
    }
    let from = mark(ui);
    let out = add(ui);
    shift(ui, from, egui::vec2(0.0, rise(shown)));
    ui.set_opacity(opacity);
    out
}
