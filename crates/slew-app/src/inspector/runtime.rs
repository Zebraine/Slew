use super::*;
use slew_editor::FileAction;

impl Form {
    pub(super) fn plugin_runtime(&mut self, m: &WorkspaceState, c: &Component) {
        let Some(p) = &c.plugin else {
            return;
        };
        let sim = &m.editor.simulation;
        let v = &sim.view;
        let id = c.id;
        let meta = plugins::metadata(&m.libraries, c);
        let ok = meta.is_some() && !v.plugin_errors.contains_key(&id);
        if let Some(e) = v.plugin_errors.get(&id) {
            self.rows.push(Row::Error(e.clone()));
            self.note(tr(
                "Load the matching plugin, or Reset after correcting the problem.",
            ));
        }
        if let Some(meta) = meta {
            for (import, item) in meta
                .imports
                .iter()
                .enumerate()
                .filter(|(_, i)| i.tool == p.tool.id)
            {
                self.button(
                    plugins::text(Some(meta), &item.label),
                    Action::File(FileAction::ImportPlugin {
                        component: id,
                        import,
                    }),
                    ok,
                )
            }
        }
        let keyboard = plugins::keyboard::binding(&m.libraries, c);
        for a in &p.tool.actions {
            if keyboard.is_some_and(|k| k.action == a.id) {
                continue;
            }
            if let Some(label) = &a.argument {
                let argument = sim
                    .plugin_arguments
                    .get(&(id, a.id.clone()))
                    .cloned()
                    .unwrap_or_default();
                self.rows.push(Row::Argument(
                    id,
                    a.id.clone(),
                    plugins::text(meta, label).into(),
                    argument,
                ))
            }
            self.button(
                plugins::text(meta, &a.label),
                Action::Invoke(id, a.id.clone()),
                ok,
            )
        }
    }
}
