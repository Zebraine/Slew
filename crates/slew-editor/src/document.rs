//! File commands and document labels; filesystem work belongs to the host.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SettingsFileAction {
    Export,
    Import,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FileAction {
    New,
    Open,
    OpenRecent(usize),
    ClearRecent,
    ClearRecovery {
        disabled_autosave: bool,
    },
    Save,
    SaveAs,
    ExportImage,
    ExportBundle,
    ImportBundle,
    Settings(SettingsFileAction),
    ChoosePluginFallback,
    AddLibraryDirectory,
    ImportMemory,
    ExportMemory,
    ImportPlugin {
        component: slew_core::Id,
        import: usize,
    },
    ManageLibraries,
    OpenLibrarySource,
    ImportLibrary,
    LoadPlugin,
    ResolvePlugins,
    Close,
}
#[derive(Clone, Debug)]
pub struct DocumentView {
    pub title: String,
    pub path: Option<std::path::PathBuf>,
    pub untitled: bool,
    pub circuit_name: String,
    pub dirty: bool,
    pub partial: bool,
}
impl Default for DocumentView {
    fn default() -> Self {
        Self {
            title: "Untitled".into(),
            path: None,
            untitled: true,
            circuit_name: "main".into(),
            dirty: false,
            partial: false,
        }
    }
}
impl DocumentView {
    pub fn display_title(&self) -> &str {
        if self.untitled {
            crate::i18n::tr("Untitled")
        } else {
            &self.title
        }
    }
    pub fn label(&self) -> String {
        format!(
            "{}{}{}",
            self.display_title(),
            if self.dirty { " *" } else { "" },
            if self.partial {
                crate::i18n::tr(" (partial)")
            } else {
                ""
            }
        )
    }
}
