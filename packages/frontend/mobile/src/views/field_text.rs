//! Text line of a single-line field (`Search` query, `WorkspaceDrawer` filter): the placeholder,
//! the IME composition underline, and while focused the caret at the active end of the
//! selection with the selected text highlighted. A line longer than the field scrolls toward
//! its end so that the caret, or the end of the composition, stays in view.
//!
//! [`FieldLine`] lays the line out once for the renderer, the scroll, and the platform input
//! handler, so the caret that shows, the IME candidate bounds, and the index under a touch
//! agree glyph for glyph.

use std::{ops::Range, sync::Arc};

use ui::{
    Context, Direction, Font, Hsla, InteractiveElement, IntoElement, LineLayout, ParentElement,
    Styled, TextRun, Window, canvas, div, px,
};
use ui_kit::LogicalStyled;
use ui_tokens::FONT_SANS;

use crate::state::{FieldScroll, MobileAppState, TextFieldMut};

use super::{MobileFlexExt, MobilePalette, MobileShellView, row_dir, utf16_to_byte};

const CARET_WIDTH: f32 = 2.0;

/// The text state of one field line.
#[derive(Clone)]
pub(super) struct LineText<'a> {
    pub text: &'a str,
    pub selection: Range<usize>,
    pub reversed: bool,
    pub preedit: Option<Range<usize>>,
    pub focused: bool,
    pub text_size: f32,
}

impl<'a> LineText<'a> {
    /// The line of the focused field that takes platform text input.
    pub(super) fn of_input(field: &'a TextFieldMut<'_>) -> Self {
        Self {
            text: field.text.as_str(),
            selection: field.selection.clone(),
            reversed: *field.reversed,
            preedit: field.preedit.clone(),
            focused: true,
            text_size: field.text_size,
        }
    }
}

/// What one field line shows.
pub(super) struct FieldText<'a> {
    /// Snapshot ID of the field; the caret records `<id>.caret`.
    pub id: &'static str,
    pub line: LineText<'a>,
    pub placeholder: &'static str,
    /// Scroll of the line at the last frame.
    pub scroll: FieldScroll,
    /// Where the shell keeps the scroll of this line.
    pub scroll_slot: fn(&mut MobileAppState) -> &mut FieldScroll,
}

/// One run of a laid out line: its byte range, its start in the line, and its glyphs.
struct Run {
    bytes: Range<usize>,
    underline: bool,
    highlight: bool,
    x: f32,
    layout: Option<Arc<LineLayout>>,
}

impl Run {
    fn width(&self) -> f32 {
        self.layout.as_ref().map_or(0.0, |l| f32::from(l.width))
    }
}

/// A field line laid out as the renderer places it: up to three runs (before, inside, and
/// after the selection or composition), each shaped on its own, and the caret between two of
/// them. Positions are in the line's own space, before the scroll.
pub(super) struct FieldLine {
    runs: [Run; 3],
    /// Index of the run that the caret precedes, and the start of the caret.
    caret: Option<(usize, f32)>,
    width: f32,
    text: String,
}

impl FieldLine {
    pub(super) fn layout(line: &LineText<'_>, window: &Window) -> Self {
        let text = line.text;
        let total = text.encode_utf16().count();
        let bytes = |r: &Range<usize>| {
            let start = utf16_to_byte(text, r.start.min(total));
            start..utf16_to_byte(text, r.end.min(total)).max(start)
        };
        let len = text.len();
        let (spans, caret_before) = match &line.preedit {
            Some(pre) => {
                let marked = bytes(pre);
                (
                    [
                        (0..marked.start, false, false),
                        (marked.clone(), true, false),
                        (marked.end..len, false, false),
                    ],
                    None,
                )
            }
            None if line.focused => {
                let selected = bytes(&line.selection);
                (
                    [
                        (0..selected.start, false, false),
                        (selected.clone(), false, true),
                        (selected.end..len, false, false),
                    ],
                    Some(if line.reversed { 1 } else { 2 }),
                )
            }
            None => (
                [
                    (0..len, false, false),
                    (len..len, false, false),
                    (len..len, false, false),
                ],
                None,
            ),
        };
        let font = Font {
            family: FONT_SANS.into(),
            ..Font::default()
        };
        let mut x = 0.0;
        let mut caret = None;
        let mut idx = 0;
        let runs = spans.map(|(range, underline, highlight)| {
            if caret_before == Some(idx) {
                caret = Some((idx, x));
                x += CARET_WIDTH;
            }
            idx += 1;
            let run = &text[range.clone()];
            let layout = (!run.is_empty()).then(|| {
                let style = TextRun {
                    len: run.len(),
                    font: font.clone(),
                    color: Hsla::default(),
                    background_color: None,
                    underline: None,
                    strikethrough: None,
                };
                window
                    .text_system()
                    .layout_line(run, px(line.text_size), &[style], None)
            });
            let run = Run {
                bytes: range,
                underline,
                highlight,
                x,
                layout,
            };
            x += run.width();
            run
        });
        Self {
            runs,
            caret,
            width: x,
            text: text.to_string(),
        }
    }

    /// Start of UTF-16 offset `index` in the line. An offset between two runs is placed at the
    /// end of the earlier run, where the caret shows.
    pub(super) fn x_for_utf16(&self, index: usize) -> f32 {
        let byte = utf16_to_byte(&self.text, index);
        self.runs
            .iter()
            .find(|run| byte <= run.bytes.end && !run.bytes.is_empty())
            .map_or(self.width, |run| {
                let local = byte.saturating_sub(run.bytes.start);
                run.x
                    + run
                        .layout
                        .as_ref()
                        .map_or(0.0, |l| f32::from(l.x_for_index(local)))
            })
    }

    /// The UTF-16 offset closest to `x` in the line.
    pub(super) fn utf16_for_x(&self, x: f32) -> usize {
        let byte = self
            .runs
            .iter()
            .filter(|run| !run.bytes.is_empty())
            .find(|run| x < run.x + run.width())
            .map_or(self.text.len(), |run| {
                let local = run
                    .layout
                    .as_ref()
                    .map_or(0, |l| l.closest_index_for_x(px(x - run.x)));
                run.bytes.start + local
            });
        self.text[..byte.min(self.text.len())]
            .encode_utf16()
            .count()
    }

    /// The span that must stay in view: the caret when one shows, else the end of the
    /// composition, else the start of the text.
    fn active_span(&self) -> (f32, f32) {
        match self.caret {
            Some((_, x)) => (x, x + CARET_WIDTH),
            None if self.runs[1].underline => {
                let end = self.runs[1].x + self.runs[1].width();
                (end, end)
            }
            None => (0.0, 0.0),
        }
    }
}

pub(super) fn field_text(
    field: FieldText<'_>,
    palette: MobilePalette,
    dir: Direction,
    window: &Window,
    cx: &mut Context<MobileShellView>,
) -> ui::Div {
    let caret_id = format!("{}.caret", field.id);
    let caret = || {
        div()
            .id(caret_id.clone())
            .snapshot(caret_id.clone(), Some(field.id))
            .w(px(CARET_WIDTH))
            .h(px(18.0))
            .flex_shrink(0.0)
            .rounded(px(1.0))
            .bg(palette.accent)
            .into_any_element()
    };
    let text_size = field.line.text_size;
    let mut line = row_dir(dir).flex_1().min_w(px(0.0)).overflow_hidden();
    if field.line.text.is_empty() {
        if field.line.focused {
            line = line.child(caret());
        }
        return line.child(
            div()
                .flex_1()
                .min_w(px(0.0))
                .overflow_hidden()
                .text_size(px(text_size))
                .text_color(palette.text_muted)
                .align_start_for(dir)
                .child(field.placeholder),
        );
    }

    let laid_out = FieldLine::layout(&field.line, window);
    let (start, end) = laid_out.active_span();
    let offset = field.scroll.revealing(start, end, laid_out.width);
    // Keep the offset and the measured line for the next frame and the input handler. A new
    // width moves the caret in or out of view, so it draws once more.
    let shell = cx.entity().downgrade();
    let slot = field.scroll_slot;
    let probe = canvas(
        move |bounds, window, cx| {
            let measured = FieldScroll {
                offset,
                origin_x: f32::from(bounds.origin.x),
                visible_width: f32::from(bounds.size.width),
            };
            let resized = shell
                .update(cx, |this, _| {
                    let scroll = slot(&mut this.state);
                    let resized = scroll.visible_width != measured.visible_width;
                    *scroll = measured;
                    resized
                })
                .unwrap_or(false);
            if resized {
                window.request_animation_frame();
            }
        },
        |_, (), _, _| {},
    )
    .absolute()
    .inset_0();

    let mut content = row_dir(dir).flex_shrink(0.0).ms(px(-offset), dir);
    for (idx, run) in laid_out.runs.iter().enumerate() {
        if laid_out.caret.is_some_and(|(before, _)| before == idx) {
            content = content.child(caret());
        }
        if run.bytes.is_empty() {
            continue;
        }
        let mut el = div()
            .flex_shrink(0.0)
            .text_size(px(text_size))
            .text_color(palette.text_primary)
            .child(field.line.text[run.bytes.clone()].to_string());
        if run.underline {
            el = el.border_b_1().border_color(palette.accent);
        }
        if run.highlight {
            el = el.bg(palette.accent_soft);
        }
        content = content.child(el);
    }
    line.relative().child(probe).child(content)
}
