//! Freeze one editor scene. No interaction with the GPU or a later simulation frame.
use super::{Dialog, Files, image::ImageTarget};
use logisim_ui_gpui::{GpuiWorkspace, dialogs::Preview};

pub(super) enum Target {
    Print,
    Export(ImageTarget),
}

impl Files {
    pub fn capture_canvas(&mut self, view: &GpuiWorkspace, cx: &gpui::App) {
        match self.capture.take() {
            Some(Target::Export(target)) => {
                let png = view.canvas_png(target.scale.into(), cx);
                self.exported(target, png);
            }
            Some(Target::Print) => {
                self.preview(view.canvas_pixmap(1., cx).and_then(Preview::from_pixmap))
            }
            None => {}
        }
    }
    pub(super) fn exported(&mut self, target: ImageTarget, png: Result<Vec<u8>, String>) {
        self.image_result(&target.path, png.and_then(|png| target.write(&png)))
    }
    pub(super) fn preview(&mut self, preview: Result<Preview, String>) {
        match preview {
            Ok(p) => self.dialog = Some(Dialog::PrintPreview(p)),
            Err(e) => self.print_result(Err(logisim_editor::i18n::tr(&e).into()).into()),
        }
    }
}
#[cfg(test)]
mod tests;
