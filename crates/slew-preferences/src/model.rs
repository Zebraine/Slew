pub const DEFAULT_TICK_HZ: u32 = 4;
pub const MAX_TICK_HZ: u32 = 32768;
pub const CONFIG_VERSION: u32 = 24;
pub const OFFICIAL_REPOSITORY: &str = "Zebraine/slew-plugins";

/// Additional host search locations, in precedence order. Offline paths remain valid.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Libraries {
    pub directories: Vec<String>,
    /// Host-only sources for explicit repository operations.
    pub repositories: Vec<String>,
}

impl Default for Libraries {
    fn default() -> Self {
        Self {
            directories: Vec::new(),
            repositories: Self::default_repositories(),
        }
    }
}

impl Libraries {
    pub fn default_repositories() -> Vec<String> {
        vec![OFFICIAL_REPOSITORY.to_owned()]
    }

    pub const MAX_DIRECTORIES: usize = 16;
    pub const MAX_REPOSITORIES: usize = 16;
    pub const MAX_PATH_BYTES: usize = 1024;

    pub fn validate(&self) -> Result<(), &'static str> {
        if self.directories.len() > Self::MAX_DIRECTORIES
            || self.directories.iter().enumerate().any(|(i, path)| {
                path.trim().is_empty()
                    || path.len() > Self::MAX_PATH_BYTES
                    || path.chars().any(char::is_control)
                    || self.directories[..i].contains(path)
            })
        {
            return Err("Invalid or duplicate library directories.");
        }
        let mut seen = std::collections::HashSet::new();
        if self.repositories.len() > Self::MAX_REPOSITORIES
            || self.repositories.iter().any(|reference| {
                crate::repository::remote_reference(reference).is_none_or(|url| !seen.insert(url))
            })
        {
            return Err("Invalid or duplicate library repositories.");
        }
        Ok(())
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum MaxFrameRate {
    #[serde(rename = "60-hz")]
    Hz60,
    #[default]
    #[serde(rename = "120-hz")]
    Hz120,
    #[serde(rename = "vsync")]
    Vsync,
}

pub const FONT_SIZES: std::ops::RangeInclusive<u8> = 8..=32;
pub const GATE_INPUTS: std::ops::RangeInclusive<u8> = 2..=32;
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum UiScale {
    P80,
    P90,
    #[default]
    P100,
    P110,
    P125,
    P150,
}

impl UiScale {
    pub const ALL: [Self; 6] = [
        Self::P80,
        Self::P90,
        Self::P100,
        Self::P110,
        Self::P125,
        Self::P150,
    ];
    pub const fn percent(self) -> u16 {
        match self {
            Self::P80 => 80,
            Self::P90 => 90,
            Self::P100 => 100,
            Self::P110 => 110,
            Self::P125 => 125,
            Self::P150 => 150,
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum FontPreset {
    #[default]
    Dialog,
    Monospace,
    Serif,
    #[serde(untagged)]
    Named(std::sync::Arc<str>),
}

impl FontPreset {
    /// Both project encodings limit a family name to 256 UTF-8 bytes.
    pub fn valid_name(name: &str) -> bool {
        !name.trim().is_empty() && name.len() <= 256 && !name.chars().any(char::is_control)
    }

    pub fn family(&self) -> &str {
        match self {
            Self::Dialog => "Dialog",
            Self::Monospace => "Monospace",
            Self::Serif => "Serif",
            Self::Named(name) => name,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum DefaultZoom {
    #[default]
    Fit,
    Actual,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct TickHz(u32);
impl TickHz {
    pub const UNLIMITED: Self = Self(0);

    pub fn new(hz: u32) -> Option<Self> {
        (hz <= MAX_TICK_HZ).then_some(Self(hz))
    }
    pub const fn is_unlimited(self) -> bool {
        self.0 == 0
    }
    /// The paced frequency, or None when running as fast as possible.
    pub const fn hz(self) -> Option<std::num::NonZeroU32> {
        std::num::NonZeroU32::new(self.0)
    }
    pub const fn get(self) -> u32 {
        self.0
    }
}
impl Default for TickHz {
    fn default() -> Self {
        Self(DEFAULT_TICK_HZ)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct WorkspaceSettings {
    pub reopen_last: bool,
    pub recent_limit: usize,
    pub restore_window: bool,
    pub restore_panels: bool,
}
impl WorkspaceSettings {
    pub fn bounded_recent_limit(self) -> usize {
        self.recent_limit.clamp(1, 20)
    }
}
impl Default for WorkspaceSettings {
    fn default() -> Self {
        Self {
            reopen_last: false,
            recent_limit: 10,
            restore_window: true,
            restore_panels: true,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum FileDialogMode {
    BuiltIn,
    #[default]
    System,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct FileSettings {
    pub file_dialog: FileDialogMode,
    pub autosave: bool,
    pub autosave_minutes: u8,
    pub backup_before_save: bool,
}
impl FileSettings {
    pub fn valid_interval(self) -> bool {
        (1..=30).contains(&self.autosave_minutes)
    }
}
impl Default for FileSettings {
    fn default() -> Self {
        Self {
            file_dialog: FileDialogMode::default(),
            autosave: true,
            autosave_minutes: 5,
            backup_before_save: false,
        }
    }
}
