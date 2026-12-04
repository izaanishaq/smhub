use std::sync::{Arc, Mutex};

use blocksuite_playground_doc::{read::BlockContent, schema::SurfaceElementSpec};
use ui_tokens::ThemeMode;

use super::*;
use crate::{DesktopAppState, StoredWorkspaces, doc_store::SessionWriter};

const TIME: i64 = 1_764_500_000_000;
const TODAY: &str = "2026-12-02";

fn file(name: &str, text: &str) -> SourceFile {
    SourceFile {
        name: name.into(),
        bytes: text.as_bytes().to_vec(),
    }
}

#[test]
fn imported_markdown_html_and_snapshot_survive_a_cold_reopen() -> Result<()> {
    let (mut state, mut sessions) =
        DesktopAppState::open_local(&StoredWorkspaces::new(), ThemeMode::Light, TODAY, TIME)?;
    let space = state.store.active_workspace().id.clone();
    let index = sessions
        .iter()
        .position(|(id, _)| id == &space)
        .context("Open workspace")?;
    let (_, session) = sessions.swap_remove(index);
    let session = Arc::new(Mutex::new(session));
    state.store.bind_writer(SessionWriter::new(
        &space,
        session.clone(),
        Arc::default(),
        TIME,
    ));
    let md_id = ImportedDoc::read(
        ImportFormat::Markdown,
        file("source.md", "# Imported Markdown\n\n**Important** notes\n\n- [x] Done\n\n| Name | Value |\n| --- | --- |\n| One | Two |\n"),
        TIME,
    )?.install(&mut state.store, TIME)?;
    let html_id = ImportedDoc::read(
        ImportFormat::Html,
        file("source.html", "<!doctype html><html><head><title>Ignored title</title></head><body><h1>Imported HTML</h1><p><strong>Details</strong> &amp; more.</p><ul><li>Parent<ul><li>Child</li></ul></li></ul></body></html>"),
        TIME,
    )?.install(&mut state.store, TIME)?;

    let mut page = PageDocSession::new("board-source", 12345)?;
    page.add_block(
        "title",
        BlockSpec::Page {
            title: "Board".into(),
        },
        None,
        None,
        1,
    )?;
    page.add_block("canvas", BlockSpec::Surface, Some("title"), None, 2)?;
    page.add_surface_element(
        "canvas",
        "shape",
        "a0",
        SurfaceElementSpec::Shape {
            shape_type: "ellipse".into(),
            xywh: "[30,40,120,120]".into(),
            seed: 1,
            filled: true,
            text: Some("Sketch".into()),
        },
        3,
    )?;
    let snapshot = Snapshot {
        version: 1,
        title: "Board".into(),
        edgeless: true,
        page_width: Some(PageWidth::Full),
        update_v1: page.encode_update_v1()?,
    };
    let board_id = ImportedDoc::read(
        ImportFormat::Snapshot,
        SourceFile {
            name: "Board.affine-snapshot.json".into(),
            bytes: serde_json::to_vec(&snapshot)?,
        },
        TIME,
    )?
    .install(&mut state.store, TIME)?;

    let mut stored = StoredWorkspaces::new();
    let docs = stored.entry(space.clone()).or_default();
    let mut session = session.lock().unwrap();
    for write in session.drain_persist_updates() {
        docs.entry(write.doc_id).or_default().push(write.update);
    }
    drop(session);
    drop(state);
    let (mut cold, _) = DesktopAppState::open_local(&stored, ThemeMode::Light, TODAY, TIME)?;
    for (id, title) in [
        (&md_id, "Imported Markdown"),
        (&html_id, "Imported HTML"),
        (&board_id, "Board"),
    ] {
        assert!(
            cold.store
                .ensure_doc_hydrated(id)
                .map_err(anyhow::Error::msg)?
        );
        assert!(
            cold.store
                .visible_docs()
                .iter()
                .any(|meta| meta.id == *id && meta.title == title)
        );
    }
    let md = cold.store.get_doc(&md_id).context("Imported Markdown")?;
    let html = cold.store.get_doc(&html_id).context("Imported HTML")?;
    let board = cold.store.get_doc(&board_id).context("Imported snapshot")?;
    let md_body = md.snapshot.root.as_ref().context("Markdown root")?;
    let html_body = html.snapshot.root.as_ref().context("HTML root")?;
    assert!(md_body.walk().any(|b| matches!(&b.content, BlockContent::Paragraph { text, .. } if text.plain == "Important notes")));
    assert!(
        md_body
            .walk()
            .any(|b| matches!(&b.content, BlockContent::Table(table) if table.rows.len() == 2))
    );
    assert!(html_body.walk().any(|b| matches!(&b.content, BlockContent::Paragraph { text, .. } if text.plain == "Details & more.")));
    assert!(html_body.walk().any(|b| matches!(&b.content, BlockContent::List { text, .. } if text.plain == "Parent")
        && b.children.iter().any(|child| matches!(&child.content, BlockContent::List { text, .. } if text.plain == "Child"))));
    assert_eq!(board.meta.default_mode, DocMode::Edgeless);
    assert_eq!(board.meta.page_width, Some(PageWidth::Full));
    assert_eq!(
        board.session.encode_state_vector_v1()?,
        page.encode_state_vector_v1()?
    );
    assert_eq!(
        board.session.export_doc_json()?["blocks"],
        page.export_doc_json()?["blocks"]
    );
    assert_eq!(board.snapshot.root, page.read_page_snapshot()?.root);
    Ok(())
}

#[test]
fn exported_files_keep_document_content_and_escape_html() -> Result<()> {
    let mut store = DesktopDocStore::seed_showcase(TODAY);
    let id = ImportedDoc::read(
        ImportFormat::Markdown,
        file("test.md", "# Invoice\n\n**Total**\n\n<img src=x onerror=alert(1)>\n\n| Plan | Price |\n| --- | --- |\n| Basic | 10 |"),
        TIME,
    )?.install(&mut store, TIME)?;
    let entry = store.get_doc(&id).context("Imported document")?;
    let origin = "https://app.affine.pro";
    let workspace = &store.active_workspace().id;
    let html = export(entry, ExportFormat::Html, &store, origin, workspace, None)?;
    let md = export(
        entry,
        ExportFormat::Markdown,
        &store,
        origin,
        workspace,
        None,
    )?;
    assert_eq!(html.name, "Invoice.html");
    assert_eq!(md.name, "Invoice.md");
    let html = String::from_utf8(html.bytes)?;
    let md = String::from_utf8(md.bytes)?;
    assert!(html.contains("<strong>Total</strong>"));
    assert!(html.contains("<th>Plan</th><th>Price</th>"));
    assert!(html.contains("&lt;img src=x onerror=alert(1)&gt;"));
    assert!(!html.contains("<img src=x"));
    assert!(md.contains("**Total**"));
    assert!(md.contains("| Basic | 10 |"));
    Ok(())
}

#[test]
fn visual_exports_embed_uncaptioned_images_with_the_original_pixels() -> Result<()> {
    use image::ImageEncoder as _;

    let mut store = DesktopDocStore::seed_showcase(TODAY);
    let id = ImportedDoc::read(
        ImportFormat::Markdown,
        file("Palette.md", "# Palette"),
        TIME,
    )?
    .install(&mut store, TIME)?;
    let entry = store.get_doc(&id).context("Imported document")?;
    let mut edit = PageDocSession::new(&id, 285)?;
    edit.apply_remote_update_v1(&entry.session.encode_update_v1()?)?;
    edit.add_block(
        "swatch",
        BlockSpec::Image {
            source_id: "swatch-png".into(),
            caption: String::new(),
            width: 48.0,
            height: 32.0,
            xywh: None,
        },
        Some(&entry.note_id),
        None,
        TIME as u64,
    )?;
    assert!(store.apply_remote_doc_update(&id, &edit.encode_update_v1()?));
    let entry = store.get_doc(&id).context("Document with a swatch")?;
    let color = [220, 24, 42];
    let pixels = color.repeat(48 * 32);
    let mut png = Vec::new();
    image::codecs::png::PngEncoder::new(&mut png).write_image(
        &pixels,
        48,
        32,
        image::ExtendedColorType::Rgb8,
    )?;
    let mut images = playground::room_client::BlobMap::default();
    images.insert("swatch-png".into(), Arc::new(png));
    let space = &store.active_workspace().id;
    for format in [
        ExportFormat::Html,
        ExportFormat::Png,
        ExportFormat::Print,
        ExportFormat::Pdf,
    ] {
        let output = export(
            entry,
            format,
            &store,
            "https://app.affine.pro",
            space,
            Some(&images),
        )?;
        let html = std::str::from_utf8(&output.bytes)?;
        let marker = r#"<img alt="" width="48" height="32" src="data:image/png;base64,"#;
        let (_, tail) = html
            .split_once(marker)
            .context("Uncaptioned inline image")?;
        let (data, _) = tail.split_once('"').context("End of image source")?;
        let decoded = base64::decode(data)?;
        let rgb = image::load_from_memory(&decoded)?.to_rgb8();
        assert_eq!(rgb.dimensions(), (48, 32));
        assert_eq!(rgb.as_raw(), &pixels);
        assert!(!html.contains("<figcaption>"));
    }
    Ok(())
}

#[test]
fn visual_exports_embed_avif_and_report_unsupported_images() -> Result<()> {
    let mut store = DesktopDocStore::seed_showcase(TODAY);
    let id = ImportedDoc::read(
        ImportFormat::Markdown,
        file("Palette.md", "# Palette"),
        TIME,
    )?
    .install(&mut store, TIME)?;
    let entry = store.get_doc(&id).context("Document")?;
    let mut edit = PageDocSession::new(&id, 285)?;
    edit.apply_remote_update_v1(&entry.session.encode_update_v1()?)?;
    edit.add_block(
        "swatch",
        BlockSpec::Image {
            source_id: "swatch".into(),
            caption: String::new(),
            width: 16.0,
            height: 16.0,
            xywh: None,
        },
        Some(&entry.note_id),
        None,
        TIME as u64,
    )?;
    assert!(store.apply_remote_doc_update(&id, &edit.encode_update_v1()?));
    let entry = store.get_doc(&id).context("Document with a swatch")?;
    let space = &store.active_workspace().id;

    // A 16 by 16 red AVIF image.
    let avif = base64::decode(concat!(
        "AAAAIGZ0eXBhdmlmAAAAAGF2aWZtaWYxbWlhZk1BMUIAAAD5bWV0YQAAAAAAAAAvaGRscg",
        "AAAAAAAAAAcGljdAAAAAAAAAAAAAAAAFBpY3R1cmVIYW5kbGVyAAAAAA5waXRtAAAAAAAB",
        "AAAAHmlsb2MAAAAARAAAAQABAAAAAQAAASEAAAAdAAAAKGlpbmYAAAAAAAEAAAAaaW5mZQ",
        "IAAAAAAQAAYXYwMUNvbG9yAAAAAGppcHJwAAAAS2lwY28AAAAUaXNwZQAAAAAAAAAQAAAA",
        "EAAAABBwaXhpAAAAAAMICAgAAAAMYXYxQ4EADAAAAAATY29scm5jbHgAAgACAAIAAAAAF2",
        "lwbWEAAAAAAAAAAQABBAECgwQAAAAlbWRhdAoGGAz/2wCAMhMYAAAAUAAAAACpjmy2qrHGtoVA",
    ))?;
    let mut images = playground::room_client::BlobMap::default();
    let vector_image = concat!("<", "svg xmlns='http://www.w3.org/2000/svg'/>");
    for format in [
        ExportFormat::Html,
        ExportFormat::Png,
        ExportFormat::Print,
        ExportFormat::Pdf,
    ] {
        let render = |images: &playground::room_client::BlobMap| {
            export(
                entry,
                format,
                &store,
                "https://app.affine.pro",
                space,
                Some(images),
            )
        };
        images.remove("swatch");
        let missing = String::from_utf8(render(&images)?.bytes)?;
        assert!(!missing.contains("<img"));
        images.insert("swatch".into(), Arc::new(avif.clone()));
        let html = String::from_utf8(render(&images)?.bytes)?;
        let (_, tail) = html
            .split_once(r#"<img alt="" width="16" height="16" src="data:image/avif;base64,"#)
            .context("Uncaptioned AVIF image")?;
        let (data, _) = tail.split_once('"').context("End of image source")?;
        assert_eq!(base64::decode(data)?, avif);
        assert!(!html.contains("<figcaption>"));

        for unsupported in [b"unknown format".as_slice(), vector_image.as_bytes()] {
            images.insert("swatch".into(), Arc::new(unsupported.to_vec()));
            let Err(error) = render(&images) else {
                bail!("Visual export accepted an unsupported image format.");
            };
            assert!(error.to_string().contains("unsupported image format"));
        }
    }
    Ok(())
}

#[test]
fn snapshot_payload_reads_base64_and_legacy_arrays_under_the_file_limit() -> Result<()> {
    let snapshot = Snapshot {
        version: 1,
        title: "Test board".into(),
        edgeless: true,
        page_width: None,
        update_v1: (0..=255_u8).cycle().take(1024).collect(),
    };
    let package = serialize_snapshot(&snapshot, MAX_FILE_BYTES)?;
    let mut json: serde_json::Value = serde_json::from_slice(&package)?;
    let encoded = json["update_v1"].as_str().context("Base64 payload")?;
    assert_eq!(
        encoded.len(),
        base64::encoded_length(snapshot.update_v1.len())
    );
    assert_eq!(base64::decode(encoded)?, snapshot.update_v1);
    assert_eq!(
        serde_json::from_slice::<Snapshot>(&package)?.update_v1,
        snapshot.update_v1
    );
    assert_eq!(serialize_snapshot(&snapshot, package.len())?, package);
    assert!(serialize_snapshot(&snapshot, package.len() - 1).is_err());
    assert!(serialize_snapshot(&snapshot, 16).is_err());

    json["update_v1"] = serde_json::to_value(&snapshot.update_v1)?;
    assert_eq!(
        serde_json::from_value::<Snapshot>(json)?.update_v1,
        snapshot.update_v1
    );
    for (plain, encoded) in [
        (b"".as_slice(), ""),
        (b"f", "Zg=="),
        (b"fo", "Zm8="),
        (b"foo", "Zm9v"),
    ] {
        assert_eq!(base64::encode(plain), encoded);
        assert_eq!(base64::decode(encoded)?, plain);
    }
    for invalid in ["AA", "ZA=A", "Zh==", "Zm9=", "YQ==Yg=="] {
        assert!(base64::decode(invalid).is_err());
    }
    Ok(())
}

#[test]
fn markdown_roundtrip_keeps_punctuation_emphasis_and_link_targets() -> Result<()> {
    use y_octo::{Any, TextAttributes, TextDeltaOp, TextInsert};

    let mut store = DesktopDocStore::seed_showcase(TODAY);
    let id = ImportedDoc::read(ImportFormat::Markdown, file("Review.md", "# Review"), TIME)?
        .install(&mut store, TIME)?;
    let entry = store.get_doc(&id).context("Document")?;
    let mut edit = PageDocSession::new(&id, 285)?;
    edit.apply_remote_update_v1(&entry.session.encode_update_v1()?)?;
    edit.add_block(
        "body",
        BlockSpec::Paragraph {
            paragraph_type: blocksuite_playground_doc::schema::ParagraphType::Text,
            text: String::new(),
        },
        Some(&entry.note_id),
        None,
        TIME as u64,
    )?;
    let insert = |text: &str, format| TextDeltaOp::Insert {
        insert: TextInsert::Text(text.into()),
        format,
    };
    let reference = Any::Object(Box::new(
        [
            ("type".into(), Any::String("LinkedPage".into())),
            ("pageId".into(), Any::String("doc-board".into())),
            ("title".into(), Any::String("Board".into())),
        ]
        .into_iter()
        .collect(),
    ));
    edit.apply_text_delta(
        "body",
        "prop:text",
        &[
            insert("Side-by-side v1.0 & SHA-256! A < B > C + D.", None),
            insert(
                " Important ",
                Some(TextAttributes::from([("bold".into(), Any::True)])),
            ),
            insert(
                "Details",
                Some(TextAttributes::from([(
                    "link".into(),
                    Any::String("https://example.com/some path(a)<b>".into()),
                )])),
            ),
            insert(" and ", None),
            insert(
                " ",
                Some(TextAttributes::from([("reference".into(), reference)])),
            ),
        ],
        TIME as u64,
    )?;
    assert!(store.apply_remote_doc_update(&id, &edit.encode_update_v1()?));
    let origin = "https://app.affine.pro";
    let space = store.active_workspace().id.clone();
    let entry = store.get_doc(&id).context("Edited document")?;
    let details = "https://example.com/some%20path%28a%29%3Cb%3E";
    let board = format!("{origin}/workspace/{space}/doc-board");
    let md = export(entry, ExportFormat::Markdown, &store, origin, &space, None)?;
    assert_eq!(
        std::str::from_utf8(&md.bytes)?
            .lines()
            .filter(|line| !line.is_empty())
            .collect::<Vec<_>>(),
        [
            "# Review".to_owned(),
            format!(
                "Side-by-side v1.0 & SHA-256! A < B > C + D. **Important** [Details]({details}) and [Board]({board})"
            )
        ]
    );

    let imported = ImportedDoc::read(
        ImportFormat::Markdown,
        SourceFile {
            name: md.name,
            bytes: md.bytes,
        },
        TIME,
    )?
    .install(&mut store, TIME)?;
    let entry = store.get_doc(&imported).context("Reimported document")?;
    let root = entry.snapshot.root.as_ref().context("Root")?;
    let text = root
        .walk()
        .find_map(|block| match &block.content {
            BlockContent::Paragraph { text, .. } if !text.plain.is_empty() => Some(text),
            _ => None,
        })
        .context("Reimported body")?;
    assert_eq!(
        text.plain,
        "Side-by-side v1.0 & SHA-256! A < B > C + D. Important Details and Board"
    );
    let marks: Vec<_> = text
        .delta
        .iter()
        .filter_map(|it| match it {
            TextDeltaOp::Insert {
                insert: TextInsert::Text(text),
                format: Some(attrs),
            } => Some((text.as_str(), attrs)),
            _ => None,
        })
        .collect();
    assert!(
        marks
            .iter()
            .any(|(label, attrs)| *label == "Important" && attrs.get("bold") == Some(&Any::True))
    );
    for (expected_label, expected_url) in [("Details", details), ("Board", &board)] {
        assert!(marks.iter().any(|(label, attrs)| {
            *label == expected_label && attrs.get("link") == Some(&Any::String(expected_url.into()))
        }));
    }
    Ok(())
}

#[test]
fn markdown_exports_roundtrip_text_hard_breaks_and_block_types() -> Result<()> {
    use blocksuite_playground_doc::schema::{ListType, ParagraphType};

    let paragraphs = [
        ("# Release draft", r"\# Release draft"),
        ("> 5 units", r"\> 5 units"),
        ("1. literal text", r"1\. literal text"),
        ("- literal dash", r"\- literal dash"),
        ("+ literal plus", r"\+ literal plus"),
        ("* literal star", r"\* literal star"),
        ("1) literal paren", r"1\) literal paren"),
        ("```text", r"\`\`\`text"),
        ("~~~text", r"\~\~\~text"),
        ("---", r"\---"),
        ("* * *", r"\* \* \*"),
        ("v0.27.5 - ready", "v0.27.5 - ready"),
        (
            r"# Release [draft] *note* ~test~ \path",
            r"\# Release \[draft\] \*note\* \~test\~ \\path",
        ),
        ("# Release draft\nnext", "\\# Release draft  \nnext"),
        ("Opening\n# Release draft", "Opening  \n\\# Release draft"),
        ("$$", r"\$$"),
        ("Opening\n$$\nClosing", "Opening  \n\\$$  \nClosing"),
    ];
    let headings_and_quotes = [
        (ParagraphType::H2, "Real heading", "## Real heading"),
        (ParagraphType::Quote, "Real quote", "> Real quote"),
    ];
    let lists = [
        (
            ListType::Bulleted,
            false,
            "# Literal in bullet\n- continuation [draft]",
            "- \\# Literal in bullet  \n  \\- continuation \\[draft\\]",
        ),
        (
            ListType::Numbered,
            false,
            "1. Literal in order\n$$",
            "1. 1\\. Literal in order  \n   \\$$",
        ),
        (
            ListType::Todo,
            false,
            "# Release [draft]",
            r"- [ ] \# Release \[draft\]",
        ),
        (
            ListType::Todo,
            true,
            "1. Literal *note*\n+ Plus",
            "- [x] 1\\. Literal \\*note\\*  \n  \\+ Plus",
        ),
    ];
    let mut store = DesktopDocStore::seed_showcase(TODAY);
    let id = ImportedDoc::read(
        ImportFormat::Markdown,
        file("Release.md", "# Release"),
        TIME,
    )?
    .install(&mut store, TIME)?;
    let entry = store.get_doc(&id).context("Document")?;
    let mut edit = PageDocSession::new(&id, 285)?;
    edit.apply_remote_update_v1(&entry.session.encode_update_v1()?)?;

    let vacant = entry
        .snapshot
        .root
        .as_ref()
        .context("Document root")?
        .children
        .iter()
        .find(|node| node.id == entry.note_id)
        .and_then(|note| note.children.first())
        .context("Empty paragraph")?;
    edit.delete_block_subtree(&entry.note_id, &vacant.id, TIME as u64)?;
    let mut expected = Vec::new();
    let mut lines = vec!["# Release"];
    for (kind, text, line) in paragraphs
        .map(|(text, line)| (ParagraphType::Text, text, line))
        .into_iter()
        .chain(headings_and_quotes)
    {
        edit.add_block(
            &format!("paragraph-{}", expected.len()),
            BlockSpec::Paragraph {
                paragraph_type: kind,
                text: text.into(),
            },
            Some(&entry.note_id),
            None,
            TIME as u64,
        )?;
        expected.push(("affine:paragraph", kind.as_str(), text, false));
        lines.push(line);
    }
    for (kind, checked, text, line) in lists {
        edit.add_block(
            &format!("list-{}", expected.len()),
            BlockSpec::List {
                list_type: kind,
                text: text.into(),
                checked,
                order: None,
            },
            Some(&entry.note_id),
            None,
            TIME as u64,
        )?;
        expected.push(("affine:list", kind.as_str(), text, checked));
        lines.push(line);
    }
    assert!(store.apply_remote_doc_update(&id, &edit.encode_update_v1()?));

    for format in [ExportFormat::Markdown, ExportFormat::CopyMarkdown] {
        let entry = store.get_doc(&id).context("Edited document")?;
        let space = &store.active_workspace().id;
        let output = export(entry, format, &store, "https://app.affine.pro", space, None)?;
        let markdown = std::str::from_utf8(&output.bytes)?;
        assert_eq!(
            markdown
                .lines()
                .filter(|line| !line.is_empty())
                .collect::<Vec<_>>(),
            lines
                .iter()
                .flat_map(|line| line.lines())
                .collect::<Vec<_>>(),
        );
        let imported = ImportedDoc::read(
            ImportFormat::Markdown,
            SourceFile {
                name: output.name,
                bytes: output.bytes,
            },
            TIME,
        )?;
        let snapshot = imported.page.read_page_snapshot()?;
        let root = snapshot.root.context("Imported document root")?;
        let note = root
            .children
            .iter()
            .find(|node| node.is_page_visible_note())
            .context("Imported note")?;
        let actual = note
            .children
            .iter()
            .map(|node| {
                ensure!(
                    node.children.is_empty(),
                    "Unexpected children in {}",
                    node.flavour
                );
                let (kind, text, checked) = match &node.content {
                    BlockContent::Paragraph { kind, text, .. } => (kind.as_str(), text, false),
                    BlockContent::List {
                        kind,
                        checked,
                        text,
                        ..
                    } => (kind.as_str(), text, *checked),
                    _ => bail!("Unexpected imported block: {}", node.flavour),
                };
                Ok((node.flavour.as_str(), kind, text.plain.as_str(), checked))
            })
            .collect::<Result<Vec<_>>>()?;
        assert_eq!(actual, expected);
    }
    Ok(())
}

#[test]
fn markdown_roundtrip_keeps_list_continuations_children_and_long_code_fences() -> Result<()> {
    let mut store = DesktopDocStore::seed_showcase(TODAY);
    let original = "# Notes\n\n- Parent  \n  \\# continuation\n    1. Child\n        - [x] Grandchild\n- Sibling\n\n````markdown\nExample:\n```rust\nfn main() {}\n```\n````\n\n~~~text\nTilde fence\n~~~\n";
    let first = ImportedDoc::read(ImportFormat::Markdown, file("Notes.md", original), TIME)?
        .install(&mut store, TIME)?;
    let entry = store.get_doc(&first).context("First import")?;
    let md = export(
        entry,
        ExportFormat::Markdown,
        &store,
        "https://app.affine.pro",
        &store.active_workspace().id,
        None,
    )?;
    let text = std::str::from_utf8(&md.bytes)?;
    assert!(text.contains("- Parent  \n  \\# continuation\n  1. Child\n     - [x] Grandchild"));
    assert!(text.contains("````markdown\nExample:\n```rust\nfn main() {}\n```\n````"));
    let second = ImportedDoc::read(
        ImportFormat::Markdown,
        SourceFile {
            name: md.name,
            bytes: md.bytes,
        },
        TIME,
    )?
    .install(&mut store, TIME)?;
    for id in [first, second] {
        let entry = store.get_doc(&id).context("Imported entry")?;
        let root = entry.snapshot.root.as_ref().context("Root")?;
        let parent = root.walk().find(|block| matches!(&block.content, BlockContent::List { text, .. } if text.plain == "Parent\n# continuation")).context("Parent")?;
        let child = parent.children.first().context("Child")?;
        let grandchild = child.children.first().context("Grandchild")?;
        assert_eq!(parent.children.len(), 1);
        assert_eq!(child.children.len(), 1);
        use blocksuite_playground_doc::schema::ListType;
        assert!(
            matches!(&child.content, BlockContent::List { kind: ListType::Numbered, text, .. } if text.plain == "Child")
        );
        assert!(
            matches!(&grandchild.content, BlockContent::List { kind: ListType::Todo, checked: true, text, .. } if text.plain == "Grandchild")
        );
        let codes: Vec<_> = root
            .walk()
            .filter_map(|node| match &node.content {
                BlockContent::Code { language, text, .. } => {
                    Some((language.as_str(), text.as_str()))
                }
                _ => None,
            })
            .collect();
        assert_eq!(
            codes,
            [
                ("markdown", "Example:\n```rust\nfn main() {}\n```"),
                ("text", "Tilde fence")
            ]
        );
    }
    Ok(())
}

#[test]
fn document_exports_link_cards_and_expand_synced_content_one_level() -> Result<()> {
    let mut store = DesktopDocStore::seed_showcase(TODAY);
    let parent = ImportedDoc::read(ImportFormat::Markdown, file("Parent.md", "# Parent"), TIME)?
        .install(&mut store, TIME)?;
    let child = ImportedDoc::read(
        ImportFormat::Markdown,
        file("Shared.md", "# Shared & Notes\n\nShared body"),
        TIME,
    )?
    .install(&mut store, TIME)?;
    let synced = |id: &str| BlockSpec::EmbedSyncedDoc {
        page_id: id.into(),
        caption: String::new(),
    };
    for (id, specs) in [
        (
            &parent,
            vec![
                BlockSpec::EmbedLinkedDoc {
                    page_id: child.clone(),
                    style: "horizontal".into(),
                    caption: String::new(),
                },
                synced(&child),
                synced(&parent),
                synced("missing"),
            ],
        ),
        (&child, vec![synced(&parent)]),
    ] {
        let entry = store.get_doc(id).context("Document")?;
        let mut edit = PageDocSession::new(id, 285)?;
        edit.apply_remote_update_v1(&entry.session.encode_update_v1()?)?;
        for (index, spec) in specs.into_iter().enumerate() {
            edit.add_block(
                &format!("card-{index}"),
                spec,
                Some(&entry.note_id),
                None,
                TIME as u64,
            )?;
        }
        assert!(store.apply_remote_doc_update(id, &edit.encode_update_v1()?));
    }

    let entry = store.get_doc(&parent).context("Parent")?;
    let origin = "https://app.affine.pro";
    let space = &store.active_workspace().id;
    for format in [ExportFormat::Markdown, ExportFormat::Html] {
        let file = export(entry, format, &store, origin, space, None)?;
        let content = std::str::from_utf8(&file.bytes)?;
        let link = |id: &str, title: &str| {
            let url = format!("{origin}/workspace/{space}/{id}");
            if format == ExportFormat::Html {
                format!("<p><a href=\"{url}\">{title}</a></p>")
            } else {
                format!("[{title}]({url})")
            }
        };
        let child_title = if format == ExportFormat::Html {
            "Shared &amp; Notes"
        } else {
            "Shared & Notes"
        };
        assert_eq!(content.matches("Shared body").count(), 1);
        assert_eq!(content.matches(&link(&child, child_title)).count(), 1);
        assert_eq!(content.matches(&link(&parent, "Parent")).count(), 2);
        assert!(content.contains(&link("missing", "Untitled")));
        assert!(content.find(&link(&child, child_title)) < content.find("Shared body"));
    }
    Ok(())
}
