//! Dialogs carry display data and immutable targets. The host retains any
//! pending transaction (validated bytes, write guard, plugin store, job).
use super::*;
use gpui::{RenderImage, StyledImage};
use logisim_core::plugin::PluginSource;
use logisim_editor::{PluginImportTarget, RecoveryView, SnapshotState, memory::MemoryImportTarget};
use std::{path::PathBuf, sync::Arc};

pub struct PluginRow {
    pub source: PluginSource,
    pub location: String,
    pub error: Option<String>,
    pub fallback: Option<PathBuf>,
    pub changed: bool,
}
impl PluginRow {
    pub(super) fn edit(&mut self, text: &str) {
        if self.location != text {
            self.location = text.into();
            self.changed = true;
            self.error = None;
            self.fallback = None;
        }
    }
}

/// A print response returns both the exact spool bytes and a bounded
/// display texture. It never consults a newer simulation frame.
#[derive(Clone)]
pub struct Preview {
    pub png: Arc<[u8]>,
    pub image: Arc<RenderImage>,
}
impl Preview {
    pub fn from_pixmap(map: tiny_skia::Pixmap) -> Result<Self, String> {
        let png = map.encode_png().map_err(|e| e.to_string())?;
        let (w, h) = (map.width(), map.height());
        let step = w.max(h).div_ceil(4096);
        let display = image::RgbaImage::from_fn(w.div_ceil(step), h.div_ceil(step), |x, y| {
            let p = map.pixels()[((y * step) * w + x * step) as usize].demultiply();
            image::Rgba([p.blue(), p.green(), p.red(), p.alpha()])
        });
        Ok(Self {
            png: png.into(),
            image: Arc::new(RenderImage::new(vec![image::Frame::new(display)])),
        })
    }
}
pub enum HostDialog {
    Recovery(RecoveryView),
    Plugins(Vec<PluginRow>),
    PluginPicker {
        picker: Picker,
        index: usize,
        rows: Vec<PluginRow>,
    },
    Picker(Picker),
    MemoryPicker {
        picker: Picker,
        target: Box<MemoryImportTarget>,
    },
    PluginImportPicker {
        picker: Picker,
        target: Box<PluginImportTarget>,
    },
    Unsaved {
        restart: bool,
    },
    ReplaceCopy(PathBuf),
    ConfirmLegacy(PathBuf),
    Replace(PathBuf),
    PrintPreview(Preview),
    Printing {
        progress: u8,
        cancelling: bool,
    },
    ReplaceImage(PathBuf),
    ImageMessage {
        title: &'static str,
        body: String,
    },
    ReplaceSettings(PathBuf),
    ImportSettings {
        path: PathBuf,
        requests_wasmtime: bool,
    },
    SettingsMessage {
        title: &'static str,
        body: String,
    },
    Message {
        title: String,
        body: String,
    },
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Response {
    Print,
    Printed,
    Import,
    Recover,
    ConfirmPlugins,
    BrowsePlugin(usize),
    CheckPlugin(usize),
    Wait,
    Cancel,
    Save,
    Discard,
    Replace,
    Pick(PathBuf),
}
impl HostDialog {
    pub fn partial_import(report: &str) -> Self {
        Self::Message {
            title: tr("Imported supported content only").into(),
            body: tf!(
                "The original file is protected. To keep the imported subset, use Save As and choose Legacy Logisim (*.circ) for a separate file.\n\n{}",
                report
            ),
        }
    }
    pub fn external_conflict() -> Self {
        let message = "The destination changed, cannot be read, or needs overwrite confirmation. Use Save As and choose the file again.";
        Self::Message {
            title: tr("File operation failed").into(),
            body: tr(message).into(),
        }
    }
    pub fn picker(&self) -> Option<&Picker> {
        match self {
            Self::Picker(p)
            | Self::PluginPicker { picker: p, .. }
            | Self::MemoryPicker { picker: p, .. }
            | Self::PluginImportPicker { picker: p, .. } => Some(p),
            _ => None,
        }
    }
    pub(super) fn picker_mut(&mut self) -> Option<&mut Picker> {
        match self {
            Self::Picker(p)
            | Self::PluginPicker { picker: p, .. }
            | Self::MemoryPicker { picker: p, .. }
            | Self::PluginImportPicker { picker: p, .. } => Some(p),
            _ => None,
        }
    }
    pub fn suspends_simulation(&self) -> bool {
        !matches!(
            self,
            Self::PrintPreview(_)
                | Self::Printing { .. }
                | Self::ReplaceImage(_)
                | Self::ImageMessage { .. }
                | Self::ReplaceSettings(_)
                | Self::ImportSettings { .. }
                | Self::SettingsMessage { .. }
        ) && !self.picker().is_some_and(|p| {
            matches!(
                p.mode,
                Mode::Directory | Mode::Settings(_) | Mode::ExportImage
            )
        })
    }
    pub fn escape(&self) -> Option<Response> {
        // Startup must wait for an explicit choice. Do not lose the
        // recovery slot or release the close guard on a repeated Escape.
        (!matches!(
            self,
            Self::Recovery(_)
                | Self::Printing {
                    cancelling: true,
                    ..
                }
        ))
        .then_some(Response::Cancel)
    }
}
impl GpuiWorkspace {
    /// Route a host-approved action after dirty checks and path binding.
    /// Save here means the project needs a new path. Direct saves stay in
    /// the host. A false result leaves the action with the host.
    pub fn present_file(
        &mut self,
        action: FileAction,
        directory: PathBuf,
        suggested: &str,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let dialog = if action == FileAction::Print {
            match self.canvas_pixmap(1., cx).and_then(Preview::from_pixmap) {
                Ok(p) => HostDialog::PrintPreview(p),
                Err(body) => HostDialog::ImageMessage {
                    title: "Print failed",
                    body,
                },
            }
        } else {
            let Some(mode) = Mode::from_action(action) else {
                return false;
            };
            let picker = Picker::new(mode, directory, suggested);
            let m = self.model.read(cx);
            match action {
                FileAction::ImportMemory => {
                    let Some(target) = m.editor.memory_import_target() else {
                        return false;
                    };
                    HostDialog::MemoryPicker {
                        picker,
                        target: Box::new(target),
                    }
                }
                FileAction::ImportPlugin { component, import } => {
                    let Some(target) = PluginImportTarget::capture(
                        &m.editor.session,
                        &m.editor.simulation.view,
                        &m.libraries,
                        component,
                        import,
                    ) else {
                        return false;
                    };
                    HostDialog::PluginImportPicker {
                        picker,
                        target: Box::new(target),
                    }
                }
                _ => HostDialog::Picker(picker),
            }
        };
        self.present_host(dialog, w, cx);
        true
    }
    pub fn present_host(&mut self, dialog: HostDialog, w: &mut Window, cx: &mut Context<Self>) {
        self.finish_edit(w, cx);
        self.panels.stop_capture();
        self.panels.host = Some(dialog);
        self.panels.scan = self.panels.scan.wrapping_add(1);
        self.restore_focus(w, cx);
        if self.panels.picker().is_some() {
            self.picker_action(picker::Op::Refresh, w, cx)
        }
    }
    pub fn print_progress(
        &mut self,
        progress: u8,
        finished: bool,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(HostDialog::Printing { progress: p, .. }) = &mut self.panels.host {
            *p = progress.min(100);
            if finished {
                self.respond(Response::Printed, w, cx)
            }
            cx.notify()
        }
    }
    pub(super) fn respond(&mut self, r: Response, w: &mut Window, cx: &mut Context<Self>) {
        if r == Response::Wait {
            return;
        }
        let Some(dialog) = self.panels.host.take() else {
            return;
        };
        if let HostDialog::Printing { progress, .. } = dialog
            && r == Response::Cancel
        {
            self.panels.host = Some(HostDialog::Printing {
                progress,
                cancelling: true,
            })
        }
        if let HostDialog::PrintPreview(preview) = &dialog {
            cx.drop_image(preview.image.clone(), Some(w));
        }
        self.panels.responses.push((dialog, r));
        self.edit = None;
        self.restore_focus(w, cx)
    }
}
impl Ui<'_> {
    pub(super) fn host_view(&self, dialog: &HostDialog) -> Div {
        use HostDialog::*;
        let s = self.skin;
        let cancel = |k| self.btn(k, true, Event::Respond(Response::Cancel));
        let confirm = |k, r| self.primary(k, true, Event::Respond(r));
        let mut footer = self.line();
        let mut b = column().gap(s.gap());
        let title = match dialog {
            Picker(p)
            | MemoryPicker { picker: p, .. }
            | PluginPicker { picker: p, .. }
            | PluginImportPicker { picker: p, .. } => return self.picker_view(p),
            Recovery(r) => {
                b = b
                    .child(self.recovery_details(r))
                    .child(self.note(tr("Discard deletes the recovery copy.")));
                footer = footer
                    .child(self.button(
                        tr("Discard"),
                        Button::Danger,
                        true,
                        Action::Panel(Event::Respond(Response::Discard)),
                    ))
                    .child(self.primary(
                        "Recover",
                        matches!(r.state, SnapshotState::Available { .. }),
                        Event::Respond(Response::Recover),
                    ));
                tr("Recover unsaved changes?")
            }
            Plugins(rows) => {
                let help = "Choose missing plugin locations. Confirm can continue with static graphics for unresolved components.";
                b = b.child(tr(help));
                for (i, p) in rows.iter().enumerate() {
                    let mut card =
                        self.section(format!("{} {}", p.source.plugin, p.source.version));
                    for path in [&p.source.path, &p.source.fallback] {
                        if !path.is_empty() {
                            card = card.child(self.copy_line(path))
                        }
                    }
                    card = card.child(
                        self.line()
                            .child(self.field(Input::Location(i), &p.location, 4096))
                            .child(self.btn(
                                "Browse…",
                                true,
                                Event::Respond(Response::BrowsePlugin(i)),
                            ))
                            .child(self.btn(
                                "Check",
                                true,
                                Event::Respond(Response::CheckPlugin(i)),
                            )),
                    );
                    if p.changed {
                        card = card.child(
                            self.warning(tr("Location changed; Check or Confirm to validate.")),
                        )
                    } else if let Some(e) = &p.error {
                        card = card.child(self.warning(e))
                    } else {
                        card = card.child(label(tr("Plugin ready")));
                        if let Some(path) = &p.fallback {
                            card = card
                                .child(tr("Confirm to use this plugin path in the project."))
                                .child(self.copy_line(&path.to_string_lossy()))
                        }
                    }
                    b = b.child(card)
                }
                footer = footer
                    .child(cancel("Cancel"))
                    .child(confirm("Confirm", Response::ConfirmPlugins));
                tr("Locate circuit plugins")
            }
            Unsaved { restart } => {
                b = b.child(tr("This project has unsaved changes."));
                if *restart {
                    b = b.child(tr("Takes effect after restart."))
                }
                footer = footer
                    .child(cancel("Cancel"))
                    .child(self.btn("Discard changes", true, Event::Respond(Response::Discard)))
                    .child(confirm("Save", Response::Save));
                tr("Save changes?")
            }
            ConfirmLegacy(path) => {
                b = b
                    .child(path.display().to_string())
                    .child(self.note(tr(picker::LEGACY_WARNING)));
                footer = footer
                    .child(cancel("Cancel"))
                    .child(confirm("Save", Response::Save));
                tr("Save as Legacy .circ?")
            }
            Replace(path) | ReplaceSettings(path) | ReplaceImage(path) | ReplaceCopy(path) => {
                b = b.child(path.display().to_string());
                footer = footer
                    .child(cancel("Cancel"))
                    .child(confirm("Replace", Response::Replace));
                tr("Replace existing file?")
            }
            PrintPreview(p) => {
                b = b.child(
                    gpui::img(p.image.clone())
                        .object_fit(gpui::ObjectFit::Contain)
                        .w_full()
                        .h(s.px((self.panel_height() - 128.).max(60.))),
                );
                footer = footer
                    .child(cancel("Cancel"))
                    .child(confirm("Print", Response::Print));
                tr("Print Preview")
            }
            Printing {
                progress,
                cancelling,
            } => {
                b = b.child(tr("Sending to the default printer…")).child(
                    div().w_full().h(s.px(6.)).bg(color(s.p.sunken)).child(
                        div()
                            .bg(color(s.a.base))
                            .h_full()
                            .w(gpui::relative(f32::from(*progress) / 100.)),
                    ),
                );
                footer = footer.child(self.btn(
                    "Cancel",
                    !*cancelling,
                    Event::Respond(Response::Cancel),
                ));
                tr("Print")
            }
            ImportSettings {
                path,
                requests_wasmtime,
            } => {
                let name = path.file_name().unwrap_or_default().to_string_lossy();
                b = b.child(tf!(
                    "Replace your current preferences with the settings in {}? Your circuit, recent projects, window and panel layout are preserved.",
                    name
                ));
                if *requests_wasmtime {
                    let help = "After restart, Wasmtime may take about 0.5 s to compile the course plugin on an empty cache. Fuel pause points can differ. Legacy plugins and builds without Wasmtime use wasmi.";
                    b = b.child(tr(help))
                }
                footer = footer
                    .child(cancel("Cancel"))
                    .child(confirm("Import settings", Response::Import));
                tr("Import settings?")
            }
            Message { title, body } => {
                b = b.child(body.clone());
                footer = footer.child(cancel("Close"));
                title
            }
            ImageMessage { title, body } | SettingsMessage { title, body } => {
                b = b.child(body.clone());
                footer = footer.child(cancel("Close"));
                tr(title)
            }
        };
        self.frame(title, b, footer)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn escape_never_confirms_or_discards_and_cancel_print_is_one_shot() {
        for d in [
            HostDialog::Unsaved { restart: true },
            HostDialog::ConfirmLegacy("target.circ".into()),
            HostDialog::external_conflict(),
            HostDialog::partial_import("test"),
            HostDialog::Plugins(vec![]),
        ] {
            assert!(d.suspends_simulation());
            assert_eq!(d.escape(), Some(Response::Cancel))
        }
        let recovery = HostDialog::Recovery(RecoveryView::default());
        assert_eq!(recovery.escape(), None);
        for d in [
            HostDialog::Printing {
                progress: 2,
                cancelling: false,
            },
            HostDialog::Picker(Picker::new(Mode::Directory, PathBuf::new(), "")),
            HostDialog::ReplaceSettings("settings.json".into()),
            HostDialog::ReplaceImage("view.png".into()),
        ] {
            assert!(!d.suspends_simulation());
            assert_eq!(d.escape(), Some(Response::Cancel))
        }
        assert_eq!(
            HostDialog::Printing {
                progress: 40,
                cancelling: true
            }
            .escape(),
            None
        )
    }
    #[test]
    fn preview_retains_original_png_and_uses_straight_bgra_pixels() {
        let mut map = tiny_skia::Pixmap::new(4, 2).unwrap();
        map.fill(tiny_skia::Color::from_rgba8(255, 0, 0, 128));
        let original = map.encode_png().unwrap();
        let preview = Preview::from_pixmap(map).unwrap();
        assert_eq!(preview.png.as_ref(), original);
        assert_eq!(&preview.image.as_bytes(0).unwrap()[..4], &[0, 0, 255, 128])
    }
}
