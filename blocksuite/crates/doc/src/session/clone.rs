//! Recursive body-block subtree cloning from a template `PageDocSession`.

use std::collections::HashMap;

use y_octo::{Any, SessionCommit, SessionReadValue, SessionValue, TypePath, TypeTarget};

use crate::{DocError, DocResult, read::BlockNode};

use super::{PageDocSession, SelectionSnapshot, block_target};

#[derive(Clone)]
struct ClonedBlock {
    id: String,
    entries: Vec<(String, SessionValue)>,
    children: Vec<ClonedBlock>,
}

fn clone_read_value(
    page: &PageDocSession,
    val: &SessionReadValue,
    remap_keys: Option<&HashMap<String, String>>,
) -> DocResult<SessionValue> {
    match val {
        SessionReadValue::Any(any) => match (any, remap_keys) {
            (Any::Object(obj), Some(id_map)) => Ok(SessionValue::Any(Any::Object(Box::new(
                obj.iter()
                    .map(|(k, v)| {
                        (
                            id_map.get(k).cloned().unwrap_or_else(|| k.clone()),
                            v.clone(),
                        )
                    })
                    .collect(),
            )))),
            _ => Ok(SessionValue::Any(any.clone())),
        },
        SessionReadValue::Text(id) => Ok(SessionValue::Text(
            page.inner()
                .read_text_delta(&TypeTarget::Identity(id.clone()))?,
        )),
        SessionReadValue::Array(id) => {
            let items = page.inner().read_array(&TypeTarget::Identity(id.clone()))?;
            let mut out = Vec::with_capacity(items.len());
            for item in &items {
                out.push(clone_read_value(page, item, None)?);
            }
            Ok(SessionValue::Array(out))
        }
        SessionReadValue::Map(id) => {
            let entries = page.inner().read_map(&TypeTarget::Identity(id.clone()))?;
            let mut out = Vec::with_capacity(entries.len());
            for (k, v) in &entries {
                let next_k = remap_keys
                    .and_then(|map| map.get(k))
                    .cloned()
                    .unwrap_or_else(|| k.clone());
                out.push((next_k, clone_read_value(page, v, None)?));
            }
            Ok(SessionValue::Map(out))
        }
        _ => Ok(SessionValue::Any(Any::Null)),
    }
}

fn read_cloned_subtree(
    source: &PageDocSession,
    node: &BlockNode,
    id_map: &HashMap<String, String>,
) -> DocResult<ClonedBlock> {
    let new_id = id_map
        .get(&node.id)
        .cloned()
        .ok_or_else(|| DocError::InvalidState(format!("missing mapped id for {}", node.id)))?;
    let raw_entries = source.inner().read_map(&block_target(&node.id))?;
    let mut entries = Vec::with_capacity(raw_entries.len());
    for (k, v) in raw_entries {
        if k == "sys:id" {
            entries.push((k, SessionValue::Any(Any::String(new_id.clone()))));
        } else if k == "sys:children" {
            continue;
        } else if k == "prop:cells" || k == "prop:childElementIds" {
            entries.push((k, clone_read_value(source, &v, Some(id_map))?));
        } else {
            entries.push((k, clone_read_value(source, &v, None)?));
        }
    }
    let mut children = Vec::with_capacity(node.children.len());
    for child in &node.children {
        children.push(read_cloned_subtree(source, child, id_map)?);
    }
    Ok(ClonedBlock {
        id: new_id,
        entries,
        children,
    })
}

fn write_cloned_subtree(
    page: &mut PageDocSession,
    blocks_target: &TypeTarget,
    node: ClonedBlock,
) -> DocResult<String> {
    let mut child_ids = Vec::with_capacity(node.children.len());
    for child in node.children {
        let cid = write_cloned_subtree(page, blocks_target, child)?;
        child_ids.push(SessionValue::Any(Any::String(cid)));
    }
    let mut entries = node.entries;
    entries.push(("sys:children".to_string(), SessionValue::Array(child_ids)));
    page.session
        .map_set(blocks_target, node.id.clone(), SessionValue::Map(entries))?;
    Ok(node.id)
}

impl PageDocSession {
    /// Replace all child block subtrees under this page's `affine:page` root with deep copies of
    /// `source`'s body subtrees, allocating fresh block IDs while preserving this page's root title.
    pub fn clone_body_blocks_from(
        &mut self,
        source: &PageDocSession,
        fresh_id: &mut impl FnMut() -> String,
        now_ms: u64,
    ) -> DocResult<Option<SessionCommit<SelectionSnapshot>>> {
        let source_snap = source.read_page_snapshot()?;
        let Some(source_root) = source_snap.root.as_ref() else {
            return Ok(None);
        };
        if source_root.children.is_empty() {
            return Ok(None);
        }
        let target_snap = self.read_page_snapshot()?;
        let Some(target_root) = target_snap.root.as_ref() else {
            return Err(DocError::InvalidState(
                "target page has no root block".into(),
            ));
        };
        let target_root_id = target_root.id.clone();
        let existing_children: Vec<String> =
            target_root.children.iter().map(|c| c.id.clone()).collect();

        let mut id_map = HashMap::new();
        for child in &source_root.children {
            for node in child.walk() {
                id_map.insert(node.id.clone(), fresh_id());
            }
        }
        let mut cloned_roots = Vec::with_capacity(source_root.children.len());
        for child in &source_root.children {
            cloned_roots.push(read_cloned_subtree(source, child, &id_map)?);
        }

        for child_id in existing_children {
            self.delete_block_subtree(&target_root_id, &child_id, now_ms)?;
        }

        self.structural_edit(now_ms, move |page| {
            let blocks_target = TypeTarget::Path(TypePath::root("blocks"));
            let root_children_target = TypeTarget::Path(
                TypePath::root("blocks")
                    .key(&target_root_id)
                    .key("sys:children"),
            );
            let mut root_ids = Vec::with_capacity(cloned_roots.len());
            for node in cloned_roots {
                let id = write_cloned_subtree(page, &blocks_target, node)?;
                root_ids.push(SessionValue::Any(Any::String(id)));
            }
            let len = page.session.read_array(&root_children_target)?.len() as u64;
            page.session
                .array_insert(&root_children_target, len, root_ids)?;
            Ok(())
        })
    }
}
