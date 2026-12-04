//! Canvas tools that act on one press or one key: the eraser release, mind map placement, the
//! linked document picker, and the shared move of items by a world delta.

use std::collections::BTreeSet;

use blocksuite_playground_doc::{
    DocError, DocResult,
    fractional_index::generate_key_between,
    read::MindmapStyle,
    schema::{
        BlockSpec, ConnectorEndpointSpec, MindmapNodeSpec, SurfaceElementSpec, map_array_any,
    },
    session::PageDocSession,
};
use ui::{AnyElement, Context, Pixels, Size, Window, prelude::*};
use y_octo::{Any, SessionValue};

use crate::{PlaygroundView, block_flow::FlowRect, directory::DocQueryRequest, theme::Palette};

use super::{
    DragItemInitial, EdgelessLinkPickerHost, EdgelessTool, LINK_PICKER_LIMIT, LinkPicker,
    SpatialItemKind, build_link_picker, next_index_after, next_spatial_index,
};

/// `EMBED_CARD_WIDTH.vertical` × `EMBED_CARD_HEIGHT.vertical`.
const LINKED_CARD_SIZE: (f64, f64) = (364.0, 390.0);

/// Write `item` moved by `(dx, dy)`: blocks and plain elements move their frame, a connector
/// moves its free ends and its label, and a group follows its members.
pub(in crate::edgeless) fn write_item_delta(
    page: &mut PageDocSession,
    item: &DragItemInitial,
    (dx, dy): (f64, f64),
    now_ms: u64,
) -> DocResult {
    let r = item.rect;
    let xywh = [
        f64::from(r.x) + dx,
        f64::from(r.y) + dy,
        f64::from(r.w),
        f64::from(r.h),
    ];
    if item.kind.is_block() {
        return page.set_block_xywh(&item.id, xywh, now_ms).map(drop);
    }
    let Some(surface_id) = &item.surface_id else {
        return Ok(());
    };
    match item.kind {
        SpatialItemKind::Group => Ok(()),
        SpatialItemKind::Connector => {
            for (field, end) in [
                ("source", &item.connector_source),
                ("target", &item.connector_target),
            ] {
                if let Some((None, Some([x, y]))) = end {
                    let point = ConnectorEndpointSpec::point(x + dx, y + dy).to_any();
                    page.set_surface_element_field(
                        surface_id,
                        &item.id,
                        field,
                        SessionValue::Any(point),
                        now_ms,
                    )?;
                }
            }
            if let Some([lx, ly, lw, lh]) = item.connector_label_xywh {
                let label = [lx + dx, ly + dy, lw, lh].map(|v| Any::Float64(v.into()));
                page.set_surface_element_field(
                    surface_id,
                    &item.id,
                    "labelXYWH",
                    SessionValue::Any(map_array_any(label.to_vec())),
                    now_ms,
                )?;
            }
            Ok(())
        }
        _ => page
            .set_surface_element_field(
                surface_id,
                &item.id,
                "xywh",
                SessionValue::Any(Any::String(PageDocSession::format_xywh(xywh))),
                now_ms,
            )
            .map(drop),
    }
}

/// Lay the open link picker over the element toolbar and add its rectangle to the hit boxes
/// that keep canvas presses away.
pub(in crate::edgeless) fn with_link_picker(
    toolbar: Option<(AnyElement, Vec<FlowRect>)>,
    picker: Option<(AnyElement, FlowRect)>,
) -> Option<(AnyElement, Vec<FlowRect>)> {
    let Some((picker, rect)) = picker else {
        return toolbar;
    };
    let (toolbar, mut hitboxes) = toolbar.map_or((None, Vec::new()), |(el, hit)| (Some(el), hit));
    hitboxes.push(rect);
    let layer = ui::div()
        .absolute()
        .inset_0()
        .children(toolbar)
        .child(picker)
        .into_any_element();
    Some((layer, hitboxes))
}

impl PlaygroundView {
    /// Release of an eraser drag: delete what it crossed in one undo step.
    pub(in crate::edgeless) fn edgeless_commit_erase(
        &mut self,
        targets: Vec<String>,
        cx: &mut Context<Self>,
    ) {
        let targets: BTreeSet<String> = targets.into_iter().collect();
        self.edgeless_delete_ids(&targets, cx);
        self.edgeless
            .authoring
            .selection
            .retain(|id| !targets.contains(id));
        cx.notify();
    }

    /// Place the `0.27.5` toolbar mind map (`getMindmapRender`): a `Mind Map` root and three
    /// `Text` children, the root centered on the press, in one undo step. The root becomes the
    /// selection and the tool goes back to Select.
    pub(super) fn edgeless_place_mindmap(
        &mut self,
        style: MindmapStyle,
        (wx, wy): (f32, f32),
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.is_edgeless_write_readonly() {
            return;
        }
        let (x, center_y) = (f64::from(wx), f64::from(wy));
        let ids: [String; 5] = std::array::from_fn(|_| self.fresh_block_id());
        let Ok(first_index) = self
            .snapshot
            .as_deref()
            .map_or_else(|| next_index_after(None), next_spatial_index)
        else {
            return;
        };
        let now = self.now_ms(cx) as u64;
        let Ok(page) = self.page_mut() else {
            return;
        };
        let [mindmap_id, root_id, c1, c2, c3] = &ids;
        let edit = |page: &mut PageDocSession| -> DocResult {
            let surface = page.ensure_surface_block(now)?;
            let key = |prev: Option<&str>| {
                generate_key_between(prev, None).map_err(DocError::InvalidState)
            };
            let mut index = first_index.clone();
            let child_x = x + 145.0 + 300.0;
            let nodes = [
                (root_id, [x, center_y - 25.0, 145.0, 50.0], "Mind Map", 11),
                (
                    c1,
                    [child_x, center_y - 17.5 - 50.0, 80.0, 35.0],
                    "Text",
                    13,
                ),
                (c2, [child_x, center_y - 17.5, 80.0, 35.0], "Text", 17),
                (
                    c3,
                    [child_x, center_y - 17.5 + 50.0, 80.0, 35.0],
                    "Text",
                    19,
                ),
            ];
            for (id, xywh, label, seed) in nodes {
                page.add_surface_element(
                    &surface,
                    id.as_str(),
                    &index,
                    SurfaceElementSpec::Shape {
                        shape_type: "rect".into(),
                        xywh: PageDocSession::format_xywh(xywh),
                        seed,
                        filled: true,
                        text: Some(label.into()),
                    },
                    now,
                )?;
                index = key(Some(&index))?;
            }
            let k0 = key(None)?;
            let k1 = key(Some(&k0))?;
            let k2 = key(Some(&k1))?;
            let node = |id: &String, index: &String, parent: Option<&String>| {
                let spec = MindmapNodeSpec {
                    index: index.clone(),
                    parent: parent.cloned(),
                    collapsed: false,
                };
                (id.clone(), spec)
            };
            page.add_surface_element(
                &surface,
                mindmap_id.as_str(),
                &index,
                SurfaceElementSpec::Mindmap {
                    seed: 23,
                    layout_type: 0,
                    style: style as i32,
                    children: vec![
                        node(root_id, &k0, None),
                        node(c1, &k0, Some(root_id)),
                        node(c2, &k1, Some(root_id)),
                        node(c3, &k2, Some(root_id)),
                    ],
                },
                now,
            )
            .map(drop)
        };
        if let Ok(Some(commit)) = page.structural_edit(now, edit) {
            self.did_edgeless_doc_commit(commit, cx);
            self.edgeless.authoring.selection = BTreeSet::from([root_id.clone()]);
        }
        self.edgeless_select_tool(EdgelessTool::Select, window, cx);
    }

    /// Open the linked document picker (`Link` tool or the canvas `@` key).
    pub(in crate::edgeless) fn edgeless_open_link_picker(&mut self, cx: &mut Context<Self>) {
        if self.is_edgeless_write_readonly() {
            return;
        }
        self.dismiss_edgeless_element_popovers();
        self.edgeless.authoring.link_picker = Some(LinkPicker::default());
        self.edgeless_query_link_picker(cx);
    }

    /// Run the picker filter again through the document directory, leaving out this document.
    pub(super) fn edgeless_query_link_picker(&mut self, cx: &mut Context<Self>) {
        let Some(query) = self
            .edgeless
            .authoring
            .link_picker
            .as_ref()
            .map(|p| p.query.clone())
        else {
            return;
        };
        let current = self.page_id.clone();
        let docs = self
            .query_linked_docs(&DocQueryRequest::new(query, LINK_PICKER_LIMIT + 1))
            .map(|page| page.items)
            .unwrap_or_default()
            .into_iter()
            .filter(|m| current.as_deref() != Some(m.doc.id.as_str()))
            .take(LINK_PICKER_LIMIT)
            .map(|m| (m.doc.id.as_str().to_owned(), m.doc.title))
            .collect();
        if let Some(picker) = self.edgeless.authoring.link_picker.as_mut() {
            picker.docs = docs;
            picker.selected = 0;
        }
        cx.notify();
    }

    /// The open picker and its screen rectangle, for the canvas controls layer.
    pub(in crate::edgeless) fn edgeless_link_picker_layer(
        &self,
        viewport: Size<Pixels>,
        palette: &Palette,
        cx: &mut Context<Self>,
    ) -> Option<(AnyElement, FlowRect)> {
        let picker = self.edgeless.authoring.link_picker.as_ref()?;
        Some(build_link_picker(
            picker,
            f32::from(viewport.width),
            palette,
            self.theme,
            cx,
        ))
    }
}

impl EdgelessLinkPickerHost for PlaygroundView {
    /// Insert a `vertical` `affine:embed-linked-doc` card for the row at the viewport center
    /// (`insertEmbedCard`) in one undo step, select it, and close the picker.
    fn edgeless_link_picker_choose(&mut self, row: usize, _: &mut Window, cx: &mut Context<Self>) {
        let Some(picker) = self.edgeless.authoring.link_picker.take() else {
            return;
        };
        let Some((doc_id, _)) = picker.docs.get(row).cloned() else {
            cx.notify();
            return;
        };
        let (vp_w, vp_h) = self.edgeless_viewport_size();
        let visible = self
            .edgeless
            .camera
            .visible_world_bounds(ui::size(ui::px(vp_w), ui::px(vp_h)));
        let (cx_w, cy_w) = visible.center();
        let (w, h) = LINKED_CARD_SIZE;
        let xywh = [f64::from(cx_w) - w / 2.0, f64::from(cy_w) - h / 2.0, w, h];
        let Ok(index) = self
            .snapshot
            .as_deref()
            .map_or_else(|| next_index_after(None), next_spatial_index)
        else {
            return;
        };
        let card = self.fresh_block_id();
        let now = self.now_ms(cx) as u64;
        let Ok(page) = self.page_mut() else {
            return;
        };
        let edit = |page: &mut PageDocSession| -> DocResult {
            let surface = page.ensure_surface_block(now)?;
            page.add_block(
                &card,
                BlockSpec::EmbedLinkedDoc {
                    page_id: doc_id.clone(),
                    style: "vertical".into(),
                    caption: String::new(),
                },
                Some(&surface),
                None,
                now,
            )?;
            page.set_block_xywh(&card, xywh, now)?;
            page.set_block_index(&card, &index, now).map(drop)
        };
        if let Ok(Some(commit)) = page.structural_edit(now, edit) {
            self.did_edgeless_doc_commit(commit, cx);
            self.edgeless.authoring.selection = BTreeSet::from([card]);
        }
        cx.notify();
    }
}
