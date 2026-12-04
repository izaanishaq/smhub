//! PlaygroundView glue for the `overlay.embed_toolbar` actions on linked-doc, synced-doc,
//! external embed, and Page-mode `affine:surface-ref` blocks, including the `Inline` / `Card` /
//! `Embed` view conversions.

use blocksuite_editor::block_flow::{FlowKind, FlowLayout};
use blocksuite_editor::clipboard::sanitize::sanitize_url;
use blocksuite_playground_doc::{
    read::{BlockContent, BlockNode},
    schema::{BlockSpec, ParagraphType},
};
use ui::{Context, Window};
use y_octo::{Any, SessionValue, TextAttributes};

use crate::{PlaygroundView, directory::surface_ref_owner, edgeless::paste_convert::json_to_any};

use super::{
    BlockMenuAction, DocEdit, EmbedToolbarAction, OpenDocRequest, OverlayEvent, ReferenceOpenMode,
    find_parent,
};

/// The block that replaces an embed block when its view changes.
struct ViewConversion {
    spec: BlockSpec,
    /// Properties that `spec` does not carry, written after the block is added.
    props: Vec<(&'static str, Any)>,
    /// Inline mark that covers the whole text of a paragraph target.
    mark: Option<(&'static str, Any)>,
}

/// The conversion `action` applies to `node`, or `None` when the block does not support it.
fn view_conversion(node: &BlockNode, action: EmbedToolbarAction) -> Option<ViewConversion> {
    let params = node.props.get("prop:params").map(json_to_any);
    let doc_props = || -> Vec<(&'static str, Any)> {
        params.iter().map(|p| ("prop:params", p.clone())).collect()
    };
    match (&node.content, action) {
        (
            BlockContent::EmbedLinkedDoc {
                page_id, caption, ..
            },
            EmbedToolbarAction::ConvertToEmbed,
        ) => Some(ViewConversion {
            spec: BlockSpec::EmbedSyncedDoc {
                page_id: page_id.clone(),
                caption: caption.clone(),
            },
            props: doc_props(),
            mark: None,
        }),
        (BlockContent::EmbedSyncedDoc { page_id, caption }, EmbedToolbarAction::ConvertToCard) => {
            Some(ViewConversion {
                spec: BlockSpec::EmbedLinkedDoc {
                    page_id: page_id.clone(),
                    style: "horizontal".to_string(),
                    caption: caption.clone(),
                },
                props: doc_props(),
                mark: None,
            })
        }
        (
            BlockContent::EmbedLinkedDoc { page_id, .. }
            | BlockContent::EmbedSyncedDoc { page_id, .. },
            EmbedToolbarAction::ConvertToInline,
        ) => {
            let mut reference = vec![
                ("type".to_string(), Any::String("LinkedPage".to_string())),
                ("pageId".to_string(), Any::String(page_id.clone())),
            ];
            reference.extend(params.map(|p| ("params".to_string(), p)));
            Some(ViewConversion {
                spec: BlockSpec::Paragraph {
                    paragraph_type: ParagraphType::Text,
                    text: " ".to_string(),
                },
                props: Vec::new(),
                mark: Some((
                    "reference",
                    Any::Object(Box::new(reference.into_iter().collect())),
                )),
            })
        }
        (
            BlockContent::ExternalEmbed {
                url,
                title,
                description,
                caption,
                ..
            },
            EmbedToolbarAction::ConvertToCard | EmbedToolbarAction::ConvertToInline,
        ) => {
            let url = sanitize_url(url).filter(|u| !u.starts_with('#'))?;
            if action == EmbedToolbarAction::ConvertToCard {
                return Some(ViewConversion {
                    spec: BlockSpec::Bookmark {
                        url,
                        title: title.clone(),
                        description: description.clone(),
                    },
                    props: (!caption.is_empty())
                        .then(|| ("prop:caption", Any::String(caption.clone())))
                        .into_iter()
                        .collect(),
                    mark: None,
                });
            }
            let label = title
                .clone()
                .filter(|t| !t.is_empty())
                .unwrap_or_else(|| url.clone());
            Some(ViewConversion {
                spec: BlockSpec::Paragraph {
                    paragraph_type: ParagraphType::Text,
                    text: label,
                },
                props: Vec::new(),
                mark: Some(("link", Any::String(url))),
            })
        }
        _ => None,
    }
}

impl PlaygroundView {
    /// The `affine:surface-ref` block whose toolbar shows: the single selected one, else the
    /// one under a desktop pointer for `500 ms`.
    pub(super) fn shown_surface_ref_block_id<'a>(&self, layout: &'a FlowLayout) -> Option<&'a str> {
        let selected = (self.editor.selection.is_none() && self.editor.block_selection.len() == 1)
            .then(|| self.editor.block_selection[0].clone());
        selected
            .or_else(|| self.overlays.surface_ref_hover.active_target().cloned())
            .and_then(|id| layout.block(&id))
            .filter(|b| matches!(b.body.kind, FlowKind::SurfaceRef))
            .map(|b| b.block_id.as_str())
    }

    /// The request that opens the whiteboard element of a surface reference in Edgeless, in the
    /// document that holds it (`surface-ref-block.ts` `open`): the element goes in `elementIds`.
    /// `None` when no document holds the element.
    fn surface_ref_open_request(
        &self,
        reference: &str,
        open_mode: ReferenceOpenMode,
    ) -> Option<OpenDocRequest> {
        let snapshot = self.snapshot.as_deref()?;
        let owner = surface_ref_owner(snapshot, Some(self.doc_directory()), reference)?;
        Some(OpenDocRequest {
            doc_id: owner.doc_id.clone(),
            mode: Some(crate::directory::EditorDocMode::Edgeless),
            block_ids: Vec::new(),
            element_ids: vec![reference.to_string()],
            open_mode,
        })
    }

    /// `Copy original link` (AFFiNE `copy-link-to-surface-ref`): the Edgeless link of this
    /// document with the target in `blockIds` when it is a block, else in `elementIds`. `None`
    /// when no document holds the target.
    fn surface_ref_original_link(&self, reference: &str) -> Option<String> {
        let snapshot = self.snapshot.as_deref()?;
        let owner = surface_ref_owner(snapshot, Some(self.doc_directory()), reference)?;
        let ids = vec![reference.to_string()];
        let (block_ids, element_ids) = if owner.block(reference).is_some() {
            (ids, Vec::new())
        } else {
            (Vec::new(), ids)
        };
        Some(self.workspace_link_url(&snapshot.doc_id, Some("edgeless"), &block_ids, &element_ids))
    }

    fn run_surface_ref_toolbar_action(
        &mut self,
        reference: &str,
        action: EmbedToolbarAction,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let open_mode = match action {
            EmbedToolbarAction::Open => ReferenceOpenMode::ActiveView,
            EmbedToolbarAction::OpenInNewTab => ReferenceOpenMode::NewTab,
            EmbedToolbarAction::OpenInSplitView => ReferenceOpenMode::SplitView,
            EmbedToolbarAction::OpenInCenterPeek => ReferenceOpenMode::CenterPeek,
            EmbedToolbarAction::CopyOriginalLink => {
                self.overlays.close_block_submenu();
                if let Some(url) = self.surface_ref_original_link(reference) {
                    cx.write_to_clipboard(ui::ClipboardItem::new_string(url));
                    self.show_timed_context_toast("Copied link to clipboard", cx);
                }
                cx.notify();
                return;
            }
            _ => return,
        };
        self.overlays.close_block_submenu();
        let Some(req) = self.surface_ref_open_request(reference, open_mode) else {
            return;
        };
        let local = self.page_id.as_deref() == Some(req.doc_id.as_str());
        if self.has_open_doc_handler() || !local {
            self.dispatch_open_doc_request(req, window, cx);
        } else if open_mode == ReferenceOpenMode::ActiveView {
            // Without a host shell, `Open in edgeless` switches this view to the whiteboard and
            // selects the element.
            self.dispatch_overlay_event(
                OverlayEvent::JumpToSurfaceRef {
                    reference: reference.to_string(),
                },
                window,
                cx,
            );
            self.edgeless_set_selection([reference.to_string()], cx);
        }
    }

    pub(super) fn run_embed_toolbar_action(
        &mut self,
        block_id: &str,
        action: EmbedToolbarAction,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(node) = self
            .snapshot
            .as_ref()
            .and_then(|s| s.block(block_id))
            .cloned()
        else {
            return;
        };
        if let BlockContent::SurfaceRef { reference, .. } = &node.content
            && matches!(
                action,
                EmbedToolbarAction::Open
                    | EmbedToolbarAction::OpenInNewTab
                    | EmbedToolbarAction::OpenInSplitView
                    | EmbedToolbarAction::OpenInCenterPeek
                    | EmbedToolbarAction::CopyOriginalLink
            )
        {
            self.run_surface_ref_toolbar_action(reference, action, window, cx);
            return;
        }
        match action {
            EmbedToolbarAction::CopyOriginalLink => {}
            EmbedToolbarAction::ToggleOpenMenu => {
                self.overlays.toggle_embed_open_menu(block_id);
                cx.notify();
            }
            EmbedToolbarAction::OpenViewMenu => {
                self.overlays.open_embed_view_menu(block_id);
                cx.notify();
            }
            EmbedToolbarAction::Open => match &node.content {
                BlockContent::EmbedLinkedDoc { page_id, .. }
                | BlockContent::EmbedSyncedDoc { page_id, .. } => {
                    self.overlays.close_block_submenu();
                    let req = super::open_doc_request_from_json_params(
                        page_id.clone(),
                        super::ReferenceOpenMode::ActiveView,
                        node.props.get("prop:params"),
                    );
                    self.dispatch_open_doc_request(req, window, cx);
                }
                BlockContent::ExternalEmbed { url, .. } => {
                    if let Some(clean) = sanitize_url(url).filter(|u| !u.starts_with('#')) {
                        self.last_opened_link_url = Some(clean.clone());
                        cx.open_url(&clean);
                        cx.notify();
                    }
                }
                _ => {}
            },
            EmbedToolbarAction::OpenInNewTab
            | EmbedToolbarAction::OpenInSplitView
            | EmbedToolbarAction::OpenInCenterPeek => {
                let open_mode = match action {
                    EmbedToolbarAction::OpenInNewTab => {
                        if self.is_touch_host() {
                            return;
                        }
                        super::ReferenceOpenMode::NewTab
                    }
                    EmbedToolbarAction::OpenInSplitView => {
                        if self.is_touch_host() || f32::from(window.viewport_size().width) < 640.0 {
                            return;
                        }
                        super::ReferenceOpenMode::SplitView
                    }
                    EmbedToolbarAction::OpenInCenterPeek => {
                        if self.is_touch_host() {
                            return;
                        }
                        super::ReferenceOpenMode::CenterPeek
                    }
                    _ => return,
                };
                if let BlockContent::EmbedLinkedDoc { page_id, .. }
                | BlockContent::EmbedSyncedDoc { page_id, .. } = &node.content
                {
                    self.overlays.close_block_submenu();
                    let req = super::open_doc_request_from_json_params(
                        page_id.clone(),
                        open_mode,
                        node.props.get("prop:params"),
                    );
                    self.dispatch_open_doc_request(req, window, cx);
                }
            }
            EmbedToolbarAction::Caption => {
                if !self.page_readonly {
                    self.dispatch_overlay_event(
                        OverlayEvent::EditCaption {
                            block_id: block_id.to_string(),
                        },
                        window,
                        cx,
                    );
                }
            }
            EmbedToolbarAction::SetStyle(style) => {
                if self.page_readonly {
                    return;
                }
                let _ = self.run_overlay_edit(
                    DocEdit::SetProp {
                        block_id: block_id.to_string(),
                        key: "prop:style",
                        value: Any::String(style.wire_value().to_string()),
                    },
                    window,
                    cx,
                );
            }
            EmbedToolbarAction::Copy => {
                let _ = self.execute_block_menu_action(block_id, BlockMenuAction::Copy, window, cx);
            }
            EmbedToolbarAction::Duplicate => {
                let _ = self.execute_block_menu_action(
                    block_id,
                    BlockMenuAction::Duplicate,
                    window,
                    cx,
                );
            }
            EmbedToolbarAction::Delete => {
                let _ =
                    self.execute_block_menu_action(block_id, BlockMenuAction::Delete, window, cx);
            }
            EmbedToolbarAction::ConvertToInline
            | EmbedToolbarAction::ConvertToCard
            | EmbedToolbarAction::ConvertToEmbed => {
                if !self.page_readonly
                    && let Some(conversion) = view_conversion(&node, action)
                {
                    self.replace_embed_block(block_id, conversion, window, cx);
                }
            }
        }
    }

    /// Replace `block_id` with the block of `conversion` at the same place in one undo step,
    /// and select the new block.
    fn replace_embed_block(
        &mut self,
        block_id: &str,
        conversion: ViewConversion,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some((parent_id, slot)) = self
            .snapshot
            .as_ref()
            .and_then(|s| s.root.as_ref())
            .and_then(|root| find_parent(root, block_id))
            .map(|(parent, slot)| (parent.id.clone(), slot as u64))
        else {
            return;
        };
        let fresh = self.fresh_block_id();
        let now = self.now_ms(cx) as u64;
        let before = self.selection_snapshot();
        let Ok(page) = self.page_mut() else {
            return;
        };
        let ViewConversion { spec, props, mark } = conversion;
        let text_len = match &spec {
            BlockSpec::Paragraph { text, .. } => text.encode_utf16().count() as u64,
            _ => 0,
        };
        let result = page.structural_edit(now, |page| {
            page.add_block(&fresh, spec, Some(&parent_id), Some(slot + 1), now)?;
            for (key, value) in props {
                page.set_block_prop(&fresh, key, SessionValue::Any(value), now)?;
            }
            if let Some((name, value)) = mark {
                page.format_text(
                    &fresh,
                    "prop:text",
                    0,
                    text_len,
                    TextAttributes::from([(name.to_string(), value)]),
                    now,
                )?;
            }
            page.delete_block_subtree(&parent_id, block_id, now)?;
            Ok(())
        });
        let commit = match result {
            Ok(commit) => commit,
            Err(error) => {
                eprintln!("embed view conversion: {error}");
                return;
            }
        };
        if commit.is_none() {
            return;
        }
        if let Some(before) = before {
            let _ = page.set_undo_selection_snapshot(before);
        }
        self.editor.last_typing = None;
        self.did_edit(commit, None, window, cx);
        self.set_block_selection(vec![fresh], false, window, cx);
    }
}

#[cfg(test)]
mod tests {
    use std::{collections::BTreeSet, time::Duration};

    use blocksuite_playground_doc::schema::{BlockSpec, ParagraphType};
    use ui::{
        MouseMoveEvent, Pixels, PlatformInput, Point, TouchEvent, TouchId, TouchPhase, point, px,
    };

    use crate::{
        HOME_PAGE_ID, PlaygroundMode, PlaygroundOptions,
        block_flow::FormFactor,
        overlays::{
            OverlayEvent,
            tests::{Session, element, open_with_options},
        },
        room_client::DocState,
    };

    const OPEN: &str = "overlay.embed_toolbar.open";

    /// A page with a frame on the canvas and a Page surface reference to it.
    fn surface_ref_page(width: u32, height: u32, form_factor: FormFactor) -> Session {
        let session = open_with_options(
            width,
            height,
            PlaygroundOptions {
                form_factor,
                ..PlaygroundOptions::default()
            },
        );
        let mut state = DocState::new("surface-ref", 95).unwrap();
        state
            .workspace
            .create_page(HOME_PAGE_ID, "Board notes", 1)
            .unwrap();
        let page = state.workspace.page_mut(HOME_PAGE_ID).unwrap();
        for (id, parent, spec) in [
            (
                "root",
                None,
                BlockSpec::Page {
                    title: "Board notes".into(),
                },
            ),
            ("surface", Some("root"), BlockSpec::Surface),
            (
                "frame-a",
                Some("surface"),
                BlockSpec::Frame {
                    title: "Plan".into(),
                    xywh: Some("[0,0,400,300]".into()),
                    presentation_index: Some("a0".into()),
                },
            ),
            (
                "note",
                Some("root"),
                BlockSpec::Note {
                    xywh: Some("[0,400,800,600]".into()),
                },
            ),
            (
                "intro",
                Some("note"),
                BlockSpec::Paragraph {
                    paragraph_type: ParagraphType::Text,
                    text: "Intro".into(),
                },
            ),
            (
                "sr",
                Some("note"),
                BlockSpec::SurfaceRef {
                    reference: "frame-a".into(),
                    ref_flavour: "affine:frame".into(),
                    caption: String::new(),
                },
            ),
        ] {
            page.add_block(id, spec, parent, None, 2).unwrap();
        }
        session.view(|view, cx| view.set_document(state, cx));
        session.settle();
        session
    }

    fn center(session: &Session, id: &str) -> Point<Pixels> {
        let bounds = element(&session.frame(), id).bounds;
        point(
            px(bounds.x + bounds.width * 0.5),
            px(bounds.y + bounds.height * 0.5),
        )
    }

    fn move_to(session: &Session, position: Point<Pixels>) {
        session
            .headless
            .dispatch_input(PlatformInput::MouseMove(MouseMoveEvent {
                position,
                ..Default::default()
            }));
        session.platform.run_until_parked();
        session.frame();
    }

    fn evidence(session: &Session, file: &str) {
        let Some(dir) = std::env::var_os("DESKTOP_REFERENCE_EVIDENCE") else {
            return;
        };
        let dir = std::path::PathBuf::from(dir);
        std::fs::create_dir_all(&dir).unwrap();
        let image = session.app.update(|cx| {
            session
                .window
                .update(cx, |_, window, _| window.render_to_image().unwrap())
                .unwrap()
        });
        image.save(dir.join(file)).unwrap();
    }

    fn wait(session: &Session, ms: u64) {
        session.platform.advance_clock(Duration::from_millis(ms));
        session.platform.run_until_parked();
    }

    fn opened_frame_in_edgeless(session: &Session) {
        session.settle();
        session.view(|view, _| {
            assert_eq!(view.mode, PlaygroundMode::Edgeless);
            assert_eq!(
                view.edgeless_selection(),
                &BTreeSet::from(["frame-a".to_string()])
            );
        });
    }

    #[test]
    fn surface_ref_toolbar_without_target_keeps_copy_caption_and_delete() {
        let session = surface_ref_page(1280, 800, FormFactor::Desktop);
        session.view(|view, cx| {
            view.edit_document(cx, |doc| {
                let page = doc.workspace.page_mut(HOME_PAGE_ID).unwrap();
                page.delete_block_subtree("surface", "frame-a", 3).unwrap();
            });
        });
        session.overlay(OverlayEvent::SelectBlock("sr".into()));
        let frame = session.settle();
        for id in ["copy", "caption", "more"] {
            assert!(
                frame
                    .elements
                    .contains_key(&format!("overlay.embed_toolbar.{id}"))
            );
        }
        for id in ["title", "open"] {
            assert!(
                !frame
                    .elements
                    .contains_key(&format!("overlay.embed_toolbar.{id}"))
            );
        }
        session.click(&frame, "overlay.embed_toolbar.more");
        session.settle();
        evidence(&session, "surface-ref-missing-target-menu.png");
        let menu = session.settle();
        assert!(
            !menu
                .elements
                .contains_key("overlay.embed_toolbar.more.copy_link")
        );
        session.click(&menu, "overlay.embed_toolbar.more.delete");
        session.view(|view, _| {
            assert!(view.page_snapshot().unwrap().block("sr").is_none());
        });
    }

    #[test]
    fn read_only_click_selects_surface_ref_and_stays_on_the_page_without_writes() {
        let session = surface_ref_page(1280, 800, FormFactor::Desktop);
        session.view(|view, cx| view.set_page_readonly(true, cx));
        let before = session.written();
        session.click(&session.settle(), "page.block.sr");
        session.settle();
        session.view(|view, _| {
            assert_eq!(view.mode, PlaygroundMode::Page);
            assert_eq!(view.editor.block_selection, ["sr"]);
        });
        assert_eq!(session.written(), before);
    }

    #[test]
    fn touch_tap_selects_surface_ref_and_opens_its_frame_in_edgeless() {
        let session = surface_ref_page(390, 844, FormFactor::Phone);
        let tap = |position: Point<Pixels>| {
            for phase in [TouchPhase::Started, TouchPhase::Ended] {
                session
                    .headless
                    .dispatch_input(PlatformInput::Touch(TouchEvent {
                        id: TouchId(1),
                        phase,
                        position,
                        ..TouchEvent::default()
                    }));
                session.platform.run_until_parked();
            }
            session.settle()
        };
        let frame = tap(center(&session, "page.block.sr"));
        session.view(|view, _| assert_eq!(view.editor.block_selection, ["sr"]));
        let open = element(&frame, OPEN).bounds;
        evidence(&session, "surface-ref-touch-390x844.png");
        assert!(open.width >= 44.0 && open.height >= 44.0, "{open:?}");
        tap(center(&session, OPEN));
        opened_frame_in_edgeless(&session);
    }

    #[test]
    fn desktop_hover_shows_surface_ref_toolbar_and_keeps_it_across_the_bridge() {
        let session = surface_ref_page(1280, 800, FormFactor::Desktop);
        let card = center(&session, "page.block.sr");
        let away = point(px(20.0), px(780.0));
        let shown = |session: &Session| session.frame().elements.contains_key(OPEN);

        move_to(&session, card);
        wait(&session, 499);
        assert!(!shown(&session), "the toolbar waits 500 ms");
        wait(&session, 1);
        assert!(shown(&session), "the toolbar shows after 500 ms");
        evidence(&session, "surface-ref-hover-toolbar.png");
        session.view(|view, _| assert!(view.editor.block_selection.is_empty()));

        move_to(&session, away);
        wait(&session, 250);
        assert!(!shown(&session), "leaving the card hides the toolbar");

        move_to(&session, card);
        wait(&session, 500);
        let open = center(&session, OPEN);
        move_to(&session, open);
        wait(&session, 300);
        assert!(
            shown(&session),
            "the toolbar keeps showing under the pointer"
        );
        session.headless.simulate_click(open);
        session.platform.run_until_parked();
        opened_frame_in_edgeless(&session);
    }

    #[test]
    fn hover_toolbar_stays_while_the_pointer_crosses_the_bridge_to_more_and_deletes() {
        let session = surface_ref_page(1280, 800, FormFactor::Desktop);
        let card = element(&session.frame(), "page.block.sr").bounds;
        move_to(
            &session,
            point(px(card.x + card.width * 0.5), px(card.y + 4.0)),
        );
        wait(&session, 500);
        let more = center(&session, "overlay.embed_toolbar.more");
        let (x, top) = (f32::from(more.x), f32::from(more.y).ceil() as i32);
        for y in (top..=(card.y + 4.0) as i32).rev() {
            move_to(&session, point(px(x), px(y as f32)));
            let frame = session.frame();
            assert!(
                frame.elements.contains_key("overlay.embed_toolbar.more"),
                "the toolbar hides at y = {y}"
            );
        }
        let frame = session.frame();
        session.click(&frame, "overlay.embed_toolbar.more");
        let menu = session.frame();
        assert!(
            menu.elements
                .contains_key("overlay.embed_toolbar.more_menu")
        );
        move_to(
            &session,
            center(&session, "overlay.embed_toolbar.more.delete"),
        );
        session.click(&session.frame(), "overlay.embed_toolbar.more.delete");
        session.view(|view, _| {
            assert!(view.page_snapshot().unwrap().block("sr").is_none());
        });
    }
}
