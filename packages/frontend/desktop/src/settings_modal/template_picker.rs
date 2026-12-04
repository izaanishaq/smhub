//! Template toggle and template-document picker widgets for workspace settings.

use std::rc::Rc;

use ui::{
    Anchor, App, Entity, FontWeight, InteractiveElement, IntoElement, MouseButton, ParentElement,
    SharedString, StatefulInteractiveElement, Styled, Window, anchored, deferred, div, point, px,
    svg,
};
use ui_tokens::{ThemeMode, icons};

use super::{
    MODAL_ID,
    controls::{FocusStops, ScrollRegion, focus_stop, scroll_area},
    i18n::SettingsStrings,
};
use crate::{DesktopFlexExt, DesktopPalette, workbench::DesktopShellView};

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum TemplateTarget {
    Journal,
    Page,
}

#[derive(Clone, Default)]
pub(super) struct TemplateMenuState {
    pub(super) open: Option<TemplateTarget>,
    highlight: usize,
}

pub(super) fn menu_state(window: &mut Window, app: &mut App) -> Entity<TemplateMenuState> {
    window.use_keyed_state("desktop.settings.preference.template_menu", app, |_, _| {
        TemplateMenuState::default()
    })
}

pub(super) fn close_if_open(menu: &Entity<TemplateMenuState>, app: &mut App) -> bool {
    if menu.read(app).open.is_some() {
        menu.update(app, |state, cx| {
            state.open = None;
            cx.notify();
        });
        true
    } else {
        false
    }
}

#[allow(clippy::too_many_arguments)]
pub(super) fn toggle_switch(
    id: &'static str,
    checked: bool,
    disabled: bool,
    palette: DesktopPalette,
    stops: &mut FocusStops,
    window: &mut Window,
    app: &mut App,
    on_toggle: Rc<dyn Fn(bool, &mut App)>,
) -> impl IntoElement + use<> {
    let stop = (!disabled).then(|| focus_stop(id, stops, window, app));
    let focused = stop.as_ref().is_some_and(|s| s.handle.is_focused(window));
    let keyboard = window.last_input_was_keyboard();
    let mut track = div()
        .relative()
        .w(px(40.0))
        .h(px(22.0))
        .p(px(2.0))
        .rounded(px(11.0))
        .bg(if checked {
            palette.accent
        } else {
            palette.border_strong
        })
        .border_1()
        .border_color(if focused && keyboard {
            palette.text_primary
        } else {
            ui::transparent_black()
        })
        .flex()
        .items_center()
        .id(id)
        .snapshot(id, Some(MODAL_ID))
        .snapshot_focused(focused)
        .child({
            let mut knob = div().size(px(16.0)).rounded(px(8.0)).bg(ui::white());
            knob.style().margin.left = Some(px(if checked { 18.0 } else { 0.0 }).into());
            knob
        });
    if disabled {
        return track.opacity(0.5).cursor(ui::CursorStyle::Arrow);
    }
    if let Some(stop) = stop {
        let click_focus = stop.handle.clone();
        let key_stop = stop.clone();
        let click_toggle = on_toggle.clone();
        track = track
            .track_focus(&stop.handle)
            .cursor_pointer()
            .on_mouse_down(MouseButton::Left, move |_, window, app| {
                window.focus(&click_focus, app);
            })
            .on_click(move |_, _, app| {
                click_toggle(!checked, app);
            })
            .on_key_down(move |event, window, app| {
                if matches!(event.keystroke.key.as_str(), "enter" | "space")
                    && !event.keystroke.modifiers.modified()
                {
                    key_stop.reveal(window);
                    on_toggle(!checked, app);
                    window.prevent_default();
                    app.stop_propagation();
                }
            })
            .child(stop.probe());
    }
    track
}

#[allow(clippy::too_many_arguments)]
pub(super) fn template_selector(
    id: &'static str,
    target: TemplateTarget,
    current_id: Option<&str>,
    template_docs: &[(String, String)],
    disabled: bool,
    t: &SettingsStrings,
    menu_state: &Entity<TemplateMenuState>,
    shell: &Entity<DesktopShellView>,
    palette: DesktopPalette,
    mode: ThemeMode,
    stops: &mut FocusStops,
    window: &mut Window,
    app: &mut App,
) -> impl IntoElement + use<> {
    let tpl_scroll = ScrollRegion::use_state(
        match target {
            TemplateTarget::Journal => "settings-tpl-journal-scroll-state",
            TemplateTarget::Page => "settings-tpl-page-scroll-state",
        },
        window,
        app,
    );
    let snapshot_state = menu_state.read(app).clone();
    let is_open = !disabled && snapshot_state.open == Some(target);
    let current_label = current_id
        .and_then(|cid| template_docs.iter().find(|(did, _)| did == cid))
        .map_or(t.none_option, |(_, title)| title.as_str())
        .to_owned();
    let stop = (!disabled).then(|| focus_stop(id, stops, window, app));
    let focused = stop.as_ref().is_some_and(|s| s.handle.is_focused(window));
    let keyboard = window.last_input_was_keyboard();

    let mut wrapper = div().relative().w(px(210.0)).flex_shrink(0.0);
    wrapper.style().max_size.width = Some(ui::relative(1.0).into());

    let apply_choice = {
        let shell = shell.downgrade();
        let menu_state = menu_state.clone();
        Rc::new(move |doc_id: Option<String>, app: &mut App| {
            let _ = shell.update(app, |view, cx| {
                let mut current = view.state.store.template_settings();
                match target {
                    TemplateTarget::Journal => current.journal_template_id = doc_id,
                    TemplateTarget::Page => current.page_template_id = doc_id,
                }
                if view.state.store.set_template_settings(current) {
                    view.flush_persistence();
                    cx.notify();
                }
            });
            menu_state.update(app, |state, cx| {
                state.open = None;
                cx.notify();
            });
        })
    };

    let mut trigger = div()
        .id(id)
        .snapshot(id, Some(MODAL_ID))
        .snapshot_focused(focused)
        .relative()
        .flex()
        .items_center()
        .justify_between()
        .gap(px(8.0))
        .w_full()
        .h(px(32.0))
        .px(px(10.0))
        .rounded(px(8.0))
        .bg(palette.bg_elevated)
        .border_1()
        .border_color(if is_open || (focused && keyboard) {
            palette.accent
        } else {
            palette.border
        })
        .text_size(px(12.0))
        .font_weight(FontWeight::MEDIUM)
        .text_color(palette.text_primary)
        .child(div().min_w_0().truncate().child(current_label))
        .child(
            svg()
                .data(icons::ARROW_DOWN_SMALL.svg.as_bytes())
                .size(px(16.0))
                .flex_shrink(0.0)
                .text_color(palette.text_secondary),
        );

    let item_count = template_docs.len() + 1;
    if disabled {
        trigger = trigger.opacity(0.5).cursor(ui::CursorStyle::Arrow);
    } else if let Some(stop) = stop.clone() {
        let click_focus = stop.handle.clone();
        let click_menu = menu_state.clone();
        let key_menu = menu_state.clone();
        let key_stop = stop.clone();
        let key_apply = apply_choice.clone();
        let docs_for_keys = template_docs.to_vec();
        trigger = trigger
            .track_focus(&stop.handle)
            .hover(move |s| s.bg(palette.hover_overlay))
            .cursor_pointer()
            .on_mouse_down(MouseButton::Left, move |_, window, app| {
                window.focus(&click_focus, app);
            })
            .on_click(move |_, _, app| {
                click_menu.update(app, |state, cx| {
                    state.open = (state.open != Some(target)).then_some(target);
                    state.highlight = 0;
                    cx.notify();
                });
            })
            .on_key_down(move |event, window, app| {
                if event.keystroke.modifiers.modified() {
                    return;
                }
                let open = key_menu.read(app).open == Some(target);
                match event.keystroke.key.as_str() {
                    "escape" if open => {
                        key_menu.update(app, |state, cx| {
                            state.open = None;
                            cx.notify();
                        });
                    }
                    "up" if open => {
                        key_menu.update(app, |state, cx| {
                            state.highlight = if state.highlight == 0 {
                                item_count - 1
                            } else {
                                state.highlight - 1
                            };
                            cx.notify();
                        });
                    }
                    "down" if open => {
                        key_menu.update(app, |state, cx| {
                            state.highlight = (state.highlight + 1) % item_count;
                            cx.notify();
                        });
                    }
                    "enter" | "space" => {
                        key_stop.reveal(window);
                        if open {
                            let idx = key_menu.read(app).highlight;
                            let chosen = docs_for_keys.get(idx).map(|(id, _)| id.clone());
                            key_apply(chosen, app);
                        } else {
                            key_menu.update(app, |state, cx| {
                                state.open = Some(target);
                                state.highlight = 0;
                                cx.notify();
                            });
                        }
                    }
                    _ => return,
                }
                window.prevent_default();
                app.stop_propagation();
            })
            .child(stop.probe());
    }

    wrapper = wrapper.child(trigger);
    if is_open && let Some(stop) = stop {
        let bounds = stop.bounds.get();
        let tokens = crate::theme_tokens_for(mode);
        let panel_bg = crate::rgba_to_hsla(tokens.background_overlay_panel);
        let trigger_bounds = stop.bounds.clone();
        let close_out = menu_state.clone();
        let menu_id = match target {
            TemplateTarget::Journal => "desktop.settings.preference.journal_template.menu",
            TemplateTarget::Page => "desktop.settings.preference.page_template.menu",
        };
        let scroll_id = match target {
            TemplateTarget::Journal => "settings-tpl-journal-scroll",
            TemplateTarget::Page => "settings-tpl-page-scroll",
        };
        let mut items_list = div()
            .flex()
            .flex_col()
            .flex_shrink(0.0)
            .gap(px(2.0))
            .p(px(6.0));

        for (idx, (doc_id, title)) in template_docs.iter().enumerate() {
            let selected = current_id == Some(doc_id.as_str());
            let highlighted = idx == snapshot_state.highlight;
            let pick = apply_choice.clone();
            let chosen_id = doc_id.clone();
            let click_scroll = tpl_scroll.clone();
            items_list = items_list.child(
                div()
                    .id(SharedString::from(format!("{menu_id}.{doc_id}")))
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(6.0))
                    .h(px(28.0))
                    .px(px(8.0))
                    .rounded(px(6.0))
                    .flex_shrink(0.0)
                    .cursor_pointer()
                    .bg(if highlighted || selected {
                        palette.hover_color
                    } else {
                        ui::transparent_black()
                    })
                    .hover(move |s| s.bg(palette.hover_color))
                    .text_size(px(12.0))
                    .text_color(palette.text_primary)
                    .on_click(move |_, _, app| {
                        click_scroll.reset();
                        pick(Some(chosen_id.clone()), app);
                    })
                    .child(div().min_w_0().truncate().child(title.clone()))
                    .children(selected.then(|| {
                        svg()
                            .data(icons::DONE.svg.as_bytes())
                            .size(px(14.0))
                            .flex_shrink(0.0)
                            .text_color(palette.accent)
                    })),
            );
        }
        if template_docs.is_empty() {
            items_list = items_list.child(
                div()
                    .px(px(8.0))
                    .py(px(6.0))
                    .flex_shrink(0.0)
                    .text_size(px(12.0))
                    .text_color(palette.text_muted)
                    .child(t.no_templates_yet),
            );
        }
        let remove_idx = template_docs.len();
        let remove_pick = apply_choice;
        let remove_scroll = tpl_scroll.clone();
        items_list = items_list
            .child(
                div()
                    .h(px(1.0))
                    .my(px(2.0))
                    .flex_shrink(0.0)
                    .bg(palette.border),
            )
            .child(
                div()
                    .id(SharedString::from(format!("{menu_id}.remove")))
                    .flex()
                    .items_center()
                    .gap(px(6.0))
                    .h(px(28.0))
                    .px(px(8.0))
                    .rounded(px(6.0))
                    .flex_shrink(0.0)
                    .cursor_pointer()
                    .bg(if snapshot_state.highlight == remove_idx {
                        palette.hover_color
                    } else {
                        ui::transparent_black()
                    })
                    .hover(move |s| s.bg(palette.hover_color))
                    .text_size(px(12.0))
                    .text_color(palette.danger)
                    .on_click(move |_, _, app| {
                        remove_scroll.reset();
                        remove_pick(None, app);
                    })
                    .child(t.none_option),
            );

        let visible_rows = template_docs.len().max(1) + 1;
        let viewport_h = ((visible_rows as f32) * 30.0 + 16.0).min(200.0);
        let out_scroll = tpl_scroll.clone();
        let menu_box = div()
            .id(menu_id)
            .snapshot(menu_id, Some(MODAL_ID))
            .occlude()
            .w(px(210.0))
            .flex()
            .flex_col()
            .rounded(px(8.0))
            .bg(panel_bg)
            .border_1()
            .border_color(palette.border)
            .shadow(crate::theme_shadow(mode, "--affine-popover-shadow"))
            .on_mouse_down_out(move |event, _, app| {
                if !trigger_bounds.get().contains(&event.position) {
                    out_scroll.reset();
                    close_out.update(app, |state, cx| {
                        if state.open == Some(target) {
                            state.open = None;
                            cx.notify();
                        }
                    });
                }
            })
            .child(scroll_area(scroll_id, &tpl_scroll, items_list).h(px(viewport_h)));

        wrapper = wrapper.child(
            deferred(
                anchored()
                    .attach(bounds, Anchor::BottomLeft)
                    .offset(point(px(0.0), px(4.0)))
                    .child(menu_box),
            )
            .priority(2),
        );
    }
    wrapper
}
