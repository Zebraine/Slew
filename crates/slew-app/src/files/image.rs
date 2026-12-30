//! Save a viewport image without entering the circuit save/recovery transaction.
mod worker;
use super::{Dialog, Files, Mode, Picker, Response};
use crate::{preferences::Preferences, storage};
pub(crate) use worker::Service;

use slew_editor::i18n::tr;
use std::{
    fs,
    io::ErrorKind,
    path::{Path, PathBuf},
    time::SystemTime,
};

pub(super) struct ExportTarget {
    selected: PathBuf,
    pub(super) path: PathBuf,
    invalid: &'static str,
    pub(super) existing: Option<(u64, SystemTime)>,
}

impl ExportTarget {
    fn inspect(path: &Path, invalid: &str) -> Result<Option<(u64, SystemTime)>, String> {
        match fs::symlink_metadata(path) {
            Ok(meta) if meta.is_file() => Ok(Some((
                meta.len(),
                meta.modified().map_err(|e| e.to_string())?,
            ))),
            Ok(_) => Err(invalid.into()),
            Err(e) if e.kind() == ErrorKind::NotFound => Ok(None),
            Err(e) => Err(e.to_string()),
        }
    }

    pub(super) fn write(&self, bytes: &[u8]) -> Result<(), String> {
        storage::atomic_replace(&self.path, bytes, None, || {
            if storage::destination(&self.selected)? != self.path
                || storage::destination(&self.path)? != self.path
                || Self::inspect(&self.path, self.invalid)? != self.existing
            {
                return Err("The export destination changed. Choose the file again.".into());
            }
            if self.existing.is_some() {
                if fs::metadata(&self.path)
                    .map_err(|e| e.to_string())?
                    .permissions()
                    .readonly()
                {
                    return Err("The selected file is read-only.".into());
                }
                fs::OpenOptions::new()
                    .write(true)
                    .open(&self.path)
                    .map_err(|e| e.to_string())?;
            }
            Ok(())
        })
    }
}

impl Files {
    pub(super) fn export_target(
        &self,
        mode: Mode,
        selected: &Path,
        preferences: &Preferences,
    ) -> Result<ExportTarget, String> {
        let path = storage::destination(selected)?;
        let invalid = match mode {
            Mode::ExportImage => "Choose a .png image file.",
            Mode::ExportMemory => "Choose a regular .hex file.",
            _ => unreachable!(),
        };
        if !mode.accepts(&path) {
            return Err(invalid.into());
        }
        let recovery = preferences
            .recovery_directory()
            .and_then(|dir| dir.canonicalize().ok());
        if recovery.is_some_and(|dir| path.starts_with(dir))
            || preferences.is_config_path(&path)
            || self.storage.path.as_ref() == Some(&path)
            || self.storage.protected.as_ref() == Some(&path)
        {
            return Err("Choose a separate file outside the recovery directory.".into());
        }
        Ok(ExportTarget {
            selected: selected.to_owned(),
            invalid,
            existing: ExportTarget::inspect(&path, invalid)?,
            path,
        })
    }

    pub(super) fn respond_to_image(
        &mut self,
        dialog: Dialog,
        response: Response,
        preferences: &Preferences,
        circuit_name: &str,
    ) {
        let (target, png, preview) = match (dialog, response) {
            (
                Dialog::ImagePicker { preview, .. } | Dialog::ReplaceImage { preview, .. },
                Response::Cancel,
            ) => {
                self.dialog = Some(Dialog::ExportPreview(Some(preview)));
                return;
            }
            (_, Response::Cancel) => return,
            (Dialog::ExportPreview(Some(mut preview)), Response::Captured(encoded))
                if preview.encoding && preview.key == encoded.key && preview.proof.is_some() =>
            {
                preview.encoding = false;
                let stem = circuit_name
                    .trim()
                    .replace(|c: char| c.is_control() || r#"<>:"/\|?*"#.contains(c), "_");
                let stem = if stem.is_empty() { "circuit" } else { &stem };
                self.dialog = Some(Dialog::ImagePicker {
                    picker: Picker::new(
                        Mode::ExportImage,
                        self.directory.clone(),
                        format!("{stem}.png"),
                    ),
                    preview,
                    png: encoded.png,
                });
                return;
            }
            (Dialog::ImagePicker { png, preview, .. }, Response::Pick(path)) => {
                match self.export_target(Mode::ExportImage, &path, preferences) {
                    Ok(target) if target.existing.is_some() => {
                        self.dialog = Some(Dialog::ReplaceImage {
                            target,
                            png,
                            preview,
                        });
                        return;
                    }
                    Ok(target) => (target, png, preview),
                    Err(e) => {
                        self.image_failure(preview, &path, e);
                        return;
                    }
                }
            }
            (
                Dialog::ReplaceImage {
                    target,
                    png,
                    preview,
                },
                Response::Replace,
            ) => (target, png, preview),
            (dialog, _) => {
                self.dialog = Some(dialog);
                return;
            }
        };
        match target.write(&png) {
            Ok(()) => {
                self.dialog = Some(Dialog::ImageMessage {
                    title: "Image exported",
                    body: target.path.display().to_string(),
                })
            }
            Err(e) => self.image_failure(preview, &target.path, e),
        }
    }

    fn image_failure(
        &mut self,
        mut preview: Box<crate::dialogs::ExportPreview>,
        path: &Path,
        error: String,
    ) {
        preview.warning = Some(format!(
            "{} · {}\n{}",
            tr("Image export failed"),
            path.display(),
            tr(&error)
        ));
        self.dialog = Some(Dialog::ExportPreview(Some(preview)));
    }
}

#[cfg(test)]
mod pixels;
#[cfg(test)]
mod tests;
