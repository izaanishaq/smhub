//! Interactive language selector for `Settings -> Appearance`.

use affine_client::i18n::{SUPPORTED_LANGUAGES, find_language};
use ui::{
    Anchor, App, Entity, FontWeight, InteractiveElement, IntoElement, MouseButton, ParentElement,
    StatefulInteractiveElement, Styled, Window, anchored, deferred, div, point, px, svg,
};
use ui_tokens::icons;

use super::{
    MODAL_ID,
    controls::{FocusStops, ScrollRegion, focus_stop, scroll_area},
};
use crate::{DesktopFlexExt, DesktopPalette, DesktopShellView};

const TRIGGER_RUNTIME_ID: &str = "settings-lang-trigger";
const MENU_RUNTIME_ID: &str = "settings-lang-menu";
const STATE_RUNTIME_ID: &str = "settings-lang-state";
const SCROLL_RUNTIME_ID: &str = "settings-lang-scroll";
const SCROLL_STATE_RUNTIME_ID: &str = "settings-lang-scroll-state";

#[derive(Clone, Debug, Default)]
pub(super) struct LanguageMenuState {
    pub(super) open: bool,
    highlight: usize,
}

pub(super) fn menu_state(window: &mut Window, app: &mut App) -> Entity<LanguageMenuState> {
    window.use_keyed_state(STATE_RUNTIME_ID, app, |_, _| LanguageMenuState::default())
}

pub(super) fn close_if_open(menu: &Entity<LanguageMenuState>, app: &mut App) -> bool {
    if menu.read(app).open {
        menu.update(app, |state, cx| {
            state.open = false;
            cx.notify();
        });
        true
    } else {
        false
    }
}

fn language_index(code: &str) -> usize {
    SUPPORTED_LANGUAGES
        .iter()
        .position(|lang| lang.code.eq_ignore_ascii_case(code))
        .unwrap_or(0)
}

fn select_language(
    shell: &ui::WeakEntity<DesktopShellView>,
    state: &Entity<LanguageMenuState>,
    code: &'static str,
    scroll: &ScrollRegion,
    app: &mut App,
) {
    let mut highlight = language_index(code);
    let _ = shell.update(app, |view, cx| {
        let saved = view.set_display_language(code, cx);
        highlight = language_index(&saved);
    });
    scroll.reset();
    state.update(app, |menu, cx| {
        menu.highlight = highlight;
        menu.open = false;
        cx.notify();
    });
}

pub(super) fn selector(
    shell: &Entity<DesktopShellView>,
    palette: DesktopPalette,
    mode: ui_tokens::ThemeMode,
    stops: &mut FocusStops,
    window: &mut Window,
    app: &mut App,
) -> impl IntoElement + use<> {
    let menu_state = menu_state(window, app);
    let menu_scroll = ScrollRegion::use_state(SCROLL_STATE_RUNTIME_ID, window, app);
    let snapshot_state = menu_state.read(app).clone();
    let current_code = shell.read(app).state().display_language.clone();
    let stop = focus_stop(TRIGGER_RUNTIME_ID, stops, window, app);
    let current_label = find_language(&current_code).map_or("English", |lang| lang.original_name);
    let focused = stop.handle.is_focused(window);
    let keyboard = window.last_input_was_keyboard();

    let click_state = menu_state.clone();
    let click_scroll = menu_scroll.clone();
    let click_focus = stop.handle.clone();
    let click_code = current_code.clone();
    let key_state = menu_state.clone();
    let key_scroll = menu_scroll.clone();
    let key_shell = shell.downgrade();
    let key_code = current_code.clone();
    let key_stop = stop.clone();

    let mut wrapper = div().relative().w(px(250.0)).flex_shrink(0.0);
    wrapper.style().max_size.width = Some(ui::relative(1.0).into());

    let trigger = div()
        .id(TRIGGER_RUNTIME_ID)
        .snapshot(
            ui::snap_id!("desktop.settings.appearance.language"),
            Some(MODAL_ID),
        )
        .snapshot_focused(focused)
        .track_focus(&stop.handle)
        .relative()
        .flex()
        .items_center()
        .justify_between()
        .gap(px(8.0))
        .w_full()
        .h(px(32.0))
        .px(px(12.0))
        .rounded(px(8.0))
        .bg(palette.bg_elevated)
        .border_1()
        .border_color(if snapshot_state.open || (focused && keyboard) {
            palette.accent
        } else {
            palette.border
        })
        .hover(move |style| style.bg(palette.hover_overlay))
        .cursor_pointer()
        .text_size(px(12.0))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(palette.text_primary)
        .on_mouse_down(MouseButton::Left, move |_, window, app| {
            window.focus(&click_focus, app);
        })
        .on_click(move |_, _, app| {
            click_state.update(app, |menu, cx| {
                menu.open = !menu.open;
                if menu.open {
                    menu.highlight = language_index(&click_code);
                } else {
                    click_scroll.reset();
                }
                cx.notify();
            });
        })
        .on_key_down(move |event, window, app| {
            if event.keystroke.modifiers.modified() {
                return;
            }
            let key = event.keystroke.key.as_str();
            let open = key_state.read(app).open;
            match key {
                "escape" if open => {
                    key_scroll.reset();
                    key_state.update(app, |menu, cx| {
                        menu.open = false;
                        cx.notify();
                    });
                }
                "up" if open => {
                    key_state.update(app, |menu, cx| {
                        menu.highlight = if menu.highlight == 0 {
                            SUPPORTED_LANGUAGES.len().saturating_sub(1)
                        } else {
                            menu.highlight - 1
                        };
                        cx.notify();
                    });
                }
                "down" if open => {
                    key_state.update(app, |menu, cx| {
                        menu.highlight = (menu.highlight + 1) % SUPPORTED_LANGUAGES.len();
                        cx.notify();
                    });
                }
                "home" if open => {
                    key_state.update(app, |menu, cx| {
                        menu.highlight = 0;
                        cx.notify();
                    });
                }
                "end" if open => {
                    key_state.update(app, |menu, cx| {
                        menu.highlight = SUPPORTED_LANGUAGES.len().saturating_sub(1);
                        cx.notify();
                    });
                }
                "enter" | "space" => {
                    key_stop.reveal(window);
                    if open {
                        let idx = key_state.read(app).highlight;
                        if let Some(lang) = SUPPORTED_LANGUAGES.get(idx) {
                            select_language(&key_shell, &key_state, lang.code, &key_scroll, app);
                        }
                    } else {
                        key_state.update(app, |menu, cx| {
                            menu.open = true;
                            menu.highlight = language_index(&key_code);
                            cx.notify();
                        });
                    }
                }
                "down" if !open => {
                    key_stop.reveal(window);
                    key_state.update(app, |menu, cx| {
                        menu.open = true;
                        menu.highlight = language_index(&key_code);
                        cx.notify();
                    });
                }
                _ => return,
            }
            window.prevent_default();
            app.stop_propagation();
        })
        .child(stop.probe())
        .child(div().min_w_0().truncate().child(current_label))
        .child(
            svg()
                .data(icons::ARROW_DOWN_SMALL.svg.as_bytes())
                .size(px(16.0))
                .flex_shrink(0.0)
                .text_color(palette.text_secondary),
        );

    wrapper = wrapper.child(trigger);
    if snapshot_state.open {
        let bounds = stop.bounds.get();
        let tokens = crate::theme_tokens_for(mode);
        let panel_bg = crate::rgba_to_hsla(tokens.background_overlay_panel);
        let close_out = menu_state.clone();
        let out_scroll = menu_scroll.clone();
        let trigger_bounds = stop.bounds.clone();

        let mut list = div()
            .flex()
            .flex_col()
            .flex_shrink(0.0)
            .gap(px(2.0))
            .p(px(6.0));
        for (idx, lang) in SUPPORTED_LANGUAGES.iter().enumerate() {
            let selected = lang.code.eq_ignore_ascii_case(&current_code);
            let highlighted = idx == snapshot_state.highlight;
            let pick_state = menu_state.clone();
            let pick_shell = shell.downgrade();
            let pick_scroll = menu_scroll.clone();
            let code = lang.code;
            list = list.child(
                div()
                    .id(ui::SharedString::from(format!("settings-lang-opt-{code}")))
                    .snapshot(
                        ui::snap_id!("desktop.settings.appearance.language.menu.{code}"),
                        None,
                    )
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(8.0))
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
                    .hover(move |style| style.bg(palette.hover_color))
                    .text_size(px(12.0))
                    .text_color(palette.text_primary)
                    .on_click(move |_, _, app| {
                        select_language(&pick_shell, &pick_state, code, &pick_scroll, app);
                    })
                    .child(div().min_w_0().truncate().child(lang.original_name))
                    .children(selected.then(|| {
                        svg()
                            .data(icons::DONE.svg.as_bytes())
                            .size(px(14.0))
                            .flex_shrink(0.0)
                            .text_color(palette.accent)
                    })),
            );
        }

        let menu_box = div()
            .id(MENU_RUNTIME_ID)
            .snapshot(
                ui::snap_id!("desktop.settings.appearance.language.menu"),
                Some(MODAL_ID),
            )
            .occlude()
            .w(px(250.0))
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
                    close_out.update(app, |menu, cx| {
                        if menu.open {
                            menu.open = false;
                            cx.notify();
                        }
                    });
                }
            })
            .child(scroll_area(SCROLL_RUNTIME_ID, &menu_scroll, list).h(px(240.0)));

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
