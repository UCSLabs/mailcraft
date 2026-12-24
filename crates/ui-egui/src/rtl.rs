// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! Right-to-left layout (#1683). One place that mirrors a row (icon, text, controls) when the
//! window's language reads from the right; left-to-right layout is egui's own, unchanged.
//! Every right-to-left check in this crate asks [`is_rtl`], never a language code.

use egui::{Align, InnerResponse, Layout, Ui, Widget};

/// Whether the window's language is written from right to left.
pub fn is_rtl() -> bool {
    crate::i18n::current().is_rtl()
}

/// The layout of a row's cells: left to right, or right to left, tops aligned.
pub fn row_layout() -> Layout {
    if is_rtl() { Layout::right_to_left(Align::Min) } else { Layout::left_to_right(Align::Min) }
}

/// The layout of a column's lines: starting at the left, or at the right edge.
pub fn column_layout() -> Layout {
    if is_rtl() { Layout::top_down(Align::Max) } else { Layout::top_down(Align::Min) }
}

/// A row whose first cell is at the reading edge (right in Hebrew, left otherwise), like
/// `ui.horizontal_top`.
pub fn row<R>(ui: &mut Ui, add: impl FnOnce(&mut Ui) -> R) -> InnerResponse<R> {
    if is_rtl() { in_row(ui, row_layout(), add) } else { ui.horizontal_top(add) }
}

/// A column whose lines start at the reading edge, like `ui.vertical`.
pub fn column<R>(ui: &mut Ui, add: impl FnOnce(&mut Ui) -> R) -> InnerResponse<R> {
    if is_rtl() { ui.with_layout(column_layout(), add) } else { ui.vertical(add) }
}

/// The layout of a row of buttons (over a finite width: egui can't lay a right-to-left one over an infinite one) that ends at the trailing edge (right; left in Hebrew), the
/// first added nearest that edge.
pub fn trailing_layout(cross: Align) -> Layout {
    if is_rtl() { Layout::left_to_right(cross) } else { Layout::right_to_left(cross) }
}

/// The layout of cells from the leading edge (left; right in Hebrew), the first added nearest it.
pub fn leading_layout(cross: Align) -> Layout {
    if is_rtl() { Layout::right_to_left(cross) } else { Layout::left_to_right(cross) }
}

/// Lays out `add` with its lines starting at the reading edge: the right edge in Hebrew, and
/// nothing changes in English.
pub fn body<R>(ui: &mut Ui, add: impl FnOnce(&mut Ui) -> R) -> R {
    if is_rtl() { ui.with_layout(column_layout(), add).inner } else { add(ui) }
}

/// A line of cells centred on its middle, first cell at the reading edge, like `ui.horizontal`.
pub fn line<R>(ui: &mut Ui, add: impl FnOnce(&mut Ui) -> R) -> InnerResponse<R> {
    if is_rtl() { in_row(ui, Layout::right_to_left(Align::Center), add) } else { ui.horizontal(add) }
}

/// `ui.horizontal_centered` mirrored: a row over the whole height left, its cells centred.
pub fn centered<R>(ui: &mut Ui, add: impl FnOnce(&mut Ui) -> R) -> InnerResponse<R> {
    if is_rtl() {
        ui.allocate_ui_with_layout(finite(ui.available_size()), Layout::right_to_left(Align::Center), add)
    } else {
        ui.horizontal_centered(add)
    }
}

/// A line that wraps, like `ui.horizontal_wrapped`.
pub fn line_wrapped<R>(ui: &mut Ui, add: impl FnOnce(&mut Ui) -> R) -> InnerResponse<R> {
    if is_rtl() { in_row(ui, Layout::right_to_left(Align::Center).with_main_wrap(true), add) } else { ui.horizontal_wrapped(add) }
}

/// `add` in `layout` over the width left and one line's height, growing with what is in it: what
/// `ui.horizontal` does, so a centred row doesn't take (and centre in) all the height that is left.
fn in_row<R>(ui: &mut Ui, layout: Layout, add: impl FnOnce(&mut Ui) -> R) -> InnerResponse<R> {
    let wide = finite(ui.available_size_before_wrap()).x;
    ui.allocate_ui_with_layout(egui::vec2(wide, ui.spacing().interact_size.y), layout, add)
}

/// `size` with a side that isn't a finite, non-negative number (a horizontal scroll area's width is
/// infinite) as nothing: egui panics on a NaN rectangle in a right-to-left layout, and the row grows
/// with what is in it anyway.
fn finite(size: egui::Vec2) -> egui::Vec2 {
    let side = |v: f32| if v.is_finite() { v.max(0.0) } else { 0.0 };
    egui::vec2(side(size.x), side(size.y))
}

/// The x that is `inset` in from `rect`'s reading edge: from the left, or from the right in Hebrew.
pub fn x_at(rect: egui::Rect, inset: f32) -> f32 {
    if is_rtl() { rect.max.x - inset } else { rect.min.x + inset }
}

/// The anchor for text whose reading edge is at the point given to the painter.
pub fn anchor() -> egui::Align2 {
    if is_rtl() { egui::Align2::RIGHT_CENTER } else { egui::Align2::LEFT_CENTER }
}

/// Text anchor for text painted at `rect`'s reading edge: left in English, right in Hebrew.
pub fn start_anchor(rect: egui::Rect) -> (egui::Pos2, egui::Align2) {
    if is_rtl() { (rect.right_center(), egui::Align2::RIGHT_CENTER) } else { (rect.left_center(), egui::Align2::LEFT_CENTER) }
}

/// The layout of a popup menu or context menu: full-width items whose content hugs the reading
/// edge (right in Hebrew, left otherwise).
pub fn menu_layout() -> Layout {
    if is_rtl() { Layout::top_down_justified(Align::Max) } else { Layout::top_down_justified(Align::Min) }
}

/// Lays out menu entries (`ScrollArea` bodies, custom popups) with [`menu_layout`], and does
/// nothing in left-to-right languages.
pub fn menu_body<R>(ui: &mut Ui, add: impl FnOnce(&mut Ui) -> R) -> R {
    if is_rtl() { ui.with_layout(menu_layout(), add).inner } else { add(ui) }
}

/// The anchor alignment of a popup or context menu: `BOTTOM_END` in Hebrew, `BOTTOM_START`
/// otherwise.
pub fn menu_align() -> egui::RectAlign {
    if is_rtl() { egui::RectAlign::BOTTOM_END } else { egui::RectAlign::BOTTOM_START }
}

/// A checkbox whose box sits to the right of its label in Hebrew, and egui's own
/// [`egui::Ui::checkbox`] otherwise.
pub fn checkbox<'a>(ui: &mut Ui, checked: &'a mut bool, atoms: impl egui::IntoAtoms<'a>) -> egui::Response {
    if !is_rtl() {
        return ui.checkbox(checked, atoms);
    }
    let mut atoms = atoms.into_atoms();
    let id = ui.next_auto_id();
    let egui::widget_style::CheckboxStyle { atom_layout, check_size, checkbox_frame, checkbox_size, check_stroke } =
        ui.widget_style(id, &egui::class::Classes::default());
    let min_size = egui::vec2(atom_layout.min_size.x, atom_layout.min_size.y.max(checkbox_size));
    let icon_size = egui::vec2(checkbox_size, checkbox_size.max(min_size.y));
    let rect_id = egui::IdSalt::new("rtl_checkbox_icon");
    atoms.push_right(egui::Atom::custom(rect_id, icon_size));

    let text = atoms.text().map(String::from);
    let layout = egui::WidgetAtom::new(atoms).sense(egui::Sense::click());
    let mut prepared = atom_layout.apply(layout).min_size(min_size).allocate(ui);
    if prepared.response.clicked() {
        *checked = !*checked;
        prepared.response.mark_changed();
    }
    prepared.response.widget_info(|| egui::WidgetInfo::selected(egui::Role::CheckBox, ui.is_enabled(), *checked, text.as_deref().unwrap_or("")));

    if ui.is_rect_visible(prepared.response.rect) {
        let response = prepared.paint(ui);
        if let Some(rect) = response.rect(rect_id) {
            let big_icon_rect =
                egui::Rect::from_center_size(egui::pos2(rect.right() - checkbox_size * 0.5, rect.center().y), egui::Vec2::splat(checkbox_size));
            let small_icon_rect = egui::Rect::from_center_size(big_icon_rect.center(), egui::Vec2::splat(check_size));
            ui.painter().add(egui::epaint::RectShape::new(
                big_icon_rect.expand(checkbox_frame.inner_margin.left.into()),
                checkbox_frame.corner_radius,
                checkbox_frame.fill,
                checkbox_frame.stroke,
                egui::epaint::StrokeKind::Inside,
            ));
            if *checked {
                ui.painter().add(egui::epaint::Shape::line(
                    vec![
                        egui::pos2(small_icon_rect.left(), small_icon_rect.center().y),
                        egui::pos2(small_icon_rect.center().x, small_icon_rect.bottom()),
                        egui::pos2(small_icon_rect.right(), small_icon_rect.top()),
                    ],
                    check_stroke,
                ));
            }
        }
        response.response
    } else {
        prepared.response
    }
}

/// A menu entry with a check mark (`✓`) before its label when `checked`: right of the label in
/// Hebrew, left of it otherwise. An unchecked entry keeps an invisible mark so the labels line
/// up.
pub fn check_button<'a>(label: impl Into<egui::Atom<'a>>, checked: bool) -> egui::Button<'a> {
    let mark = egui::RichText::new("✓");
    let mark = if checked { mark } else { mark.color(egui::Color32::TRANSPARENT) };
    let button = if is_rtl() { egui::Button::new((label.into(), mark)) } else { egui::Button::new((mark, label.into())) };
    button.selected(checked)
}

/// `label` with `width` of empty room before it, right of it in Hebrew: for a nesting indent or
/// a swatch painted over the room. In English the callers keep their leading spaces; in Hebrew
/// trailing spaces would end up in the accessible name, so the room is an empty atom.
pub fn label_after_room<'a>(label: impl Into<egui::Atom<'a>>, width: f32) -> egui::Atoms<'a> {
    egui::IntoAtoms::into_atoms((label.into(), egui::Atom::custom(egui::IdSalt::new("rtl_label_room"), egui::vec2(width, 0.0))))
}

/// The width of `count` spaces in the button font, for [`label_after_room`].
pub fn spaces_width(ui: &Ui, count: usize) -> f32 {
    let font = egui::TextStyle::Button.resolve(ui.style());
    ui.fonts_mut(|f| f.glyph_width(&font, ' ')) * count as f32
}

/// A popup menu anchored to `resp`: aligned to its trailing edge with RTL item layout in Hebrew,
/// and egui's own [`egui::Popup::menu`] otherwise.
pub fn popup_menu(resp: &egui::Response) -> egui::Popup<'_> {
    let popup = egui::Popup::menu(resp);
    if is_rtl() { popup.align(menu_align()).layout(menu_layout()) } else { popup }
}

/// A right-click context menu on `resp`, opening leftward from the pointer with right-aligned
/// items in Hebrew, and egui's own [`egui::Response::context_menu`] otherwise.
pub fn context_menu(resp: &egui::Response, add: impl FnOnce(&mut Ui)) -> Option<egui::InnerResponse<()>> {
    if is_rtl() { egui::Popup::context_menu(resp).align(menu_align()).layout(menu_layout()).show(add) } else { resp.context_menu(add) }
}

/// A menu button, or inside another menu a submenu button that opens on hover, mirroring the
/// arrow (`◂`) and opening direction to the left when in Hebrew, with default
/// [`egui::containers::menu::MenuConfig`].
pub fn menu_button<'a, R>(ui: &mut Ui, atoms: impl egui::IntoAtoms<'a>, add: impl FnOnce(&mut Ui) -> R) -> InnerResponse<Option<R>> {
    menu_button_inner(ui, atoms, None, add)
}

/// Like [`menu_button`], with an explicit [`egui::containers::menu::MenuConfig`], and always a
/// menu button that opens on click, also inside another menu: Font, Font Colour, Move and Rules
/// have a search field and are [`egui::containers::menu::MenuButton`]s there in English too
/// (#1493).
pub fn menu_button_config<'a, R>(
    ui: &mut Ui,
    atoms: impl egui::IntoAtoms<'a>,
    config: egui::containers::menu::MenuConfig,
    add: impl FnOnce(&mut Ui) -> R,
) -> InnerResponse<Option<R>> {
    menu_button_inner(ui, atoms, Some(config), add)
}

fn menu_button_inner<'a, R>(
    ui: &mut Ui,
    atoms: impl egui::IntoAtoms<'a>,
    config: Option<egui::containers::menu::MenuConfig>,
    add: impl FnOnce(&mut Ui) -> R,
) -> InnerResponse<Option<R>> {
    // Only a plain nested menu is a hover submenu; a configured one opens on click (#1493).
    let submenu = config.is_none() && egui::containers::menu::is_in_menu(ui);
    if !is_rtl() {
        let (response, inner) = if submenu {
            egui::containers::menu::SubMenuButton::new(atoms).ui(ui, add)
        } else {
            let mut btn = egui::containers::menu::MenuButton::new(atoms);
            if let Some(cfg) = config {
                btn = btn.config(cfg);
            }
            btn.ui(ui, add)
        };
        return InnerResponse::new(inner.map(|i| i.inner), response);
    }

    if !submenu {
        let response = egui::Button::new(atoms).ui(ui);
        let cfg = config.unwrap_or_else(|| egui::containers::menu::MenuConfig::find(ui));
        let inner = popup_menu(&response)
            .close_behavior(cfg.close_behavior)
            .style(cfg.style.clone())
            .info(egui::UiStackInfo::new(egui::UiKind::Menu).with_tag_value(egui::containers::menu::MenuConfig::MENU_CONFIG_TAG, cfg))
            .show(add);
        return InnerResponse::new(inner.map(|i| i.inner), response);
    }

    let my_id = ui.next_auto_id();
    let sub_id = egui::containers::menu::SubMenu::id_from_widget_id(my_id);
    let open = egui::containers::menu::MenuState::from_ui(ui, |state, _| state.open_item == Some(sub_id));
    let inactive = ui.style().visuals.widgets.inactive;
    if open {
        ui.style_mut().visuals.widgets.inactive = ui.style().visuals.widgets.open;
    }
    let response = egui::Button::new(atoms).left_text(rtl_submenu_arrow_atom()).ui(ui);
    ui.style_mut().visuals.widgets.inactive = inactive;

    let inner = rtl_submenu_show(ui, &response, add);
    InnerResponse::new(inner.map(|i| i.inner), response)
}

fn rtl_submenu_arrow_atom() -> egui::Atom<'static> {
    egui::AtomKind::closure(move |ui, _args| {
        let size = egui::Vec2::splat(ui.spacing().icon_width);
        egui::IntoSizedResult {
            intrinsic_size: size,
            sized: egui::SizedAtomKind::Paint {
                paint: std::sync::Arc::new(move |ui: &Ui, args: egui::AtomPaintArgs| {
                    let rect = egui::Rect::from_center_size(args.rect.center(), egui::vec2(args.rect.width() * 0.55, args.rect.height() * 0.35));
                    ui.painter().add(egui::epaint::Shape::rotated_triangle(rect, core::f32::consts::TAU / 4.0, args.fallback_text_color));
                }),
                size,
            },
        }
    })
    .into()
}

/// The right-to-left counterpart of egui 0.37's `SubMenu::show`
/// (`egui/src/containers/menu.rs`), which only opens to the right: compare the two when egui is
/// upgraded. Mirrored: the popup opens on the button's left, ArrowLeft enters the submenu and
/// ArrowRight returns from it, and ArrowLeft on an ordinary entry inside it does nothing (egui's
/// `MenuState::handle_keyboard` would take it back to the parent). As in egui, arrowing onto the
/// button opens the submenu, and arrowing on to another entry of the same menu closes it; egui
/// tracks that in the private `MenuState::arrow_focus`, so here it is worked out from the arrow
/// keys and the focus changes they cause.
fn rtl_submenu_show<R>(ui: &Ui, button_response: &egui::Response, content: impl FnOnce(&mut Ui) -> R) -> Option<InnerResponse<R>> {
    use egui::containers::menu::{MenuConfig, MenuState, SubMenu};

    let measurement_frame = egui::Frame::menu(ui.style());
    let id = SubMenu::id_from_widget_id(button_response.id);
    let (open_item, menu_id) = MenuState::from_ui(ui, |state, stack| (state.open_item, stack.unique_id));
    let menu_config = MenuConfig::find(ui);

    let menu_root_response = ui.ctx().read_response(menu_id)?;
    let hover_pos = ui.ctx().pointer_hover_pos();
    let menu_rect = menu_root_response.rect - measurement_frame.total_margin();
    let is_hovering_menu = hover_pos.is_some_and(|pos| ui.ctx().layer_id_at(pos) == Some(menu_root_response.layer_id) && menu_rect.contains(pos));

    let is_any_open = open_item.is_some();
    let mut is_open = open_item == Some(id);
    let was_open = is_open;
    let mut set_open = None;

    let button_rect = button_response.rect.expand2(ui.style().spacing.item_spacing / 2.0);
    let is_hovered = hover_pos.is_some_and(|pos| button_rect.contains(pos));

    let clicked = button_response.clicked();
    let clicked_by_pointer = button_response.clicked_by(egui::PointerButton::Primary);
    let clicked_by_keyboard_or_access = clicked && !clicked_by_pointer;
    let focused = button_response.enabled() && button_response.has_focus();
    let arrow_left = focused && ui.input_mut(|i| i.modifiers.is_none() && i.consume_key(egui::Modifiers::NONE, egui::Key::ArrowLeft));
    if arrow_left {
        ui.memory_mut(|mem| mem.move_focus(egui::FocusDirection::None));
    }
    let enter = arrow_left || (focused && clicked_by_keyboard_or_access);

    // Up/Down in this menu move focus on the next pass (`MenuState::handle_keyboard`); a button
    // that gains focus right after one opens its submenu, without taking focus into it, and an
    // open one closes when they move focus to another entry of this menu. Tab does neither.
    let pass_nr = ui.ctx().cumulative_pass_nr();
    let arrow_pass_id = menu_id.with("rtl_arrow_pass");
    let focus_in_this_menu = || {
        ui.memory(|mem| mem.focused()).is_some_and(|other| {
            ui.ctx().viewport(|vp| vp.prev_pass.widgets.get(other).or_else(|| vp.this_pass.widgets.get(other)).map(|w| w.layer_id))
                == Some(button_response.layer_id)
        })
    };
    let up_or_down = ui.input(|i| i.modifiers.is_none() && (i.key_pressed(egui::Key::ArrowUp) || i.key_pressed(egui::Key::ArrowDown)));
    if up_or_down && focus_in_this_menu() {
        ui.ctx().data_mut(|d| d.insert_temp(arrow_pass_id, pass_nr));
    }
    let arrowed = ui.ctx().data(|d| d.get_temp::<u64>(arrow_pass_id)).is_some_and(|at| at + 2 >= pass_nr);
    let focus_open = arrowed && focused && button_response.gained_focus();
    let focus_moved_away = arrowed && button_response.lost_focus() && focus_in_this_menu();

    let pointer_changed = ui.input(|i| i.pointer.delta() != egui::Vec2::ZERO || i.pointer.any_click());
    let ignore_hover_id = id.with("rtl_ignore_hover");
    let focus_first_id = id.with("rtl_focus_first");
    let child_focused_id = id.with("rtl_child_focused");
    let (ignore_hover, prev_child_focused) = ui.ctx().data_mut(|d| {
        let val = d.get_temp_mut_or_default::<bool>(ignore_hover_id);
        if enter || focus_open {
            *val = true;
        } else if !was_open || pointer_changed {
            *val = false;
        }
        let ignore = *val;
        let ff = d.get_temp_mut_or_default::<bool>(focus_first_id);
        if enter {
            *ff = true;
        } else if !was_open {
            *ff = false;
        }
        let child_focused = d.get_temp_mut_or_default::<bool>(child_focused_id);
        let prev = *child_focused;
        if !was_open {
            *child_focused = false;
        }
        (ignore, prev)
    });

    let returned_from_child_prev = was_open && !enter && !clicked && focused && prev_child_focused;
    if is_open && (returned_from_child_prev || focus_moved_away || (clicked_by_keyboard_or_access && !enter)) {
        set_open = Some(false);
        is_open = false;
        ui.ctx().data_mut(|d| {
            d.insert_temp(focus_first_id, false);
            d.insert_temp(child_focused_id, false);
        });
    }

    let should_open = button_response.enabled() && (enter || focus_open || (!was_open && clicked) || (is_hovered && !is_any_open));
    if should_open {
        set_open = Some(true);
        is_open = true;
        MenuState::from_id(ui.ctx(), menu_id, |state| {
            state.open_item = None;
        });
    }

    let gap = measurement_frame.total_margin().sum().x * 0.5 + menu_config.submenu_gap;
    let mut response = button_response.clone();
    let expand = egui::Vec2::new(0.0, measurement_frame.total_margin().sum().y * 0.5);
    response.interact_rect = response.interact_rect.expand2(expand);

    let mut returned_right = false;
    let popup_response = egui::Popup::from_response(&response)
        .id(id)
        .kind(egui::PopupKind::Menu)
        .open(is_open)
        .align(egui::RectAlign::LEFT_START)
        .layout(menu_layout())
        .gap(gap)
        .style(menu_config.style.clone())
        .close_behavior(egui::PopupCloseBehavior::IgnoreClicks)
        .info(egui::UiStackInfo::new(egui::UiKind::Menu).with_tag_value(MenuConfig::MENU_CONFIG_TAG, menu_config.clone()))
        .show(|ui| {
            if button_response.clicked() || button_response.is_pointer_button_down_on() {
                ui.ctx().move_to_top(ui.layer_id());
            }
            let focused_before = ui.memory(|mem| mem.focused());
            let inner = content(ui);
            let active = !ui.is_sizing_pass() && ui.memory(|mem| mem.allows_interaction(ui.layer_id()));
            if active {
                let entries: Vec<egui::Id> = ui.ctx().viewport(|vp| {
                    vp.this_pass.widgets.get_layer(ui.layer_id()).filter(|w| w.enabled && w.sense.is_focusable()).map(|w| w.id).collect()
                });
                let take_focus_first = ui.ctx().data_mut(|d| core::mem::take(d.get_temp_mut_or_default::<bool>(focus_first_id)));
                if take_focus_first && ui.memory(|mem| mem.focused()) == Some(button_response.id) {
                    if let Some(&first) = entries.first() {
                        ui.memory_mut(|mem| {
                            mem.move_focus(egui::FocusDirection::None);
                            mem.request_focus(first);
                        });
                        ui.request_repaint();
                    }
                } else if focused_before.is_some_and(|f| entries.contains(&f))
                    && ui.memory(|mem| mem.focused()) == focused_before
                    && !ui.ctx().text_edit_focused()
                    && ui.input_mut(|i| i.modifiers.is_none() && i.consume_key(egui::Modifiers::NONE, egui::Key::ArrowRight))
                {
                    ui.memory_mut(|mem| {
                        mem.move_focus(egui::FocusDirection::None);
                        mem.request_focus(button_response.id);
                    });
                    ui.request_repaint();
                    returned_right = true;
                }
                // Left is the "into" direction here: on an ordinary entry it does nothing, instead
                // of egui's way back to the parent (a nested submenu button has already taken it).
                let focus_in_entries = ui.memory(|mem| mem.focused()).is_some_and(|f| entries.contains(&f));
                if focus_in_entries && ui.input(|i| i.modifiers.is_none() && i.key_pressed(egui::Key::ArrowLeft)) {
                    ui.memory_mut(|mem| mem.move_focus(egui::FocusDirection::None));
                }
                let child_has_focus = !returned_right && ui.memory(|mem| mem.focused()).is_some_and(|f| entries.contains(&f));
                ui.ctx().data_mut(|d| d.insert_temp(child_focused_id, child_has_focus));
            }
            inner
        });

    if returned_right {
        set_open = Some(false);
        ui.ctx().data_mut(|d| {
            d.insert_temp(focus_first_id, false);
            d.insert_temp(child_focused_id, false);
        });
    }

    if let Some(popup_response) = &popup_response {
        let is_deepest_submenu = MenuState::is_deepest_open_sub_menu(ui.ctx(), id);
        let clicked_outside = is_deepest_submenu && popup_response.response.clicked_elsewhere() && menu_root_response.clicked_elsewhere();
        let submenu_button_clicked = button_response.clicked();
        let clicked_inside = is_deepest_submenu
            && !submenu_button_clicked
            && response.ctx.input(|i| i.pointer.any_click())
            && hover_pos.is_some_and(|pos| popup_response.response.interact_rect.contains(pos));

        let click_close = match menu_config.close_behavior {
            egui::PopupCloseBehavior::CloseOnClick => clicked_outside || clicked_inside,
            egui::PopupCloseBehavior::CloseOnClickOutside => clicked_outside,
            egui::PopupCloseBehavior::IgnoreClicks => false,
        };

        if click_close {
            set_open = Some(false);
            ui.close();
        }

        let is_moving_towards_rect = ui.input(|i| i.pointer.is_moving_towards_rect(&popup_response.response.rect));
        if is_moving_towards_rect {
            ui.request_repaint();
        }
        let hovering_other_menu_entry =
            is_open && !ignore_hover && !is_hovered && !popup_response.response.contains_pointer() && !is_moving_towards_rect && is_hovering_menu;

        if popup_response.response.should_close() {
            ui.close();
        }
        if hovering_other_menu_entry {
            set_open = Some(false);
        }
        if ui.will_parent_close() {
            ui.data_mut(|data| data.remove_by_type::<MenuState>());
        }
    }

    if let Some(set_open) = set_open {
        MenuState::from_id(ui.ctx(), menu_id, |state| {
            state.open_item = set_open.then_some(id);
        });
    }

    popup_response
}
