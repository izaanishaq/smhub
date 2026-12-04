//! Linked document picker of the Edgeless `Link` tool and the canvas `@` key (BlockSuite
//! `0.27.5` `insertLinkByQuickSearchCommand`): a filtered document list. The chosen document
//! goes on the canvas as an `affine:embed-linked-doc` card.

use ui::{
    AnyElement, Context, FontWeight, MouseButton, SharedString, Window, canvas, div, prelude::*, px,
};

use crate::{
    block_flow::FlowRect,
    theme::{FONT_SANS, IconPaint, Palette, PlaygroundTheme},
};

use super::EDGELESS_VIEWPORT_ID;

/// Rows the picker lists at most.
pub const LINK_PICKER_LIMIT: usize = 8;
const PANEL_MAX_W: f32 = 480.0;
const PANEL_TOP: f32 = 72.0;
const PANEL_PAD: f32 = 8.0;
const QUERY_H: f32 = 40.0;
const ROW_H: f32 = 32.0;

/// Open picker state: the typed filter, the matching documents `(id, title)`, and the row that
/// `Enter` takes.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct LinkPicker {
    pub query: String,
    pub docs: Vec<(String, String)>,
    pub selected: usize,
}

impl LinkPicker {
    /// Move the selected row by `step`, wrapping at both ends.
    pub fn step(&mut self, step: isize) {
        let len = self.docs.len() as isize;
        if len > 0 {
            self.selected = (self.selected as isize + step).rem_euclid(len) as usize;
        }
    }
}

/// Host callback that inserts the document of a picker row.
pub trait EdgelessLinkPickerHost: 'static + Sized {
    fn edgeless_link_picker_choose(
        &mut self,
        row: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    );
}

/// The picker panel (`edgeless.link_picker`) and its screen rectangle, centered under the top of
/// the canvas.
pub fn build_link_picker<V: EdgelessLinkPickerHost>(
    picker: &LinkPicker,
    viewport_width: f32,
    palette: &Palette,
    theme: PlaygroundTheme,
    cx: &mut Context<V>,
) -> (AnyElement, FlowRect) {
    let width = PANEL_MAX_W.min(viewport_width - 32.0).max(160.0);
    let rows = picker.docs.len().max(1) as f32;
    let height = 2.0 * PANEL_PAD + QUERY_H + rows * ROW_H;
    let left = ((viewport_width - width) * 0.5).round().max(8.0);
    let rect = FlowRect::new(left, PANEL_TOP, width, height);
    let hover_bg = palette.hover;
    let (query, query_color) = if picker.query.is_empty() {
        ("Search docs".to_string(), palette.text_secondary)
    } else {
        (picker.query.clone(), palette.text_primary)
    };
    let mut panel = div()
        .absolute()
        .left(px(rect.x))
        .top(px(rect.y))
        .w(px(width))
        .p(px(PANEL_PAD))
        .rounded(px(12.0))
        .bg(palette.panel)
        .border_1()
        .border_color(palette.border)
        .font_family(FONT_SANS)
        .flex()
        .flex_col()
        .cursor_default()
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .snapshot("edgeless.link_picker", Some(EDGELESS_VIEWPORT_ID))
        .child(
            div()
                .h(px(QUERY_H))
                .px(px(8.0))
                .flex()
                .items_center()
                .border_b_1()
                .border_color(palette.border)
                .text_size(px(15.0))
                .text_color(query_color)
                .snapshot("edgeless.link_picker.query", Some("edgeless.link_picker"))
                .child(query),
        );
    let shadows = theme.shadows("--affine-overlay-shadow");
    if !shadows.is_empty() {
        panel = panel.shadow(shadows.into());
    }
    if picker.docs.is_empty() {
        panel = panel.child(
            div()
                .h(px(ROW_H))
                .px(px(8.0))
                .flex()
                .items_center()
                .text_size(px(14.0))
                .text_color(palette.text_secondary)
                .child("No results"),
        );
    }
    let icon_color = palette.icon;
    for (row, (_, title)) in picker.docs.iter().enumerate() {
        let label = if title.trim().is_empty() {
            "Untitled".to_string()
        } else {
            title.clone()
        };
        panel = panel.child(
            div()
                .id(SharedString::from(format!("edgeless-link-picker-{row}")))
                .h(px(ROW_H))
                .px(px(8.0))
                .gap(px(8.0))
                .rounded(px(4.0))
                .flex()
                .items_center()
                .cursor_pointer()
                .text_size(px(14.0))
                .font_weight(FontWeight::NORMAL)
                .text_color(palette.text_primary)
                .hover(move |s| s.bg(hover_bg))
                .when(row == picker.selected, |el| el.bg(hover_bg))
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |this, _, window, cx| {
                        cx.stop_propagation();
                        this.edgeless_link_picker_choose(row, window, cx);
                    }),
                )
                .snapshot(
                    format_args!("edgeless.link_picker.item.{row}"),
                    Some("edgeless.link_picker"),
                )
                .child(
                    canvas(
                        |_, _, _| (),
                        move |bounds, _, window, cx| {
                            IconPaint::named("LinkedPageIcon")
                                .paint(bounds, icon_color, window, cx);
                        },
                    )
                    .size(px(20.0))
                    .flex_none(),
                )
                .child(
                    div()
                        .flex_1()
                        .overflow_hidden()
                        .whitespace_nowrap()
                        .child(label),
                ),
        );
    }
    (panel.into_any_element(), rect)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn link_picker_step_wraps_and_ignores_empty_lists() {
        let docs = |n: usize| (0..n).map(|i| (format!("d{i}"), String::new())).collect();
        let cases: &[(usize, usize, isize, usize)] =
            &[(3, 0, 1, 1), (3, 2, 1, 0), (3, 0, -1, 2), (0, 0, 1, 0)];
        for &(len, from, step, to) in cases {
            let mut picker = LinkPicker {
                query: String::new(),
                docs: docs(len),
                selected: from,
            };
            picker.step(step);
            assert_eq!(picker.selected, to, "{len} {from} {step}");
        }
    }
}
