//! Workspace catalog and editor-originated creation requests shared by the mounted panes.

use std::{
    cell::RefCell,
    collections::{BTreeSet, HashMap, HashSet, VecDeque},
    rc::Rc,
    sync::Arc,
};

use affine_store::{directory::DocMode, workspace_db::derive_page_id_for_op};
use blocksuite_editor::directory::{
    DirectoryError, DocQueryPage, DocQueryRequest, EditorDocId, EditorDocMode, EditorDocPreview,
    EditorDocSummary, InMemoryDocDirectory, WorkspaceDocDirectory, surface_ref_owner,
};
use blocksuite_playground_doc::{
    read::{BlockContent, PageSnapshot},
    try_random_client_id,
};

use crate::doc_store::DesktopDocStore;

struct CreateRequest {
    intent: String,
    doc: EditorDocSummary,
    update_v1: Option<Vec<u8>>,
}

#[derive(Default)]
struct Catalog {
    docs: InMemoryDocDirectory,
    meta_revision: Option<u64>,
    readonly: bool,
    now_ms: i64,
    pending: VecDeque<CreateRequest>,
    intents: HashMap<String, (EditorDocId, bool)>,
    /// The snapshot of each loaded document with the document revision it was read at.
    snapshots: HashMap<EditorDocId, (u64, Arc<PageSnapshot>)>,
    /// Documents that [`DesktopDirectory::load_shown_docs`] tried to load.
    loaded: HashSet<String>,
    /// The revision at which [`DesktopDirectory::load_shown_docs`] last read each document.
    scanned: HashMap<String, u64>,
    /// The revision of each loaded document at the last [`DesktopDirectory::refresh`].
    loaded_revisions: HashMap<String, u64>,
}

#[derive(Clone)]
pub(super) struct DesktopDirectory {
    workspace_id: String,
    catalog: Rc<RefCell<Catalog>>,
}

impl DesktopDirectory {
    pub(super) fn new(workspace_id: String) -> Self {
        Self {
            workspace_id,
            catalog: Rc::default(),
        }
    }

    /// Bring the catalog in line with `store`: the document list on a metadata change, and the
    /// snapshot and preview of every loaded document whose content changed. Returns the IDs of
    /// the documents whose content changed, so that the editors that show them lay out again.
    pub(super) fn refresh(&self, store: &DesktopDocStore) -> BTreeSet<String> {
        let mut catalog = self.catalog.borrow_mut();
        catalog.readonly = store.is_readonly_sqlite();
        let revision = store.derived.meta_rev;
        let rebuild = catalog.meta_revision != Some(revision);
        let loaded = || store.docs.iter().filter(|(_, entry)| entry.is_hydrated());
        if !rebuild
            && loaded().count() == catalog.loaded_revisions.len()
            && loaded().all(|(id, entry)| catalog.loaded_revisions.get(id) == Some(&entry.revision))
        {
            return BTreeSet::new();
        }
        catalog.loaded_revisions = loaded()
            .map(|(id, entry)| (id.clone(), entry.revision))
            .collect();
        let visible_docs = store.visible_docs();
        if rebuild {
            let mut docs = InMemoryDocDirectory::new();
            for meta in &visible_docs {
                docs.upsert(EditorDocSummary {
                    id: EditorDocId::new(&meta.id),
                    title: meta.title.clone(),
                    mode: match meta.default_mode {
                        DocMode::Page => EditorDocMode::Page,
                        DocMode::Edgeless => EditorDocMode::Edgeless,
                    },
                    updated_at_ms: meta.updated_at_ms,
                });
            }
            catalog.docs = docs;
        }
        // Synced cards show the content of every loaded document, and the preview revision
        // follows that content, so that a card lays out again when it changes.
        let mut changed = BTreeSet::new();
        let mut previous = std::mem::take(&mut catalog.snapshots);
        for meta in &visible_docs {
            let id = EditorDocId::new(&meta.id);
            let entry = store.get_doc(&meta.id).filter(|entry| entry.is_hydrated());
            let kept = previous.remove(&id);
            let content_changed = match (entry, &kept) {
                (Some(entry), Some((read_at, _))) => *read_at != entry.revision,
                (entry, kept) => entry.is_some() || kept.is_some(),
            };
            if content_changed {
                changed.insert(meta.id.clone());
            }
            if !rebuild && !content_changed {
                if let Some(kept) = kept {
                    catalog.snapshots.insert(id, kept);
                }
                continue;
            }
            catalog.docs.upsert_preview(
                id.clone(),
                EditorDocPreview {
                    title: meta.title.clone(),
                    snippet: meta.summary.clone(),
                    updated_at_ms: meta.updated_at_ms,
                    revision: entry.map_or(0, |entry| entry.revision),
                },
            );
            match (entry, kept) {
                (Some(entry), kept) => {
                    let snapshot = match kept {
                        Some((read_at, snapshot)) if read_at == entry.revision => snapshot,
                        _ => Arc::new(entry.snapshot.clone()),
                    };
                    catalog.docs.upsert_snapshot(id.clone(), snapshot.clone());
                    catalog.snapshots.insert(id, (entry.revision, snapshot));
                }
                (None, _) => catalog.docs.clear_doc_snapshot(&meta.id),
            }
        }
        if rebuild {
            let Catalog { docs, pending, .. } = &mut *catalog;
            for request in pending.iter() {
                docs.upsert(request.doc.clone());
                if let Some(seed) = &request.update_v1 {
                    // The store has no such document yet: keep the content that the editor
                    // seeded.
                    let _ = docs.seed_created_doc(&request.doc.id, seed.clone());
                }
            }
            catalog.now_ms = catalog
                .now_ms
                .max(visible_docs.first().map_or(0, |meta| meta.updated_at_ms));
            catalog.meta_revision = Some(revision);
        }
        changed
    }

    /// Load the documents whose content the document `doc_id` shows: the targets of its synced
    /// cards, theirs to the nesting depth of a synced card, and, for a surface reference whose
    /// element is not in its own document, the other documents until one holds the element.
    /// Each document is loaded at most once, so a document that fails to load is not read again.
    pub(super) fn load_shown_docs(&self, store: &mut DesktopDocStore, doc_id: &str) {
        let mut catalog = self.catalog.borrow_mut();
        let revision = store.get_doc(doc_id).map(|entry| entry.revision);
        if revision.is_some() && catalog.scanned.get(doc_id) == revision.as_ref() {
            return;
        }
        let mut pending = vec![(doc_id.to_owned(), 0)];
        while let Some((id, depth)) = pending.pop() {
            let Some(entry) = store.get_doc(&id).filter(|entry| entry.is_hydrated()) else {
                continue;
            };
            if catalog.scanned.get(&id) == Some(&entry.revision) {
                continue;
            }
            catalog.scanned.insert(id.clone(), entry.revision);
            let (synced, references) = shown_references(&entry.snapshot);
            for target in synced {
                if depth < MAX_SYNCED_DEPTH && load_once(store, &mut catalog.loaded, &target) {
                    pending.push((target, depth + 1));
                }
            }
            if references.is_empty() {
                continue;
            }
            let mut missing = references;
            missing.retain(|reference| {
                !store.docs.values().any(|other| {
                    other.is_hydrated()
                        && !other.meta.trashed
                        && surface_ref_owner(&other.snapshot, None, reference).is_some()
                })
            });
            let candidates: Vec<String> = store
                .visible_docs()
                .iter()
                .map(|meta| meta.id.clone())
                .collect();
            for candidate in candidates {
                if missing.is_empty() {
                    break;
                }
                let loaded = store
                    .get_doc(&candidate)
                    .is_some_and(|entry| entry.is_hydrated());
                if !loaded
                    && load_once(store, &mut catalog.loaded, &candidate)
                    && let Some(entry) = store.get_doc(&candidate)
                {
                    missing.retain(|reference| {
                        surface_ref_owner(&entry.snapshot, None, reference).is_none()
                    });
                }
            }
        }
    }

    /// Whether a card of `doc_id` shows content of a document in `changed`: a synced card
    /// target to the nesting depth of a synced card, or any document when a surface reference
    /// of it points into another document.
    pub(super) fn shows_any(
        store: &DesktopDocStore,
        doc_id: &str,
        changed: &BTreeSet<String>,
    ) -> bool {
        if changed.iter().all(|other| other == doc_id) {
            return false;
        }
        let mut pending = vec![(doc_id, 0)];
        while let Some((id, depth)) = pending.pop() {
            let Some(entry) = store.get_doc(id) else {
                continue;
            };
            let (synced, references) = shown_references(&entry.snapshot);
            if !references.is_empty() {
                return true;
            }
            for target in synced {
                if changed.contains(&target) {
                    return true;
                }
                if depth + 1 < MAX_SYNCED_DEPTH
                    && let Some((target, _)) = store.docs.get_key_value(&target)
                {
                    pending.push((target, depth + 1));
                }
            }
        }
        false
    }

    /// The directory port runs inside the editor update. Commit its requests when that
    /// update returns to the shell, before the source reference joins the writer queue.
    pub(super) fn commit_creates(&self, store: &mut DesktopDocStore) -> bool {
        let mut catalog = self.catalog.borrow_mut();
        if catalog.pending.is_empty() {
            return false;
        }
        let mut changed = false;
        for _ in 0..catalog.pending.len() {
            let Some(request) = catalog.pending.pop_front() else {
                break;
            };
            let mode = match request.doc.mode {
                EditorDocMode::Page => DocMode::Page,
                EditorDocMode::Edgeless => DocMode::Edgeless,
            };
            let now_ms = request.doc.updated_at_ms.max(store.writer_now());
            let id =
                store.create_linked_doc(request.doc.title.clone(), mode, now_ms, &request.intent);
            if id.is_empty() {
                catalog.pending.push_back(request);
                continue;
            }
            debug_assert_eq!(id, request.doc.id.as_str());
            changed = true;
            if let Some(seed) = &request.update_v1 {
                seed_store_doc(store, &id, seed);
            }
        }
        changed
    }

    pub(super) fn has_pending_creates(&self) -> bool {
        !self.catalog.borrow().pending.is_empty()
    }
}

impl WorkspaceDocDirectory for DesktopDirectory {
    fn query_linked_docs(&self, req: &DocQueryRequest) -> Result<DocQueryPage, DirectoryError> {
        self.catalog.borrow().docs.query_linked_docs(req)
    }

    fn rename_doc_title(
        &mut self,
        id: &EditorDocId,
        title: &str,
    ) -> Result<EditorDocSummary, DirectoryError> {
        // The editor applies this title to Y.Text and the shell projects that edit.
        self.catalog.borrow_mut().docs.rename_doc_title(id, title)
    }

    fn create_linked_doc(
        &mut self,
        title: &str,
        mode: EditorDocMode,
        intent_id: Option<&str>,
    ) -> Result<EditorDocSummary, DirectoryError> {
        let mut catalog = self.catalog.borrow_mut();
        if catalog.readonly {
            return Err(DirectoryError::Other("Workspace is read-only.".into()));
        }
        let intent = match intent_id.filter(|id| !id.is_empty()) {
            Some(id) => id.to_owned(),
            None => try_random_client_id()
                .map(|id| format!("linked-{id}"))
                .map_err(|err| DirectoryError::Other(err.to_string()))?,
        };
        if let Some((id, _)) = catalog.intents.get(&intent) {
            return catalog
                .docs
                .get(id)
                .cloned()
                .ok_or_else(|| DirectoryError::NotFound(id.clone()));
        }
        let id = EditorDocId::new(derive_page_id_for_op(&self.workspace_id, &intent));
        if let Some(doc) = catalog.docs.get(&id).cloned() {
            catalog.intents.insert(intent, (id, false));
            return Ok(doc);
        }
        catalog.now_ms = catalog.now_ms.saturating_add(1);
        let doc = EditorDocSummary {
            id: id.clone(),
            title: title.to_owned(),
            mode,
            updated_at_ms: catalog.now_ms.max(1),
        };
        catalog.intents.insert(intent.clone(), (id, false));
        catalog.docs.upsert(doc.clone());
        catalog.pending.push_back(CreateRequest {
            intent,
            doc: doc.clone(),
            update_v1: None,
        });
        Ok(doc)
    }

    fn seed_created_doc(
        &mut self,
        id: &EditorDocId,
        update_v1: Vec<u8>,
    ) -> Result<(), DirectoryError> {
        let mut catalog = self.catalog.borrow_mut();
        let request = catalog
            .pending
            .iter_mut()
            .find(|request| request.doc.id == *id)
            .ok_or_else(|| DirectoryError::NotFound(id.clone()))?;
        request.update_v1 = Some(update_v1.clone());
        // Cards that embed the new document show its content before the store has it.
        catalog.docs.seed_created_doc(id, update_v1)
    }

    fn has_create_intent(&self, intent_id: &str) -> bool {
        self.catalog.borrow().intents.contains_key(intent_id)
    }

    fn is_create_intent_linked(&self, intent_id: &str) -> bool {
        self.catalog
            .borrow()
            .intents
            .get(intent_id)
            .is_some_and(|(_, linked)| *linked)
    }

    fn mark_create_intent_linked(&mut self, intent_id: &str) {
        if let Some((_, linked)) = self.catalog.borrow_mut().intents.get_mut(intent_id) {
            *linked = true;
        }
    }

    fn mark_doc_root_registered(&mut self, _id: &EditorDocId) {}

    fn doc_preview(&self, id: &EditorDocId) -> Option<EditorDocPreview> {
        self.catalog.borrow().docs.doc_preview(id)
    }

    fn doc_snapshot(&self, id: &EditorDocId) -> Option<Arc<PageSnapshot>> {
        self.catalog.borrow().docs.doc_snapshot(id)
    }

    fn snapshot_doc_ids(&self) -> Vec<EditorDocId> {
        self.catalog.borrow().docs.snapshot_doc_ids()
    }
}

/// The nesting depth to which synced cards show the content of their targets
/// (`MAX_SYNCED_RECURSION_DEPTH`).
const MAX_SYNCED_DEPTH: usize = 2;

/// The targets of the synced cards of `snapshot`, and the elements of its surface references
/// that it does not hold itself.
fn shown_references(snapshot: &PageSnapshot) -> (Vec<String>, Vec<String>) {
    let mut synced = Vec::new();
    let mut references = Vec::new();
    for node in snapshot.root.iter().flat_map(|root| root.walk()) {
        match &node.content {
            BlockContent::EmbedSyncedDoc { page_id, .. } => synced.push(page_id.clone()),
            BlockContent::SurfaceRef { reference, .. }
                if surface_ref_owner(snapshot, None, reference).is_none() =>
            {
                references.push(reference.clone());
            }
            _ => {}
        }
    }
    (synced, references)
}

/// Load `doc_id` unless an earlier call tried it. Returns whether it is loaded.
fn load_once(store: &mut DesktopDocStore, loaded: &mut HashSet<String>, doc_id: &str) -> bool {
    if store
        .get_doc(doc_id)
        .is_some_and(|entry| entry.is_hydrated())
    {
        return true;
    }
    loaded.insert(doc_id.to_owned()) && store.ensure_doc_hydrated(doc_id) == Ok(true)
}

/// Replace the initial blocks that the store wrote for the new document `id` with the blocks of
/// `seed`, and queue the change for the connected session like an editor edit.
fn seed_store_doc(store: &mut DesktopDocStore, id: &str, seed: &[u8]) {
    let diff = store.get_doc(id).and_then(|entry| {
        let client_id = try_random_client_id().ok()?;
        entry.session.replace_blocks_update_v1(seed, client_id).ok()
    });
    if let Some(diff) = diff {
        store.apply_remote_doc_update(id, &diff);
    }
}

#[cfg(test)]
mod tests {
    #![cfg(not(target_family = "wasm"))]

    use std::{
        path::PathBuf,
        sync::{Arc, Mutex},
    };

    use affine_client::{HostKind, SqliteWorkspaceStore, WorkspaceSession};
    use blocksuite_playground_doc::{
        read::{BlockNode, RichText},
        schema::{BlockSpec, ParagraphType},
        session::PageDocSession,
    };
    use playground::overlays::OverlayEvent;
    use ui_tokens::ThemeMode;
    use y_octo::{Any, TextAttributes, TextDeltaOp, TextInsert};

    use super::*;
    use crate::{
        DesktopAppState,
        doc_store::{PendingUpdates, SessionWriter, merge_pending_updates},
        editor_host::tests::open_test_shell,
    };

    const DATE: &str = "2026-12-04";

    fn paragraph(text: &str) -> BlockSpec {
        BlockSpec::Paragraph {
            paragraph_type: ParagraphType::Text,
            text: text.into(),
        }
    }

    /// The complete state of a page `doc_id` titled `title` whose note holds `blocks`.
    fn page_update(doc_id: &str, title: &str, blocks: &[(&str, BlockSpec)]) -> Vec<u8> {
        let mut page = PageDocSession::new(doc_id, 31).unwrap();
        let root = BlockSpec::Page {
            title: title.into(),
        };
        page.add_block("seed-root", root, None, None, 0).unwrap();
        page.add_block(
            "seed-surface",
            BlockSpec::Surface,
            Some("seed-root"),
            None,
            1,
        )
        .unwrap();
        let note = BlockSpec::Note { xywh: None };
        page.add_block("seed-note", note, Some("seed-root"), None, 2)
            .unwrap();
        for (id, spec) in blocks {
            page.add_block(*id, spec.clone(), Some("seed-note"), None, 3)
                .unwrap();
        }
        page.encode_update_v1().unwrap()
    }

    fn texts(root: &BlockNode) -> Vec<String> {
        root.walk()
            .filter_map(|block| match &block.content {
                BlockContent::Paragraph { text, .. } => Some(text.plain.clone()),
                _ => None,
            })
            .collect()
    }

    /// A SQLite workspace whose session the store writes through, as the native host binds it.
    struct SqliteWorkspace {
        dir: PathBuf,
        sqlite: SqliteWorkspaceStore,
        session: Arc<Mutex<WorkspaceSession>>,
        pending: PendingUpdates,
    }

    impl SqliteWorkspace {
        async fn open(tag: &str, workspace: &str) -> Self {
            let dir = std::env::temp_dir().join(format!("affine-{tag}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            let sqlite = SqliteWorkspaceStore::open(&dir, "workspace", "local", workspace)
                .await
                .unwrap();
            let session = sqlite
                .load_workspace_session("user", 42, HostKind::Native, "", "", 1_000)
                .await
                .unwrap();
            Self {
                dir,
                sqlite,
                session: Arc::new(Mutex::new(session)),
                pending: PendingUpdates::default(),
            }
        }

        fn writer(&self, workspace: &str) -> SessionWriter {
            SessionWriter::new(workspace, self.session.clone(), self.pending.clone(), 1_010)
        }

        /// Write the queued edits to the file after the store dropped its writer, and open the
        /// file again read-only, as a cold start does.
        async fn reopen(self) -> (DesktopDocStore, PathBuf) {
            let mut session = Arc::into_inner(self.session).unwrap().into_inner().unwrap();
            merge_pending_updates(&self.pending, &mut session, 1_020).unwrap();
            let written = self
                .sqlite
                .flush_session_mutations(&mut session, None, 1_030)
                .await
                .unwrap();
            assert!(written > 0);
            let file = self.sqlite.storage().path().to_owned();
            self.sqlite.close().await;
            let (store, _) = crate::sqlite_loader::open_sqlite_workspace(file).unwrap();
            (store, self.dir)
        }
    }

    #[tokio::test]
    async fn seeded_linked_doc_keeps_its_blocks_and_card_snapshot_across_refresh_and_sqlite_reopen()
    {
        let mut store = DesktopDocStore::seed_showcase(DATE);
        let workspace = store.active_workspace().id.clone();
        let sqlite = SqliteWorkspace::open("seeded-doc", &workspace).await;
        store.bind_writer(sqlite.writer(&workspace));

        let mut directory = DesktopDirectory::new(workspace);
        directory.refresh(&store);
        let doc = directory
            .create_linked_doc("Moved", EditorDocMode::Page, None)
            .unwrap();
        let missing = EditorDocId::new("absent");
        assert_eq!(
            directory.seed_created_doc(&missing, Vec::new()),
            Err(DirectoryError::NotFound(missing))
        );
        let seed = page_update(
            doc.id.as_str(),
            "Moved",
            &[("seed-p", paragraph("Moved body"))],
        );
        directory.seed_created_doc(&doc.id, seed).unwrap();
        let card_shows_seed = |directory: &DesktopDirectory| {
            directory
                .doc_snapshot(&doc.id)
                .is_some_and(|snapshot| snapshot.block("seed-p").is_some())
        };
        let store_texts = |store: &DesktopDocStore| {
            let entry = store.get_doc(doc.id.as_str()).unwrap();
            let root = entry.snapshot.root.as_ref().unwrap();
            assert_eq!(root.id, "seed-root");
            texts(root)
        };
        assert!(card_shows_seed(&directory));
        directory.catalog.borrow_mut().meta_revision = None;
        directory.refresh(&store);
        assert!(card_shows_seed(&directory));
        assert!(directory.commit_creates(&mut store));
        assert_eq!(store_texts(&store), ["Moved body"]);
        directory.refresh(&store);
        assert!(card_shows_seed(&directory));

        store.unbind_writer();
        let (mut reopened, dir) = sqlite.reopen().await;
        reopened.ensure_doc_hydrated(doc.id.as_str()).unwrap();
        assert_eq!(store_texts(&reopened), ["Moved body"]);
        let cold = DesktopDirectory::new(reopened.active_workspace().id.clone());
        cold.refresh(&reopened);
        assert!(card_shows_seed(&cold));
        drop(reopened);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn refresh_reads_a_loaded_doc_again_when_only_its_content_revision_moves() {
        let mut store = DesktopDocStore::seed_showcase(DATE);
        store.ensure_doc_hydrated("doc-sync").unwrap();
        let directory = DesktopDirectory::new(store.active_workspace().id.clone());
        let id = EditorDocId::new("doc-sync");
        directory.refresh(&store);
        assert!(directory.refresh(&store).is_empty(), "nothing changed");
        let preview = directory.doc_preview(&id).unwrap().revision;
        let (meta_rev, revision) = (
            store.derived.meta_rev,
            store.get_doc("doc-sync").unwrap().revision,
        );

        let entry = store.get_doc("doc-sync").unwrap();
        let mut writer = PageDocSession::new("doc-sync", 77).unwrap();
        writer
            .apply_remote_update_v1(&entry.session.encode_update_v1().unwrap())
            .unwrap();
        let base = writer.encode_state_vector_v1().unwrap();
        let note = entry.note_id.clone();
        writer
            .add_block(
                "p-appended",
                paragraph("Appended line"),
                Some(&note),
                None,
                5_000,
            )
            .unwrap();
        let update = writer.encode_diff_v1(&base).unwrap();
        assert!(store.apply_remote_doc_update("doc-sync", &update));
        assert_eq!(store.derived.meta_rev, meta_rev, "a content edit only");
        assert!(store.get_doc("doc-sync").unwrap().revision > revision);

        assert_eq!(
            directory.refresh(&store),
            BTreeSet::from(["doc-sync".to_string()])
        );
        let snapshot = directory.doc_snapshot(&id).unwrap();
        assert_eq!(
            snapshot
                .block("p-appended")
                .map(|block| match &block.content {
                    BlockContent::Paragraph { text, .. } => text.plain.as_str(),
                    _ => "",
                }),
            Some("Appended line")
        );
        assert_ne!(directory.doc_preview(&id).unwrap().revision, preview);
        assert!(directory.refresh(&store).is_empty(), "nothing changed");
    }

    #[tokio::test]
    async fn cold_sqlite_parent_loads_and_renders_its_synced_child_without_opening_it() {
        let mut store = DesktopDocStore::seed_showcase(DATE);
        let workspace = store.active_workspace().id.clone();
        let sqlite = SqliteWorkspace::open("synced-cold", &workspace).await;
        store.bind_writer(sqlite.writer(&workspace));
        let mut directory = DesktopDirectory::new(workspace.clone());
        directory.refresh(&store);
        let lines = ["Child line one", "Child line two", "Child line three"];
        let child = directory
            .create_linked_doc("Child", EditorDocMode::Page, None)
            .unwrap();
        let blocks: Vec<_> = lines
            .iter()
            .enumerate()
            .map(|(index, line)| (["c-1", "c-2", "c-3"][index], paragraph(line)))
            .collect();
        directory
            .seed_created_doc(&child.id, page_update(child.id.as_str(), "Child", &blocks))
            .unwrap();
        let parent = directory
            .create_linked_doc("Parent", EditorDocMode::Page, None)
            .unwrap();
        let card = BlockSpec::EmbedSyncedDoc {
            page_id: child.id.as_str().into(),
            caption: String::new(),
        };
        let parent_blocks = [("p-intro", paragraph("Parent intro")), ("synced", card)];
        directory
            .seed_created_doc(
                &parent.id,
                page_update(parent.id.as_str(), "Parent", &parent_blocks),
            )
            .unwrap();
        assert!(directory.commit_creates(&mut store));
        store.unbind_writer();

        let (reopened, dir) = sqlite.reopen().await;
        assert!(!reopened.get_doc(child.id.as_str()).unwrap().is_hydrated());
        let mut state = DesktopAppState::from_doc_store_in_memory(reopened, ThemeMode::Light, DATE);
        state.sidebar.open = false;
        state.open_doc_in_active_pane(parent.id.as_str());
        let (platform, app, handle, window) = open_test_shell(state, 1280, 800);
        for _ in 0..3 {
            window.request_frame();
            platform.run_until_parked();
        }
        app.update(|cx| {
            handle
                .update(cx, |shell, _, cx| {
                    let store = &shell.state.store;
                    assert!(store.get_doc(child.id.as_str()).unwrap().is_hydrated());
                    let host = shell.editor_host();
                    let snapshot = host.directories[&store.active_workspace().id]
                        .doc_snapshot(&child.id)
                        .unwrap();
                    assert_eq!(texts(snapshot.root.as_ref().unwrap()), lines);
                    let editor = host.pane_entity(shell.state.split.active().id).unwrap();
                    let layout = editor.read(cx).flow_layout().unwrap();
                    let card = layout.block("synced").unwrap();
                    // The fallback card without the child content is 50 px tall.
                    assert!(card.body.height > 3.0 * 24.0, "{}", card.body.height);
                })
                .unwrap();
        });
        if let Some(out) = std::env::var_os("DESKTOP_REFERENCE_EVIDENCE") {
            let out = PathBuf::from(out);
            std::fs::create_dir_all(&out).unwrap();
            let image = app.update(|cx| {
                handle
                    .update(cx, |_, window, _| window.render_to_image().unwrap())
                    .unwrap()
            });
            image.save(out.join("synced-cold-parent.png")).unwrap();
        }
        drop((platform, app, handle, window));
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[tokio::test]
    async fn create_linked_doc_keeps_object_and_string_embeds_with_marks_across_sqlite_reopen() {
        let mark = |key: &str| Some(TextAttributes::from([(key.to_string(), Any::True)]));
        let object = Any::Object(Box::new(
            [
                ("type".to_string(), Any::String("mention".into())),
                ("id".to_string(), Any::String("u1".into())),
            ]
            .into_iter()
            .collect(),
        ));
        let insert = |insert, format| TextDeltaOp::Insert { insert, format };
        let delta = vec![
            insert(TextInsert::Text("A".into()), None),
            insert(TextInsert::Embed(vec![object]), mark("bold")),
            insert(TextInsert::Text("B".into()), mark("bold")),
            insert(
                TextInsert::Embed(vec![Any::String("inline-object".into())]),
                mark("italic"),
            ),
            insert(TextInsert::Text("Anchor".into()), mark("italic")),
        ];

        let mut state = DesktopAppState::seed_showcase(ThemeMode::Light, DATE);
        state.sidebar.open = false;
        let workspace = state.store.active_workspace().id.clone();
        let sqlite = SqliteWorkspace::open("embed-move", &workspace).await;
        state.store.bind_writer(sqlite.writer(&workspace));
        state.open_doc_in_active_pane("doc-arch");
        let (platform, app, handle, window) = open_test_shell(state, 1440, 900);
        let frame = || {
            for _ in 0..3 {
                window.request_frame();
                platform.run_until_parked();
            }
        };
        frame();
        let editor = app.update(|cx| {
            handle
                .update(cx, |shell, _, _| {
                    shell
                        .editor_host()
                        .pane_entity(shell.state.split.active().id)
                        .unwrap()
                })
                .unwrap()
        });
        let overlay = |event: OverlayEvent| {
            app.update(|cx| {
                handle
                    .update(cx, |_, window, cx| {
                        editor.update(cx, |view, cx| view.dispatch_overlay(event, window, cx));
                    })
                    .unwrap();
            });
            frame();
        };
        app.update(|cx| {
            editor.update(cx, |view, cx| {
                view.edit_document(cx, |doc| {
                    let page = doc.workspace.page_mut("doc-arch").unwrap();
                    page.add_block("embeds", paragraph(""), Some("note-arch"), Some(0), 9_000)
                        .unwrap();
                    page.apply_text_delta("embeds", "prop:text", &delta, 9_001)
                        .unwrap();
                });
            });
        });
        frame();
        overlay(OverlayEvent::SelectBlock("embeds".into()));
        overlay(OverlayEvent::Format(
            playground::overlays::FormatAction::CreateLinkedDoc,
        ));
        overlay(OverlayEvent::BookmarkApply);
        let moved_to = app.update(|cx| {
            handle
                .update(cx, |shell, _, _| {
                    let store = &mut shell.state.store;
                    let arch = &store.get_doc("doc-arch").unwrap().snapshot;
                    assert!(arch.block("embeds").is_none(), "the paragraph moved");
                    let page_id = arch
                        .root
                        .iter()
                        .flat_map(|root| root.walk())
                        .find_map(|block| match &block.content {
                            BlockContent::EmbedLinkedDoc { page_id, .. } => Some(page_id.clone()),
                            _ => None,
                        })
                        .unwrap();
                    store.unbind_writer();
                    page_id
                })
                .unwrap()
        });
        drop((platform, app, handle, window, editor));

        let (mut reopened, dir) = sqlite.reopen().await;
        reopened.ensure_doc_hydrated(&moved_to).unwrap();
        let root = reopened
            .get_doc(&moved_to)
            .unwrap()
            .snapshot
            .root
            .clone()
            .unwrap();
        let moved: Vec<&RichText> = root
            .walk()
            .filter_map(|block| match &block.content {
                BlockContent::Paragraph { text, .. } => Some(text),
                _ => None,
            })
            .collect();
        assert_eq!(moved.len(), 1);
        assert_eq!(moved[0].delta, delta);
        drop(reopened);
        std::fs::remove_dir_all(dir).unwrap();
    }
}
