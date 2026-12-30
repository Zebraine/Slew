//! One bounded PNG job per desktop session. Interactive framing never submits work.
use crate::{
    background::LatestWorker,
    dialogs::{DialogState, HostDialog, Response, preview::Encoded},
};
use slew_render::{export::ExportError, text::Fonts};

pub(crate) struct Service {
    worker: Option<LatestWorker<Result<Vec<u8>, ExportError>>>,
    pending: Option<u64>,
}

impl Service {
    pub(crate) fn new(wake: impl Fn() + Send + 'static) -> std::io::Result<Self> {
        Ok(Self {
            worker: Some(LatestWorker::new("slew-image", wake)?),
            pending: None,
        })
    }
    pub(crate) fn shutdown(&mut self) {
        self.worker = None;
        self.pending = None;
    }

    pub(crate) fn update(&mut self, dialogs: &mut DialogState, fonts: &Fonts) -> bool {
        let Some(worker) = &mut self.worker else {
            return false;
        };
        let active = match &mut dialogs.host {
            Some(HostDialog::ExportPreview(v)) => v.encoding.map(|key| (key, v)),
            _ => None,
        };
        let Some((key, v)) = active else {
            if self.pending.take().is_some() {
                worker.cancel();
            }
            return false;
        };
        if self.pending != Some(key) {
            let Some(frame) = v.frame() else {
                v.failed(ExportError::InvalidTransform);
                return true;
            };
            let scene = v.scene.clone();
            let policy = v.policy;
            let fonts = fonts.clone();
            self.pending = Some(key);
            worker.submit(move |cancel| {
                cancel.check().map_err(ExportError::Render)?;
                let proof = scene.render(frame, policy, fonts)?;
                cancel.check().map_err(ExportError::Render)?;
                proof.png()
            });
            return false;
        }
        let Some(reply) = worker.take() else {
            return false;
        };
        self.pending = None;
        match reply.unwrap_or_else(|_| Err(ExportError::Render("Image worker stopped.".into()))) {
            Ok(png) => dialogs.respond(Response::Captured(Encoded { key, png })),
            Err(error) => {
                v.failed(error);
                true
            }
        }
    }
}
