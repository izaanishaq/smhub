//! Canvas tool and key tests: the eraser, mind map placement, the link picker, arrow nudges and
//! mind map navigation, typing over a mind map node, the `[` / `]` layer steps, and the `K`
//! slicer toggle.

use blocksuite_playground_doc::read::{BlockContent, MindmapStyle, SurfaceElementKind};
use ui::{KeyDownEvent, Keystroke, Modifiers, MouseButton};

use crate::directory::EditorDocMode;

use super::{
    EdgelessTool, SpatialItemKind,
    edgeless_toolbar_tests::{ToolbarView, start_edgeless_toolbar_view},
    find_surface_element,
};

fn press_key(view: &ToolbarView, key: &str, key_char: Option<&str>, shift: bool) -> bool {
    let (platform, app, win, hw) = view;
    let event = KeyDownEvent {
        keystroke: Keystroke {
            modifiers: Modifiers {
                shift,
                ..Modifiers::default()
            },
            key: key.into(),
            key_char: key_char.map(Into::into),
        },
        is_held: false,
        prefer_character_input: false,
    };
    let consumed = app
        .update(|cx| win.update(cx, |v, w, cx| v.edgeless_key_down(&event, w, cx)))
        .unwrap();
    platform.run_until_parked();
    hw.request_frame();
    consumed
}

/// Screen point of a world point under the test camera.
fn screen(view: &ToolbarView, world: (f32, f32)) -> ui::Point<ui::Pixels> {
    let (_, app, win, _) = view;
    app.update(|cx| {
        win.update(cx, |v, _, _| {
            let origin = ui::point(ui::px(0.0), ui::px(crate::TOPBAR_HEIGHT));
            v.edgeless
                .camera
                .world_to_screen(ui::point(ui::px(world.0), ui::px(world.1)), origin)
        })
    })
    .unwrap()
}

/// Press at `from`, move through `path` with the button held, and release at the last point
/// unless `cancel` presses `Escape` first.
fn drag(view: &ToolbarView, from: (f32, f32), path: &[(f32, f32)], cancel: bool) {
    let (platform, app, win, hw) = view;
    let start = screen(view, from);
    let points: Vec<_> = path.iter().map(|&p| screen(view, p)).collect();
    app.update(|cx| {
        win.update(cx, |v, w, cx| {
            v.on_edgeless_left_down(
                &ui::MouseDownEvent {
                    button: MouseButton::Left,
                    position: start,
                    modifiers: Modifiers::default(),
                    click_count: 1,
                    first_mouse: false,
                },
                w,
                cx,
            );
            for &position in &points {
                v.on_edgeless_pointer_move(
                    &ui::MouseMoveEvent {
                        position,
                        pressed_button: Some(MouseButton::Left),
                        modifiers: Modifiers::default(),
                    },
                    w,
                    cx,
                );
            }
        })
    })
    .unwrap();
    if cancel {
        press_key(view, "escape", None, false);
    }
    let end = points.last().copied().unwrap_or(start);
    app.update(|cx| {
        win.update(cx, |v, w, cx| {
            v.on_edgeless_left_up(
                &ui::MouseUpEvent {
                    button: MouseButton::Left,
                    position: end,
                    modifiers: Modifiers::default(),
                    click_count: 1,
                },
                w,
                cx,
            )
        })
    })
    .unwrap();
    platform.run_until_parked();
    hw.request_frame();
}

fn with_view<R>(
    view: &ToolbarView,
    f: impl FnOnce(
        &mut crate::PlaygroundView,
        &mut ui::Window,
        &mut ui::Context<crate::PlaygroundView>,
    ) -> R,
) -> R {
    let (platform, app, win, hw) = view;
    let out = app.update(|cx| win.update(cx, f)).unwrap();
    platform.run_until_parked();
    hw.request_frame();
    out
}

fn undo(view: &ToolbarView) {
    with_view(view, |v, _, cx| {
        let commit = v
            .page_mut()
            .ok()
            .and_then(|page| page.undo().ok().flatten());
        if let Some(commit) = commit {
            v.did_edgeless_doc_commit(commit, cx);
        }
    });
}

fn has_element(view: &ToolbarView, id: &str) -> bool {
    with_view(view, |v, _, _| {
        v.snapshot
            .as_deref()
            .is_some_and(|snap| find_surface_element(snap, id).is_some())
    })
}

fn xywh(view: &ToolbarView, id: &str) -> [f64; 4] {
    with_view(view, |v, _, _| {
        let snap = v.snapshot.as_deref().unwrap();
        match &find_surface_element(snap, id).unwrap().1.kind {
            SurfaceElementKind::Shape(s) => s.xywh,
            other => panic!("{id} is no shape: {other:?}"),
        }
    })
}

#[test]
fn eraser_deletes_crossed_items_in_one_undo_step_and_escape_cancels() {
    let view = start_edgeless_toolbar_view();
    assert!(press_key(&view, "e", Some("e"), false));
    assert_eq!(
        with_view(&view, |v, _, _| v.edgeless.authoring.tool),
        EdgelessTool::Eraser
    );

    // `Escape` in the middle of a drag drops it and deletes nothing.
    drag(
        &view,
        (400.0, 200.0),
        &[(430.0, 200.0), (450.0, 200.0)],
        true,
    );
    assert!(has_element(&view, "shape-a"));

    press_key(&view, "e", Some("e"), false);
    // The first step stays inside `shape-b`, so only crossing the edge of `shape-a` erases.
    drag(&view, (700.0, 220.0), &[(720.0, 222.0)], false);
    assert!(has_element(&view, "shape-b"));
    drag(
        &view,
        (400.0, 200.0),
        &[(430.0, 200.0), (450.0, 201.0)],
        false,
    );
    assert!(!has_element(&view, "shape-a"));
    assert!(has_element(&view, "shape-c"));
    undo(&view);
    assert!(has_element(&view, "shape-a"));
}

#[test]
fn mindmap_tool_places_the_chosen_style_and_link_picker_inserts_a_card() {
    let view = start_edgeless_toolbar_view();
    with_view(&view, |v, w, cx| {
        v.edgeless_select_tool(EdgelessTool::Mindmap(MindmapStyle::Two), w, cx)
    });
    let snap = with_view(&view, |_, w, _| w.frame_snapshot().clone());
    for id in [
        "mindmap_menu",
        "mindmap.style_2",
        "eraser",
        "link",
        "mindmap",
    ] {
        let key = format!("chrome.edgeless_toolbar.{id}");
        assert!(snap.elements.contains_key(&key), "missing {key}");
    }
    let before = with_view(&view, |v, _, _| v.doc_rev);
    drag(&view, (300.0, 700.0), &[], false);
    let (tool, mindmaps, selected) = with_view(&view, |v, _, _| {
        let snap = v.snapshot.as_deref().unwrap();
        let mindmaps: Vec<_> = snap
            .root
            .as_ref()
            .unwrap()
            .walk()
            .filter_map(|n| match &n.content {
                BlockContent::Surface { elements, .. } => Some(elements.clone()),
                _ => None,
            })
            .flatten()
            .filter_map(|el| match el.kind {
                SurfaceElementKind::Mindmap(mm) if mm.style == MindmapStyle::Two => Some(mm),
                _ => None,
            })
            .collect();
        (
            v.edgeless.authoring.tool,
            mindmaps,
            v.edgeless.authoring.selection.clone(),
        )
    });
    assert_eq!(tool, EdgelessTool::Select);
    assert_eq!(mindmaps.len(), 1);
    assert_eq!(mindmaps[0].nodes.len(), 4);
    assert!(selected.iter().all(|id| mindmaps[0].nodes.contains_key(id)));
    assert_eq!(with_view(&view, |v, _, _| v.doc_rev), before + 1);
    undo(&view);
    assert!(selected.iter().all(|id| !has_element(&view, id)));

    // `@` opens the picker. `Enter` inserts the first document as a vertical card.
    let target = with_view(&view, |v, _, _| {
        v.create_linked_doc("Roadmap", EditorDocMode::Page, None)
            .unwrap()
            .id
            .as_str()
            .to_owned()
    });
    with_view(&view, |v, _, cx| v.edgeless_set_selection([], cx));
    assert!(press_key(&view, "2", Some("@"), true));
    for ch in ["R", "o", "a", "d"] {
        assert!(press_key(&view, ch, Some(ch), false));
    }
    let snap = with_view(&view, |_, w, _| w.frame_snapshot().clone());
    assert!(snap.elements.contains_key("edgeless.link_picker.item.0"));
    assert!(press_key(&view, "enter", None, false));
    let card = with_view(&view, |v, _, _| {
        assert!(v.edgeless.authoring.link_picker.is_none());
        let id = v
            .edgeless
            .authoring
            .selection
            .iter()
            .next()
            .cloned()
            .unwrap();
        v.snapshot.as_deref().unwrap().block(&id).unwrap().clone()
    });
    match &card.content {
        BlockContent::EmbedLinkedDoc { page_id, .. } => assert_eq!(page_id, &target),
        other => panic!("not a linked card: {other:?}"),
    }
    assert_eq!(
        card.props
            .get("prop:xywh")
            .and_then(|v| v.as_str())
            .map(|s| s.contains("364")),
        Some(true)
    );
    undo(&view);
    assert!(with_view(&view, |v, _, _| v
        .snapshot
        .as_deref()
        .unwrap()
        .block(&card.id)
        .is_none()));
}

#[test]
fn arrows_nudge_or_walk_mind_maps_and_typing_rewrites_a_node() {
    let view = start_edgeless_toolbar_view();
    with_view(&view, |v, _, cx| {
        v.edgeless_set_selection(["shape-c".into()], cx)
    });
    let start = xywh(&view, "shape-c");
    let cases: &[(&str, bool, [f64; 2])] = &[
        ("right", false, [1.0, 0.0]),
        ("down", true, [1.0, 10.0]),
        ("left", true, [-9.0, 10.0]),
        ("up", false, [-9.0, 9.0]),
    ];
    for (key, shift, [dx, dy]) in cases {
        assert!(press_key(&view, key, None, *shift));
        let now = xywh(&view, "shape-c");
        assert_eq!([now[0] - start[0], now[1] - start[1]], [*dx, *dy], "{key}");
    }
    undo(&view);
    let after_undo = xywh(&view, "shape-c");
    assert_eq!(
        [after_undo[0] - start[0], after_undo[1] - start[1]],
        [-9.0, 10.0]
    );

    // Nothing selected: arrows pass the canvas.
    with_view(&view, |v, _, cx| v.edgeless_set_selection([], cx));
    assert!(!press_key(&view, "right", None, false));

    with_view(&view, |v, _, cx| {
        v.edgeless_set_selection(["mm-root".into()], cx)
    });
    for (key, expected) in [
        ("right", "mm-c1"),
        ("down", "mm-c2"),
        ("down", "mm-c2"),
        ("up", "mm-c1"),
        ("left", "mm-root"),
    ] {
        assert!(press_key(&view, key, None, false));
        let selected = with_view(&view, |v, _, _| v.edgeless.authoring.selection.clone());
        assert_eq!(
            selected.into_iter().collect::<Vec<_>>(),
            [expected],
            "{key}"
        );
    }

    with_view(&view, |v, _, cx| {
        v.edgeless_set_selection(["mm-c1".into()], cx)
    });
    assert!(press_key(&view, "x", Some("x"), false));
    let editing = with_view(&view, |v, w, cx| {
        let text = v
            .edgeless
            .authoring
            .label_editor()
            .map(|ed| ed.input.text.clone());
        v.edgeless_commit_inline_edit(w, cx);
        text
    });
    assert_eq!(editing.as_deref(), Some("x"));
    let label = with_view(&view, |v, _, _| {
        match &find_surface_element(v.snapshot.as_deref().unwrap(), "mm-c1")
            .unwrap()
            .1
            .kind
        {
            SurfaceElementKind::Shape(s) => s.text.plain.clone(),
            _ => String::new(),
        }
    });
    assert_eq!(label, "x");
}

#[test]
fn shifted_characters_start_a_mind_map_label_and_one_undo_restores_it() {
    let view = start_edgeless_toolbar_view();
    let label = |view: &ToolbarView| {
        with_view(view, |v, _, _| {
            match &find_surface_element(v.snapshot.as_deref().unwrap(), "mm-c1")
                .unwrap()
                .1
                .kind
            {
                SurfaceElementKind::Shape(s) => s.text.plain.clone(),
                _ => String::new(),
            }
        })
    };
    let original = label(&view);
    for (key, typed, rest, expected) in [("r", "R", "oadmap", "Roadmap"), ("/", "?", "", "?")] {
        with_view(&view, |v, _, cx| {
            v.edgeless_set_selection(["mm-c1".into()], cx)
        });
        assert!(press_key(&view, key, Some(typed), true), "{typed}");
        with_view(&view, |v, w, cx| {
            ui::EntityInputHandler::replace_text_in_range(v, None, rest, w, cx);
            v.edgeless_commit_inline_edit(w, cx);
        });
        assert_eq!(label(&view), expected);
        undo(&view);
        assert_eq!(label(&view), original, "{typed}");
    }
}

#[test]
fn bracket_keys_step_one_layer_and_pass_through_when_nothing_moves() {
    let view = start_edgeless_toolbar_view();
    let order = |view: &ToolbarView| {
        with_view(view, |v, _, _| {
            v.edgeless
                .authoring
                .painted_items
                .iter()
                .filter(|i| !i.kind.is_block() && i.kind != SpatialItemKind::Group)
                .map(|i| i.id.clone())
                .collect::<Vec<_>>()
        })
    };
    let position = |order: &[String], id: &str| order.iter().position(|i| i == id).unwrap();
    let before = order(&view);
    with_view(&view, |v, _, cx| {
        v.edgeless_set_selection(["shape-a".into()], cx)
    });
    assert!(press_key(&view, "]", Some("]"), false));
    let forward = order(&view);
    assert_eq!(
        position(&forward, "shape-a"),
        position(&before, "shape-a") + 1
    );
    assert!(press_key(&view, "[", Some("["), false));
    assert_eq!(order(&view), before);

    // No selection, a locked selection, or a modifier: the key passes through.
    assert!(!press_key(&view, "]", Some("}"), true));
    with_view(&view, |v, _, cx| v.edgeless_set_selection([], cx));
    assert!(!press_key(&view, "]", Some("]"), false));
    with_view(&view, |v, _, cx| {
        v.edgeless_set_selection(["shape-a".into()], cx);
        v.edgeless_toggle_lock_selection(cx);
    });
    assert!(!press_key(&view, "[", Some("["), false));
    assert_eq!(order(&view), before);
}

#[test]
fn slicer_keys_toggle_only_for_one_unlocked_note() {
    let view = start_edgeless_toolbar_view();
    let slicer =
        |view: &ToolbarView| with_view(view, |v, _, _| v.edgeless.authoring.note_slicer.clone());
    with_view(&view, |v, _, cx| {
        v.edgeless_set_selection(["note-main".into()], cx)
    });
    for (key, on) in [("k", true), ("k", false), ("-", true), ("-", false)] {
        assert!(press_key(&view, key, Some(key), false));
        assert_eq!(slicer(&view).is_some(), on, "{key}");
    }
    assert!(press_key(&view, "k", Some("k"), false));
    with_view(&view, |v, _, cx| {
        v.edgeless_set_selection(["shape-a".into()], cx)
    });
    assert_eq!(
        slicer(&view),
        None,
        "another selection turns the slicer off"
    );
    assert!(!press_key(&view, "k", Some("k"), false));
    with_view(&view, |v, _, cx| {
        v.edgeless_set_selection(["note-main".into()], cx);
        v.edgeless_toggle_lock_selection(cx);
    });
    assert!(!press_key(&view, "-", Some("-"), false));
    assert_eq!(slicer(&view), None);
}
