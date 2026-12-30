#![forbid(unsafe_code)]
//! Keep the session's picker and its continuation alive until Rune answers.
//! A failed system or built-in picker falls back once to the other mode.
use super::{HostDialog, Response, State, picker};
use picker::{Format, Mode, Picker};
use rune::{FileDialogOptions, FileDialogResult, Tx};
use slew_editor::i18n::{tr, with_language};
use std::path::Path;

#[derive(Default, PartialEq)]
pub(super) enum Dialog {
    #[default]
    Idle,
    Queued,
    Waiting,
}

fn options(picker: &Picker) -> FileDialogOptions {
    let mode = picker.mode;
    let (title, description) = mode.text();
    let options = FileDialogOptions {
        title: tr(title).into(),
        directory: picker.directory.is_dir().then(|| picker.directory.clone()),
        file_name: mode.saving().then(|| picker.filename.clone()),
        ..Default::default()
    };
    match mode {
        Mode::BundleDirectory | Mode::LibraryDirectory | Mode::Directory => options,
        Mode::Open => options.filter(tr(description), &["lrs", "circ", "lrsb"]),
        Mode::Save(first) => {
            let other = if first == Format::Lrs {
                Format::Circ
            } else {
                Format::Lrs
            };
            options
                .filter_label(tr("Save as type"))
                .filter(first.label(), &[first.extension()])
                .filter(other.label(), &[other.extension()])
        }
        Mode::InstallLibrary => options.filter(tr(description), &["lrs", "wasm"]),
        Mode::NativeLibrary => options.filter(tr(description), &["lrs"]),
        Mode::Library => options.filter(Format::Circ.label(), &["circ"]),
        Mode::Plugin => options.filter(tr("Wasm plugins (*.wasm)"), &["wasm"]),
        Mode::Memory | Mode::ExportMemory => options.filter(tr("Memory images (*.hex)"), &["hex"]),
        Mode::ExportBundle | Mode::ImportBundle | Mode::ExportImage | Mode::Settings(_) => {
            options.filter(tr(description), &[mode.extension().unwrap()])
        }
    }
}

impl State {
    pub fn native_dialog_active(&self) -> bool {
        self.shell.native != Dialog::Idle && self.panels.picker().is_some()
    }

    pub fn launch_native_dialog(&mut self, tx: &mut Tx) {
        if self.shell.native != Dialog::Queued {
            return;
        }
        let Some(picker) = self.panels.picker() else {
            self.shell.native = Dialog::Idle;
            return;
        };
        let options = with_language(self.m.settings.language, || options(picker));
        self.shell.native = Dialog::Waiting;
        match picker.mode {
            Mode::BundleDirectory | Mode::LibraryDirectory | Mode::Directory => {
                tx.open_folder(options, Self::native_answer)
            }
            Mode::Save(first) => {
                tx.save_file_with_filter(options, move |s: &mut State, result, tx| {
                    let path = result.map(|choice| {
                        choice.map(|choice| {
                            // Some portals return only a path. Prefer its explicit extension,
                            // otherwise use the selected format for an extensionless name.
                            let legacy = match choice.path.extension() {
                                Some(ext) => ext.eq_ignore_ascii_case("circ"),
                                None => (first == Format::Circ) ^ (choice.filter_index == Some(1)),
                            };
                            if let Some(picker) = s.panels.picker_mut() {
                                picker.select_format(if legacy {
                                    Format::Circ
                                } else {
                                    Format::Lrs
                                });
                            }
                            choice.path
                        })
                    });
                    s.native_answer(path, tx);
                })
            }
            mode if mode.saving() => tx.save_file(options, Self::native_answer),
            _ => tx.open_file(options, Self::native_answer),
        }
    }

    fn native_answer(&mut self, result: FileDialogResult, tx: &mut Tx) {
        if self.shell.native != Dialog::Waiting || self.session.closed() {
            return;
        }
        tx.instant();
        match result {
            Ok(Some(path)) => self.pick(picker::Op::Choose(path)),
            Ok(None) => {
                self.shell.native = Dialog::Idle;
                self.answer(Response::Cancel);
            }
            Err(_) => {
                self.shell.native = Dialog::Idle;
                if !self.shell.picker_fallback_used {
                    self.shell.picker_fallback_used = true;
                    self.pick(picker::Op::Refresh);
                }
            }
        }
    }

    pub(super) fn confirm_native_overwrite(&mut self, chosen: &Path) {
        // The OS only confirmed the selected name. If validation appended an
        // extension or resolved a different target, Slew must still ask.
        if let Some(
            HostDialog::Replace(path)
            | HostDialog::ReplaceImage(path)
            | HostDialog::ReplaceSettings(path),
        ) = &self.panels.host
            && path == chosen
            && !path
                .extension()
                .is_some_and(|ext| ext.eq_ignore_ascii_case("circ"))
        {
            self.answer(Response::Replace);
        }
    }
}
