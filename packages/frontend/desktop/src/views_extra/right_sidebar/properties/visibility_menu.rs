use std::rc::Rc;

use ui::{App, Div, InteractiveElement, ParentElement, Styled, div, px};
use ui_tokens::{
    ThemeMode,
    icons::{self, IconDef},
};

use super::{
    custom_rows::{KINDS, Menu, Panel, Row, activate, builtin_icon, close_menu, icon},
    row_order::OrderedRow,
};

const VISIBILITY: [(&str, &str, IconDef); 3] = [
    ("always-show", "Always show", icons::VIEW),
    ("hide-when-empty", "Hide when empty", icons::INVISIBLE),
    ("always-hide", "Always hide", icons::INVISIBLE),
];

impl Panel<'_> {
    pub(super) fn add_menu(&mut self, rows: &[OrderedRow<'_>]) -> Div {
        let input = self.input("create.name", "", "Property name", None, false);
        let mut menu = self
            .menu("create")
            .child(input.clone())
            .child(self.menu_label("Type"));
        for (kind, label, glyph) in KINDS {
            let (button, stop) = self.control(&format!("create.{kind}"), label, Some(glyph));
            let controls = self.controls.clone();
            let input = input.clone();
            let shell = self.properties.shell.clone();
            let doc = self.properties.doc.clone();
            let workspace = self.properties.workspace.clone();
            menu = menu.child(activate(button, stop, move |window, app| {
                let name = input.read(app).text();
                let name = if name.trim().is_empty() { label } else { &name };
                let created = shell.update(app, |shell, cx| {
                    if shell.state.store.active_workspace().id != workspace {
                        return false;
                    }
                    let created = shell
                        .state
                        .store
                        .create_custom_property(&doc, name, kind)
                        .is_some();
                    if created {
                        shell.flush_persistence();
                        cx.notify();
                    }
                    created
                });
                if created {
                    close_menu(&controls, window, app);
                }
            }));
        }
        for row in rows.iter().copied().filter(|row| row.hidden()) {
            let (id, label, icon) = match row {
                OrderedRow::Custom(row) => (row.info.id.as_str(), row.label, row.icon),
                OrderedRow::Builtin(row) => (row.id, row.label, builtin_icon(row.id)),
            };
            let (button, stop) = self.control(&format!("show.{id}"), label, Some(icon));
            let controls = self.controls.clone();
            let edit = self.edit(id);
            menu = menu.child(activate(button, stop, move |window, app| {
                edit(None, Some("always-show"), false, app);
                close_menu(&controls, window, app);
            }));
        }
        menu
    }

    pub(super) fn edit_menu(&mut self, row: Row<'_>) -> Div {
        let edit = self.edit(&row.info.id);
        let field = self.input(
            &format!("{}.edit.name", row.info.id),
            row.label,
            "Property name",
            Some(Rc::new(move |value, app| {
                edit(Some(&value), None, false, app)
            })),
            false,
        );
        let mut menu = self
            .menu("edit")
            .child(field)
            .child(self.menu_label(&format!("Type  {}", row.kind)))
            .child(self.menu_label("Visibility"));
        let palette = self.properties.palette;
        let theme = if palette.bg_canvas.l < 0.5 {
            ThemeMode::Dark
        } else {
            ThemeMode::Light
        };
        let tokens = crate::theme_tokens_for(theme);
        let icon_primary =
            crate::theme_color(tokens, "--affine-v2-icon-primary", tokens.text_secondary);
        for (mode, label, glyph) in VISIBILITY {
            let selected = row.info.show.as_deref().unwrap_or("always-show") == mode;
            let color = if selected {
                palette.accent
            } else {
                icon_primary
            };
            let (button, stop) = self.control_row(&format!("visibility.{mode}"));
            let prefix = self.properties.location.snapshot_prefix();
            let button = button
                // The focus border supplies one pixel of the four-pixel inset.
                .pl(px(3.0))
                .gap(px(8.0))
                .child(icon(glyph, color).size(px(20.0)))
                .child(
                    div()
                        .snapshot(
                            ui::snap_id!("{prefix}.custom.visibility.{mode}.label"),
                            None,
                        )
                        .truncate()
                        .child(label),
                );
            let button = if selected {
                button
                    .text_color(palette.accent)
                    .child(div().flex_1())
                    .child(icon(icons::DONE, color).size(px(20.0)))
            } else {
                button
            };
            let controls = self.controls.clone();
            let edit = self.edit(&row.info.id);
            menu = menu.child(activate(button, stop, move |window, app| {
                close_menu(&controls, window, app);
                edit(None, Some(mode), false, app);
            }));
        }
        let (button, stop) = self.control("delete", "Delete property", Some(icons::DELETE));
        let controls = self.controls.clone();
        let id = row.info.id.clone();
        menu.child(activate(
            button.text_color(self.properties.palette.danger),
            stop,
            move |window, app| {
                controls.update(app, |state, cx| {
                    if let Some((menu, anchor)) = &mut state.menu {
                        anchor.handle.focus(window, cx);
                        *menu = Menu::Delete(id.clone());
                        cx.notify();
                    }
                });
            },
        ))
    }

    pub(super) fn delete_menu(&mut self, row: Row<'_>) -> Div {
        let (button, stop) = self.control("delete.confirm", "Delete property", Some(icons::DELETE));
        let controls = self.controls.clone();
        let edit = self.edit(&row.info.id);
        let (cancel, cancel_stop) = self.control("delete.cancel", "Cancel", None);
        let cancel_controls = controls.clone();
        self.menu("delete")
            .child(self.menu_label("Delete this property from all documents?"))
            .child(activate(
                button.text_color(self.properties.palette.danger),
                stop,
                move |window, app| {
                    close_menu(&controls, window, app);
                    edit(None, None, true, app);
                },
            ))
            .child(activate(cancel, cancel_stop, move |window, app| {
                close_menu(&cancel_controls, window, app);
            }))
    }

    fn edit(
        &self,
        id: &str,
    ) -> impl Fn(Option<&str>, Option<&str>, bool, &mut App) -> bool + use<> {
        let shell = self.properties.shell.clone();
        let workspace = self.properties.workspace.clone();
        let doc = self.properties.doc.clone();
        let property = id.to_owned();
        move |name, visibility, delete, app| {
            shell.update(app, |shell, cx| {
                if shell.state.store.active_workspace().id == workspace
                    && shell
                        .state
                        .store
                        .edit_custom_property(&doc, &property, name, visibility, delete)
                {
                    shell.flush_persistence();
                    cx.notify();
                    return true;
                }
                false
            })
        }
    }
}
