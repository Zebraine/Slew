//! One parked CPU worker for the desktop session. The pending mailbox owns
//! only the latest request. A proof is shared while inspecting and encoding.
use crate::{
    background::{Cancellation, LatestWorker},
    dialogs::{
        DialogState, ExportPreview, HostDialog, Response,
        preview::{Display, Encoded, Key, Sample},
    },
};
use slew_render::{
    export::{ExportError, ExportFrame, ExportScene, Proof, RenderPolicy},
    text::Fonts,
};
use std::{sync::Arc, time::Duration};

struct Request {
    scene: Arc<ExportScene>,
    frame: ExportFrame,
    policy: RenderPolicy,
    fit: bool,
    fonts: Fonts,
    proof: Option<Arc<Proof>>,
    sample: Sample,
    encode: bool,
}
enum ResultImage {
    Proof(ExportFrame, Arc<Proof>, Arc<Display>),
    Png(Vec<u8>),
}
type Reply = Result<ResultImage, ExportError>;

impl Request {
    fn run(self, cancel: &Cancellation) -> Reply {
        let mut frame = self.frame;
        let proof = if let Some(proof) = self.proof {
            proof
        } else {
            // Debounce only full-size work. A new edit cancels this request
            // before allocation or at the next render/resize/encode boundary.
            std::thread::sleep(Duration::from_millis(32));
            cancel.check().map_err(ExportError::Render)?;
            if self.fit {
                frame = self.scene.fit(frame, self.policy, self.fonts.clone())?;
                cancel.check().map_err(ExportError::Render)?;
            }
            Arc::new(self.scene.render(frame, self.policy, self.fonts)?)
        };
        cancel.check().map_err(ExportError::Render)?;
        if self.encode {
            return proof.png().map(ResultImage::Png);
        }
        let sample = self.sample;
        let map = if let Some(origin) = sample.crop {
            proof.crop(origin, sample.size)?
        } else {
            proof.downsample(sample.size)?
        };
        Ok(ResultImage::Proof(
            frame,
            proof,
            Arc::new(Display {
                sample,
                output: frame.output(),
                pixels: map.take(),
            }),
        ))
    }
}

pub(crate) struct Service {
    worker: Option<LatestWorker<Reply>>,
    pending: Option<(Key, Sample)>,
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
        let Some(HostDialog::ExportPreview(v)) = &mut dialogs.host else {
            if self.pending.take().is_some() {
                worker.cancel();
            }
            return false;
        };
        let mut changed = false;
        if let Some((key, sample)) = self.pending {
            // Resize during a full render only supersedes the bounded sample.
            // Finish the proof and reuse it instead of rendering it again.
            if v.key != key || (v.proof.is_some() && !v.encoding && Some(sample) != v.sample()) {
                worker.cancel();
                self.pending = None;
            } else if let Some(result) = worker.take() {
                self.pending = None;
                changed = true;
                let reply = result
                    .unwrap_or_else(|_| Err(ExportError::Render("Image worker stopped.".into())));
                if let Some(encoded) = Self::accept(v, reply) {
                    return dialogs.respond(Response::Captured(encoded));
                }
            }
        }
        if self.pending.is_none()
            && !v.ready()
            && v.validate().is_ok()
            && let (Some(frame), Some(sample)) = (v.frame, v.sample())
        {
            let request = Request {
                scene: v.scene.clone(),
                frame,
                policy: v.policy,
                fit: v.fit_pending,
                fonts: fonts.clone(),
                sample,
                proof: v.proof.clone(),
                encode: v.encoding,
            };
            self.pending = Some((v.key, sample));
            worker.submit(move |cancel| request.run(cancel));
        }
        changed
    }
    fn accept(v: &mut ExportPreview, reply: Reply) -> Option<Encoded> {
        match reply {
            Ok(ResultImage::Png(png)) => return Some(Encoded { key: v.key, png }),
            Ok(ResultImage::Proof(frame, proof, display)) => {
                if v.fit_pending {
                    v.fitted(frame);
                }
                v.proof = Some(proof);
                v.display = Some(display);
            }
            Err(error) => v.failed(error),
        }
        None
    }
}
