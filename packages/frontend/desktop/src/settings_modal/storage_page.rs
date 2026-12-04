//! Storage summary and native local `.affine` backup export for `Settings -> Storage`.

#[cfg(not(target_arch = "wasm32"))]
use std::rc::Rc;

use ui::{App, InteractiveElement, Window};
#[cfg(not(target_arch = "wasm32"))]
use ui::{FontWeight, MouseButton, ParentElement, StatefulInteractiveElement, Styled, div, px};

use super::{
    MODAL_ID, SettingsModal, WorkspaceSummary,
    controls::{FocusStops, section},
    pages::setting_row,
};
#[cfg(not(target_arch = "wasm32"))]
use super::{
    controls::{control_row, focus_stop},
    i18n::strings_for,
};

#[cfg(not(target_arch = "wasm32"))]
const EXPORT_WORKSPACE_RUNTIME_ID: &str = "settings-storage-export";
#[cfg(not(target_arch = "wasm32"))]
const EXPORT_STATE_RUNTIME_ID: &str = "settings-storage-export-state";

#[cfg(not(target_arch = "wasm32"))]
#[derive(Clone, Default)]
struct ExportFeedback {
    status: Option<String>,
    error: Option<String>,
}

#[cfg(not(target_arch = "wasm32"))]
pub(super) fn write_unique_backup_in(
    dir: &std::path::Path,
    filename: &str,
    bytes: &[u8],
) -> anyhow::Result<std::path::PathBuf> {
    use std::io::{ErrorKind, Write as _};

    std::fs::create_dir_all(dir)?;
    let stem = filename.strip_suffix(".affine").unwrap_or(filename);
    let mut index = 1usize;
    loop {
        let candidate_name = if index == 1 {
            format!("{stem}.affine")
        } else {
            format!("{stem}-{index}.affine")
        };
        let dest = dir.join(candidate_name);
        match std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&dest)
        {
            Ok(mut file) => {
                file.write_all(bytes)?;
                file.sync_all()?;
                return Ok(dest);
            }
            Err(err) if err.kind() == ErrorKind::AlreadyExists => {
                index += 1;
            }
            Err(err) => return Err(err.into()),
        }
    }
}

#[cfg(not(target_arch = "wasm32"))]
fn deliver_backup(filename: &str, bytes: &[u8]) -> anyhow::Result<(String, usize)> {
    let dest = write_unique_backup_in(&std::env::temp_dir(), filename, bytes)?;
    Ok((dest.display().to_string(), bytes.len()))
}

#[cfg(not(target_arch = "wasm32"))]
fn format_bytes(len: usize) -> String {
    if len >= 1024 * 1024 {
        format!("{:.1} MB", len as f64 / (1024.0 * 1024.0))
    } else if len >= 1024 {
        format!("{:.1} KB", len as f64 / 1024.0)
    } else {
        format!("{len} B")
    }
}

impl SettingsModal {
    pub(super) fn workspace_storage_sections(
        &self,
        stacked: bool,
        stops: &mut FocusStops,
        window: &mut Window,
        app: &mut App,
    ) -> Vec<ui::Div> {
        let palette = self.palette;
        let shell_read = self.shell.read(app);
        let (storage, detail) = WorkspaceSummary::of(shell_read).storage;
        let snapshot_text = format!("{storage}\n{detail}");
        let panel = setting_row(storage, detail, palette)
            .snapshot(
                ui::snap_id!("desktop.settings.storage.panel"),
                Some(MODAL_ID),
            )
            .snapshot_text(snapshot_text);
        #[cfg(target_arch = "wasm32")]
        {
            let _ = (stacked, stops, window);
            vec![section(None, [panel], palette)]
        }
        #[cfg(not(target_arch = "wasm32"))]
        {
            let mut sections = vec![section(None, [panel], palette)];
            if !shell_read.state().web_chrome {
                let t = strings_for(&shell_read.state().display_language);
                let export_state = window.use_keyed_state(EXPORT_STATE_RUNTIME_ID, app, |_, _| {
                    ExportFeedback::default()
                });
                let export_snapshot = export_state.read(app).clone();

                let stop = focus_stop(EXPORT_WORKSPACE_RUNTIME_ID, stops, window, app);
                let focused = stop.handle.is_focused(window);
                let keyboard = window.last_input_was_keyboard();
                let click_focus = stop.handle.clone();
                let run_export: Rc<dyn Fn(&mut App)> = {
                    let shell = self.shell.downgrade();
                    let export_state = export_state.clone();
                    Rc::new(move |app: &mut App| {
                        let result = shell.update(app, |view, cx| {
                            let backup = view.export_active_workspace_backup(cx)?;
                            deliver_backup(&backup.filename, &backup.bytes)
                        });
                        if let Ok(outcome) = result {
                            match outcome {
                                Ok((target, len)) => {
                                    let summary =
                                        format!("Exported {target} ({})", format_bytes(len));
                                    export_state.update(app, |state, cx| {
                                        state.status = Some(summary);
                                        state.error = None;
                                        cx.notify();
                                    });
                                }
                                Err(err) => {
                                    export_state.update(app, |state, cx| {
                                        state.status = None;
                                        state.error = Some(err.to_string());
                                        cx.notify();
                                    });
                                }
                            }
                        }
                    })
                };
                let click_export = run_export.clone();
                let key_export = run_export;
                let key_stop = stop.clone();

                let export_button = div()
                    .id(EXPORT_WORKSPACE_RUNTIME_ID)
                    .snapshot(
                        ui::snap_id!("desktop.settings.storage.export"),
                        Some(MODAL_ID),
                    )
                    .snapshot_focused(focused)
                    .track_focus(&stop.handle)
                    .relative()
                    .h(px(32.0))
                    .px(px(14.0))
                    .rounded(px(8.0))
                    .bg(palette.accent)
                    .hover(move |s| s.bg(palette.accent.opacity(0.88)))
                    .border_1()
                    .border_color(if focused && keyboard {
                        palette.text_primary
                    } else {
                        ui::transparent_black()
                    })
                    .flex()
                    .items_center()
                    .justify_center()
                    .flex_shrink(0.0)
                    .cursor_pointer()
                    .text_size(px(12.0))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(ui::white())
                    .on_mouse_down(MouseButton::Left, move |_, window, app| {
                        window.focus(&click_focus, app);
                    })
                    .on_click(move |_, _, app| {
                        click_export(app);
                    })
                    .on_key_down(move |event, window, app| {
                        if matches!(event.keystroke.key.as_str(), "enter" | "space")
                            && !event.keystroke.modifiers.modified()
                        {
                            key_stop.reveal(window);
                            key_export(app);
                            window.prevent_default();
                            app.stop_propagation();
                        }
                    })
                    .child(stop.probe())
                    .child(t.export_workspace);

                let mut backup_rows = vec![control_row(
                    t.full_backup,
                    t.full_backup_desc,
                    export_button,
                    stacked,
                    palette,
                )];
                if let Some(status) = export_snapshot.status {
                    backup_rows.push(
                        div().child(
                            div()
                                .id("settings-storage-export-status")
                                .snapshot(
                                    ui::snap_id!("desktop.settings.storage.export_status"),
                                    Some(MODAL_ID),
                                )
                                .snapshot_text(status.clone())
                                .text_size(px(12.0))
                                .text_color(palette.accent)
                                .child(status),
                        ),
                    );
                } else if let Some(err) = export_snapshot.error {
                    backup_rows.push(
                        div().child(
                            div()
                                .id("settings-storage-export-status")
                                .snapshot(
                                    ui::snap_id!("desktop.settings.storage.export_status"),
                                    Some(MODAL_ID),
                                )
                                .snapshot_text(err.clone())
                                .text_size(px(12.0))
                                .text_color(palette.danger)
                                .child(err),
                        ),
                    );
                }
                sections.push(section(Some(t.backup_section), backup_rows, palette));
            }
            sections
        }
    }
}
