use super::{ExportError, OutputSize};
use tiny_skia::Pixmap;

/// Premultiplied sRGBA8. The same buffer supplies both inspection and PNG.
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

    fn preview(&self, size: OutputSize) -> Result<Pixmap, ExportError> {
        let (w, h) = size.dimensions();
        if w > self.0.width() || h > self.0.height() || w.max(h) > 4096 || w * h > 4_194_304 {
            return Err(ExportError::InvalidPreview);
        }
        Pixmap::new(w, h).ok_or(ExportError::InvalidPreview)
    }

    /// Copy one 1:1 inspection window, rejecting any out-of-range request.
    pub fn crop(&self, [x, y]: [u32; 2], size: OutputSize) -> Result<Pixmap, ExportError> {
        let (w, h) = size.dimensions();
        if x.saturating_add(w) > self.0.width() || y.saturating_add(h) > self.0.height() {
            return Err(ExportError::InvalidPreview);
        }
        let mut out = self.preview(size)?;
        let stride = self.0.width() as usize * 4;
        for (row, dest) in out.data_mut().chunks_exact_mut(w as usize * 4).enumerate() {
            let start = (y as usize + row) * stride + x as usize * 4;
            dest.copy_from_slice(&self.0.data()[start..start + dest.len()]);
        }
        Ok(out)
    }

    /// Exact box integration. Integer overlap weights are measured in units
    /// of 1/w by 1/h of a source pixel. No straight-alpha fringe or scratch image.
    pub fn downsample(&self, size: OutputSize) -> Result<Pixmap, ExportError> {
        let mut out = self.preview(size)?;
        let (w, h) = size.dimensions();
        let (sw, sh) = (self.0.width(), self.0.height());
        let area = u64::from(sw * sh);
        let samples = |i: u32, src: u32, dst: u32| {
            let (start, end) = (i * src, (i + 1) * src);
            (start / dst..end.div_ceil(dst))
                .map(move |j| (j, u64::from(end.min((j + 1) * dst) - start.max(j * dst))))
        };
        for (i, pixel) in out.data_mut().as_chunks_mut::<4>().0.iter_mut().enumerate() {
            let mut sum = [0_u64; 4];
            for (y, dy) in samples(i as u32 / w, sh, h) {
                for (x, dx) in samples(i as u32 % w, sw, w) {
                    let start = (y * sw + x) as usize * 4;
                    for (s, c) in sum.iter_mut().zip(&self.0.data()[start..start + 4]) {
                        *s += u64::from(*c) * dx * dy;
                    }
                }
            }
            pixel.copy_from_slice(&sum.map(|v| ((v + area / 2) / area) as u8));
        }
        Ok(out)
    }
}
