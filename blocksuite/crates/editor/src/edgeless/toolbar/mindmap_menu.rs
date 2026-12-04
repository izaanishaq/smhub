//! Mind map style menu above `chrome.edgeless_toolbar` (BlockSuite `0.27.5` `mindmap-menu.ts`):
//! the four styles in toolbar order. A press on the canvas then places the chosen style.

use blocksuite_playground_doc::read::MindmapStyle;
use ui::{AnyElement, Context, FontWeight, MouseButton, div, prelude::*, px};

use super::{
    BAR_INNER_INSET, BAR_PAD, BAR_RADIUS, BTN_GAP, BTN_RADIUS, BTN_SIZE, EDGELESS_VIEWPORT_ID,
    EdgelessTool, EdgelessToolbarHost, FONT_SANS, Palette,
};

/// Styles in the order of `getMindMaps` (`assets.ts`).
pub(super) const MINDMAP_STYLES: [(MindmapStyle, &str, &str); 4] = [
    (MindmapStyle::One, "style_1", "Style 1"),
    (MindmapStyle::Four, "style_4", "Style 4"),
    (MindmapStyle::Three, "style_3", "Style 3"),
    (MindmapStyle::Two, "style_2", "Style 2"),
];

const ITEM_W: f32 = 64.0;

pub(super) fn build_mindmap_menu<V: EdgelessToolbarHost>(
    active: MindmapStyle,
    viewport_width: f32,
    bottom: f32,
    palette: &Palette,
    shadows: Vec<ui::BoxShadow>,
    cx: &mut Context<V>,
) -> AnyElement {
    let count = MINDMAP_STYLES.len() as f32;
    let width = count * ITEM_W + (count - 1.0) * BTN_GAP + 2.0 * BAR_INNER_INSET;
    let left = ((viewport_width - width) * 0.5).max(8.0).round();
    let hover_bg = palette.hover;
    let mut menu = div()
        .absolute()
        .left(px(left))
        .bottom(px(bottom.round()))
        .p(px(BAR_PAD))
        .rounded(px(BAR_RADIUS))
        .bg(palette.panel)
        .border_1()
        .border_color(palette.border)
        .cursor_default()
        .flex()
        .items_center()
        .gap(px(BTN_GAP))
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .snapshot(
            "chrome.edgeless_toolbar.mindmap_menu",
            Some(EDGELESS_VIEWPORT_ID),
        );
    if !shadows.is_empty() {
        menu = menu.shadow(shadows.into());
    }
    for (style, id, label) in MINDMAP_STYLES {
        let selected = style == active;
        let item = div()
            .id(id)
            .w(px(ITEM_W))
            .h(px(BTN_SIZE))
            .rounded(px(BTN_RADIUS))
            .flex()
            .items_center()
            .justify_center()
            .font_family(FONT_SANS)
            .text_size(px(12.0))
            .font_weight(FontWeight::MEDIUM)
            .text_color(if selected {
                palette.brand
            } else {
                palette.text_primary
            })
            .cursor_pointer()
            .hover(move |s| s.bg(hover_bg))
            .when(selected, |el| el.bg(hover_bg))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, _, window, cx| {
                    cx.stop_propagation();
                    this.edgeless_select_tool(EdgelessTool::Mindmap(style), window, cx);
                }),
            )
            .snapshot(
                format_args!("chrome.edgeless_toolbar.mindmap.{id}"),
                Some("chrome.edgeless_toolbar.mindmap_menu"),
            )
            .child(label);
        menu = menu.child(item);
    }
    menu.into_any_element()
}
