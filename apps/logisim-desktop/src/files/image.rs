//! Save a viewport image without entering the circuit save/recovery transaction.
use super::{Dialog, Files, Mode, Picker, Response};
use crate::{preferences::Preferences, storage};

use logisim_editor::i18n::tr;
use std::{
    fs,
    io::ErrorKind,
    path::{Path, PathBuf},
    time::SystemTime,
};

pub(super) struct ImageTarget {
    pub(super) path: PathBuf,
    existing: Option<(u64, SystemTime)>,
}

impl ImageTarget {
    fn inspect(path: &Path) -> Result<Option<(u64, SystemTime)>, String> {
        match fs::symlink_metadata(path) {
            Ok(meta) if meta.is_file() => Ok(Some((
                meta.len(),
                meta.modified().map_err(|e| e.to_string())?,
            ))),
            Ok(_) => Err("Choose a .png image file.".into()),
            Err(e) if e.kind() == ErrorKind::NotFound => Ok(None),
            Err(e) => Err(e.to_string()),
        }
    }

    pub(super) fn write(&self, png: &[u8]) -> Result<(), String> {
        storage::atomic_replace(&self.path, png, None, || {
            if storage::destination(&self.path)? != self.path
                || Self::inspect(&self.path)? != self.existing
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
    fn image_target(
        &self,
        selected: &Path,
        preferences: &Preferences,
    ) -> Result<ImageTarget, String> {
        let path = storage::destination(selected)?;
        if !path
            .extension()
            .is_some_and(|ext| ext.eq_ignore_ascii_case("png"))
        {
            return Err("Choose a .png image file.".into());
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
        Ok(ImageTarget {
            existing: ImageTarget::inspect(&path)?,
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
        let (target, png) = match (dialog, response) {
            (dialog, Response::Wait) => {
                self.dialog = Some(dialog);
                return;
            }
            (Dialog::ImagePicker { preview, .. }, Response::Cancel) => {
                self.dialog = Some(Dialog::ExportPreview(Some(preview)));
                return;
            }
            (_, Response::Cancel) => return,
            (Dialog::ExportPreview(Some(preview)), Response::Captured(Ok(png))) => {
                // Circuit names are user content. Never allow a suggested name to
                // redirect the picker outside its current directory.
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
                    png,
                });
                return;
            }
            (Dialog::ExportPreview(_), Response::Captured(Err(error))) => {
                self.dialog = Some(Dialog::ImageMessage {
                    title: "Image export failed",
                    body: tr(&error).into(),
                });
                return;
            }
            (Dialog::ImagePicker { png, .. }, Response::Pick(path)) => {
                match self.image_target(&path, preferences) {
                    Ok(target) if target.existing.is_some() => {
                        self.dialog = Some(Dialog::ReplaceImage { target, png });
                        return;
                    }
                    Ok(target) => (target, png),
                    Err(e) => {
                        self.image_result(&path, Err(e));
                        return;
                    }
                }
            }
            (Dialog::ReplaceImage { target, png }, Response::Replace) => (target, png),
            _ => unreachable!("image export dialog returned an unrelated response"),
        };
        self.image_result(&target.path, target.write(&png));
    }

    fn image_result(&mut self, path: &Path, result: Result<(), String>) {
        let (title, body) = match result {
            Ok(()) => ("Image exported", path.display().to_string()),
            Err(error) => (
                "Image export failed",
                format!("{}\n\n{}", path.display(), tr(&error)),
            ),
        };
        self.dialog = Some(Dialog::ImageMessage { title, body });
    }
}

#[cfg(test)]
mod pixels;
#[cfg(test)]
mod tests;
