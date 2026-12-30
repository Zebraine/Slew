use super::ExportError;
use tiny_skia::Pixmap;

/// Premultiplied sRGBA8. Encode once after rendering at the requested resolution.
pub struct Proof(pub(super) Pixmap);

impl Proof {
    pub fn pixels(&self) -> &Pixmap {
        &self.0
    }

    pub fn png(&self) -> Result<Vec<u8>, ExportError> {
        self.0
            .encode_png()
            .map_err(|e| ExportError::Encode(e.to_string()))
    }
}
