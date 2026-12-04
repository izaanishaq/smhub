//! Canvas keys of the authoring tools (BlockSuite `0.27.5` `edgeless-keyboard.ts`): `E`,
//! `K` / `-`, `@`, arrow nudges and mind map navigation, typing over a mind map node, and the
//! one-layer `[` / `]` order steps. They run only on a writable canvas with no inline edit.

use blocksuite_playground_doc::DocResult;
use ui::{Context, KeyDownEvent, Window};

use crate::PlaygroundView;

use super::{
    ArrowKey, EdgelessLinkPickerHost, EdgelessTool, SpatialItemInfo, SpatialItemKind,
    mindmap_arrow_target, mindmap_of, write_item_delta,
};

impl PlaygroundView {
    /// Keys of the open link picker, which takes every key while it is open.
    pub(in crate::edgeless) fn edgeless_link_picker_key_down(
        &mut self,
        e: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let m = e.keystroke.modifiers;
        let Some(picker) = self.edgeless.authoring.link_picker.as_mut() else {
            return false;
        };
        match e.keystroke.key.as_str() {
            "escape" => self.edgeless.authoring.link_picker = None,
            "up" => picker.step(-1),
            "down" => picker.step(1),
            "tab" => picker.step(if m.shift { -1 } else { 1 }),
            "enter" => {
                let row = picker.selected;
                self.edgeless_link_picker_choose(row, window, cx);
            }
            "backspace" => {
                picker.query.pop();
                self.edgeless_query_link_picker(cx);
            }
            _ => {
                let typed = e.keystroke.key_char.as_deref().filter(|text| {
                    !m.platform && !m.control && !text.chars().any(char::is_control)
                });
                if let Some(text) = typed {
                    picker.query.push_str(text);
                    self.edgeless_query_link_picker(cx);
                }
            }
        }
        cx.notify();
        true
    }

    /// Tool keys of the idle canvas. `None` leaves the key to the other canvas shortcuts and
    /// `Some(false)` lets it pass the canvas.
    pub(in crate::edgeless) fn edgeless_tool_key_down(
        &mut self,
        e: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<bool> {
        let m = e.keystroke.modifiers;
        if m.platform || m.control || m.alt {
            return None;
        }
        let key = e.keystroke.key.as_str();
        let typed = e.keystroke.key_char.as_deref();
        if let Some(arrow) = ArrowKey::from_key(key) {
            return Some(self.edgeless_arrow_key(arrow, m.shift, cx));
        }
        if typed == Some("@") {
            self.edgeless_open_link_picker(cx);
            return Some(true);
        }
        // Shift stays allowed, so a capital letter or a shifted symbol starts the label too.
        if key != "space"
            && let Some(text) = typed.filter(|t| t.chars().count() == 1)
            && !text.chars().any(char::is_control)
            && self.edgeless_type_over_mindmap_node(text, window, cx)
        {
            return Some(true);
        }
        if m.shift {
            return None;
        }
        match key {
            "e" => {
                self.edgeless_select_tool(EdgelessTool::Eraser, window, cx);
                Some(true)
            }
            "k" | "-" => {
                let note = self
                    .edgeless
                    .authoring
                    .single_selected()
                    .filter(|item| item.kind == SpatialItemKind::Note && !item.locked)?
                    .id
                    .clone();
                let slicer = &mut self.edgeless.authoring.note_slicer;
                *slicer = if slicer.as_deref() == Some(note.as_str()) {
                    None
                } else {
                    Some(note)
                };
                self.edgeless.authoring.hovered_note_slice = None;
                cx.notify();
                Some(true)
            }
            "[" | "]" => {
                let authoring = &self.edgeless.authoring;
                let movable = authoring
                    .painted_items
                    .iter()
                    .any(|item| authoring.selection.contains(&item.id) && !item.locked);
                if movable {
                    self.edgeless_step_reorder_selection(key == "]", cx);
                }
                Some(movable)
            }
            _ => None,
        }
    }

    /// Typing one character over one unlocked mind map node replaces its text with the
    /// character and edits it (`_bindToggleHand`).
    fn edgeless_type_over_mindmap_node(
        &mut self,
        text: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(id) = self
            .edgeless
            .authoring
            .single_selected()
            .filter(|item| item.in_mindmap && item.kind == SpatialItemKind::Shape && !item.locked)
            .map(|item| item.id.clone())
        else {
            return false;
        };
        if !self.edgeless_begin_inline_edit(&id, window, cx) {
            return false;
        }
        self.edgeless_label_edit(window, cx, |ed| {
            ed.select_all();
            ed.replace(None, text)
        });
        true
    }

    /// An arrow moves the selection to the next mind map node when it holds one, and otherwise
    /// nudges the unlocked selection by `1` (`10` with `Shift`) in one undo step.
    fn edgeless_arrow_key(&mut self, arrow: ArrowKey, shift: bool, cx: &mut Context<Self>) -> bool {
        let authoring = &self.edgeless.authoring;
        if authoring.selection.is_empty() {
            return false;
        }
        let selected = |item: &&SpatialItemInfo| authoring.selection.contains(&item.id);
        let node = authoring
            .painted_items
            .iter()
            .filter(selected)
            .find(|item| item.in_mindmap)
            .map(|item| item.id.clone());
        let locked = authoring
            .painted_items
            .iter()
            .filter(selected)
            .any(|item| item.locked);
        if let Some(node) = node {
            let target = self
                .snapshot
                .as_deref()
                .and_then(|snapshot| mindmap_of(snapshot, &node))
                .and_then(|mindmap| mindmap_arrow_target(mindmap, &node, arrow))
                .filter(|id| authoring.painted_items.iter().any(|item| &item.id == id));
            if let Some(target) = target {
                self.edgeless_set_selection([target], cx);
            }
            return true;
        }
        if locked {
            return true;
        }
        let initial = self.collect_drag_initials();
        if initial.is_empty() {
            return true;
        }
        let delta = arrow.delta(shift);
        let now_ms = self.now_ms(cx) as u64;
        let commit = self.page_mut().ok().and_then(|page| {
            page.structural_edit(now_ms, |page| -> DocResult {
                for item in &initial {
                    write_item_delta(page, item, delta, now_ms)?;
                }
                Ok(())
            })
            .ok()
            .flatten()
        });
        if let Some(commit) = commit {
            self.did_edgeless_doc_commit(commit, cx);
        }
        true
    }
}
