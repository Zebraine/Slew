use slew_editor::{i18n::tr, tf};
use slew_render::export::{Aspect, OutputSize, SizeError};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Side {
    Width,
    Height,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Preset {
    Hd720,
    FullHd,
    Qhd,
    Uhd4k,
}

impl Preset {
    pub const ALL: [Self; 4] = [Self::Hd720, Self::FullHd, Self::Qhd, Self::Uhd4k];

    pub fn dimensions(self) -> (u32, u32) {
        match self {
            Self::Hd720 => (1280, 720),
            Self::FullHd => (1920, 1080),
            Self::Qhd => (2560, 1440),
            Self::Uhd4k => (3840, 2160),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum InvalidSize {
    Integer,
    Limit(SizeError, u32, u32),
}

impl InvalidSize {
    pub fn message(self) -> String {
        match self {
            Self::Integer | Self::Limit(SizeError::ZeroDimension, ..) => {
                tr("Enter positive whole pixels using digits 0–9.").into()
            }
            Self::Limit(SizeError::WidthTooLarge, w, _) => {
                tf!("Width is {} px. The limit is 32,768 px.", w)
            }
            Self::Limit(SizeError::HeightTooLarge, _, h) => {
                tf!("Height is {} px. The limit is 32,768 px.", h)
            }
            Self::Limit(SizeError::PixelCountTooLarge, w, h) => tf!(
                "{} pixels exceeds the limit of 33,554,432.",
                u64::from(w) * u64::from(h)
            ),
        }
    }
}

#[derive(Clone)]
pub struct Resolution {
    pub width_text: String,
    pub height_text: String,
    pub locked: bool,
    aspect: Option<Aspect>,
}

fn pixels(text: &str) -> Result<u32, InvalidSize> {
    if text.bytes().all(|c| c.is_ascii_digit()) {
        text.parse().map_err(|_| InvalidSize::Integer)
    } else {
        Err(InvalidSize::Integer)
    }
}

impl Resolution {
    pub(super) fn new([w, h]: [u32; 2]) -> Self {
        Self {
            width_text: w.to_string(),
            height_text: h.to_string(),
            locked: true,
            aspect: Aspect::new(w, h).ok(),
        }
    }

    fn raw(&self) -> Result<(u32, u32), InvalidSize> {
        Ok((pixels(&self.width_text)?, pixels(&self.height_text)?))
    }
    pub fn size(&self) -> Result<OutputSize, InvalidSize> {
        let (w, h) = self.raw()?;
        OutputSize::new(w, h).map_err(|e| InvalidSize::Limit(e, w, h))
    }

    pub fn safe_size(&self) -> Option<OutputSize> {
        let (w, h) = self.raw().ok()?;
        if w == 0 || h == 0 || OutputSize::new(w, h).is_ok() {
            return None;
        }
        if self.locked
            && let Some(ratio) = self.aspect
        {
            return ratio.largest_safe(w.max(h)).ok();
        }
        OutputSize::largest_safe(w, h).ok()
    }

    pub(super) fn edit(&mut self, side: Side, text: &str) {
        match side {
            Side::Width => self.width_text = text.into(),
            Side::Height => self.height_text = text.into(),
        }
        if self.locked
            && let Some(aspect) = self.aspect
            && let Ok(n @ 1..) = pixels(text)
        {
            match side {
                Side::Width => self.height_text = aspect.height_for_width(n).to_string(),
                Side::Height => self.width_text = aspect.width_for_height(n).to_string(),
            }
        } else if let Ok((w, h)) = self.raw()
            && let Ok(aspect) = Aspect::new(w, h)
        {
            self.aspect = Some(aspect);
        }
    }
    pub(super) fn toggle_lock(&mut self) {
        self.locked = !self.locked;
        if self.locked
            && let Ok((w, h)) = self.raw()
        {
            self.aspect = Aspect::new(w, h).ok();
        }
    }

    pub fn preset(&self) -> Option<Preset> {
        let dimensions = self.raw().ok()?;
        Preset::ALL
            .into_iter()
            .find(|p| p.dimensions() == dimensions)
    }

    pub(super) fn select(&mut self, preset: Preset) {
        let (w, h) = preset.dimensions();
        self.aspect = Aspect::new(w, h).ok();
        self.set(w, h);
    }

    pub(super) fn set(&mut self, w: u32, h: u32) {
        self.width_text = w.to_string();
        self.height_text = h.to_string();
        if !self.locked {
            self.aspect = Aspect::new(w, h).ok();
        }
    }
}
