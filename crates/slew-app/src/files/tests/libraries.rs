use super::*;
use crate::workspace::{Action, LayoutTab};
use slew_core::{CircuitVisibility, Component, Kind, Point, Project};
use std::fs;

fn blocks(path: &Path) -> Project {
    let mut upstream = Project::default();
    let helper = upstream.add("hidden".into()).unwrap();
    let child = upstream.circuit_mut(helper).unwrap();
    child.visibility = CircuitVisibility::Private;
    child.circuit.agent_ids.circuit = Some(100);
    let instance = upstream.instance(helper, Point::ZERO).unwrap();
    let d = upstream.main_circuit_mut();
    d.name = "Public block".into();
    d.circuit.agent_ids.circuit = Some(200);
    let id = d.circuit.add_component(instance);
    d.circuit.agent_ids.items.insert(id, 201);
    let pin = d
        .circuit
        .add_component(Component::new(Kind::Pin, Point::new(100, 100)));
    d.circuit.agent_ids.items.insert(pin, 202);
    fs::write(path, slew_file::serialize_native(&upstream).unwrap()).unwrap();
    upstream
}

impl Harness {
    fn file(&mut self, action: FileAction) {
        self.files.request(action, &mut self.ws, &mut self.sim);
    }
}

#[test]
fn explorer_visibility_and_read_only_source_navigation_preserve_history() {
    let mut h = Harness::default();
    let local = h.ws.active_circuit();
    h.ws.apply_action(Action::Visibility(local, CircuitVisibility::Private));
    assert!(h.files.present(&h.ws).dirty);
    assert_eq!(
        h.ws.project().main_circuit().visibility,
        CircuitVisibility::Private
    );
    h.ws.editor.undo();
    assert!(!h.files.present(&h.ws).dirty);
    let source = h.config_dir.path("Blocks.lrs");
    blocks(&source);
    let lib = slew_file::libraries::inspect_circuit_library(&source).unwrap();
    let id =
        h.ws.editor
            .import_circuit_library(lib.source, &lib.project, &[])
            .unwrap()[0];
    assert_eq!(h.ws.project().circuits.len(), 3);
    let components = h.ws.explorer(LayoutTab::Components, "");
    assert!(!components.builtins.is_empty());
    assert!(components.local.is_empty());
    assert!(components.libraries.is_empty());
    let project = h.ws.explorer(LayoutTab::Circuits, "");
    assert!(project.builtins.is_empty());
    assert!(project.plugins.is_empty());
    assert_eq!(project.local.len(), 1);
    assert_eq!(project.libraries[0].circuits.len(), 1);
    assert_eq!(project.libraries[0].circuits[0].id, id);
    assert!(
        h.ws.explorer(LayoutTab::Components, "hidden")
            .libraries
            .is_empty()
    );
    assert!(
        !h.ws
            .explorer(LayoutTab::Components, "pin")
            .builtins
            .is_empty()
    );
    assert_eq!(
        h.ws.explorer(LayoutTab::Components, "blocks")
            .libraries
            .len(),
        1
    );
    let menu = crate::menus::project_menu(&h.ws, false, local, false);
    assert!(menu.iter().any(|i| i.label == "Manage Libraries…"));
    assert!(!menu.iter().any(|i| i.label == "Load Wasm Plugin…"));
    assert!(!menu.iter().any(|i| i.label == "Load .circ Library…"));
    h.ws.apply_action(Action::Open(id, false));
    assert_eq!(h.ws.library_banner().unwrap().library_name, "Blocks");
    let before = h.ws.project().clone();
    let revision = h.ws.document_revision();
    h.ws.editor.select_all();
    h.ws.apply_action(Action::Delete);
    assert_eq!(
        h.ws.editor.project_error.take().as_deref(),
        Some(slew_editor::libraries::READ_ONLY)
    );
    h.ws.apply_action(Action::Visibility(id, CircuitVisibility::Private));
    assert!(h.ws.editor.project_error.take().is_some());
    assert_eq!(h.ws.document_revision(), revision);
    assert_eq!(h.ws.project(), &before);
    h.ws.apply_action(Action::Detach(id));
    assert!(h.ws.library_banner().is_none());
    h.ws.editor.undo();
    assert!(h.ws.editor.is_read_only());
    assert_eq!(h.ws.project(), &before);
    h.file(FileAction::OpenLibrarySource);
    assert!(h.ws.library_banner().unwrap().source_available);
    assert!(matches!(h.files.dialog, Some(Dialog::Unsaved(_))));
    h.respond(Response::Cancel);
    fs::remove_file(source).unwrap();
    h.file(FileAction::OpenLibrarySource);
    assert!(!h.ws.library_banner().unwrap().source_available);
    assert!(matches!(h.files.dialog, Some(Dialog::Message { .. })));
    assert_eq!(h.ws.project(), &before);
}

use crate::dialogs::libraries::{Guard, Manager, Op, Page, Status};

impl Harness {
    fn library_op(&mut self, op: Op) {
        self.respond(Response::Library(op));
    }
    fn manager(&self) -> &Manager {
        match self.files.dialog.as_ref() {
            Some(Dialog::Libraries(m)) => m,
            Some(Dialog::Message { body, .. }) => panic!("{body}"),
            _ => panic!("expected library manager"),
        }
    }
    fn add_library(&mut self, path: &Path) {
        self.file(FileAction::ManageLibraries);
        self.library_op(Op::Browse);
        let Page::Browse(rows) = &self.manager().page else {
            panic!()
        };
        let i = rows.iter().position(|r| r.path == path).unwrap();
        assert_eq!(rows[i].error, None);
        self.library_op(Op::Add(rows[i].token));
        self.library_op(Op::Confirm);
        assert!(!self.files.loading());
        assert!(matches!(self.manager().page, Page::Browse(_)));
        assert!(self.manager().notice.as_ref().unwrap().contains("Applied"));
        self.respond(Response::Cancel);
        assert!(!self.files.busy());
    }
    fn first_token(&self) -> crate::dialogs::libraries::RowToken {
        let m = self.manager();
        let i = m.visible()[0];
        match &m.page {
            Page::Project(rows) => rows[i].token,
            Page::Browse(rows) => rows[i].token,
            Page::Repositories => m.repository_rows().nth(i).unwrap().token,
            _ => panic!(),
        }
    }
    fn library_status(&self) -> Status {
        let Page::Project(rows) = &self.manager().page else {
            panic!()
        };
        rows[0].status
    }
}

#[test]
fn browse_groups_by_kind_then_origin_and_orders_titles_before_paths() {
    use crate::dialogs::libraries::{Authority, Available, Kind, Origin, RowToken, Stamp};
    let origins = [
        Origin::Project,
        Origin::UserStore,
        Origin::ConfiguredDirectory,
        Origin::Bundled,
        Origin::SavedFallback,
        Origin::LegacyFallback,
    ];
    let mut rows = Vec::new();
    for kind in [Kind::Plugin, Kind::Circuit] {
        for origin in origins.into_iter().rev() {
            for (title, path) in [("Zebra", "a"), ("alpha", "c"), ("Alpha", "b")] {
                rows.push(Available {
                    token: RowToken::new(Stamp::default(), (kind, origin, path)),
                    authority: Authority {
                        origin,
                        root: PathBuf::new(),
                    },
                    kind,
                    path: path.into(),
                    title: title.into(),
                    circuits: vec![],
                    error: None,
                    store_entry: None,
                    identity: None,
                    store_error: None,
                    digest: String::new(),
                    index: title.to_lowercase(),
                });
            }
        }
    }
    let Page::Browse(sorted) = Page::browse(rows) else {
        panic!()
    };
    let mut rows = sorted.iter();
    for kind in [Kind::Circuit, Kind::Plugin] {
        for origin in origins {
            for path in ["b", "c", "a"] {
                let row = rows.next().unwrap();
                assert_eq!(
                    (row.kind, row.authority.origin, row.path.as_path()),
                    (kind, origin, Path::new(path))
                );
            }
        }
    }
    assert!(rows.next().is_none());
}

#[test]
fn browse_install_add_relink_and_detach_are_explicit() {
    let mut h = Harness::default();
    let source = h.config_dir.path("Blocks.lrs");
    let mut upstream = blocks(&source);
    h.file(FileAction::ManageLibraries);
    h.library_op(Op::Browse);
    let dir = h.ws.library_paths().user_dir.unwrap();
    let installed = dir.join("Blocks.lrs");
    for i in 0..3 {
        if i == 2 {
            upstream.main_circuit_mut().name = "Changed".into();
            fs::write(&source, slew_file::serialize_native(&upstream).unwrap()).unwrap();
        }
        h.library_op(Op::Install);
        h.respond(Response::Pick(source.clone()));
        assert_eq!(installed.exists(), i != 0);
        h.library_op(Op::Confirm);
        if i == 2 {
            assert!(
                h.manager()
                    .error
                    .as_ref()
                    .unwrap()
                    .contains("A different library")
            );
            h.library_op(Op::UndoInstall(0));
        } else {
            assert!(h.manager().notice.as_ref().unwrap().contains("Applied"));
        }
        let Page::Browse(rows) = &h.manager().page else {
            panic!()
        };
        assert_eq!(rows[0].circuits, ["Public block"]);
    }
    assert!(!h.files.present(&h.ws).dirty);
    h.library_op(Op::Add(h.first_token()));
    h.library_op(Op::Confirm);
    assert!(matches!(h.manager().page, Page::Browse(_)));
    assert!(
        h.manager()
            .notice
            .as_ref()
            .unwrap()
            .contains("Applied 1 library change.")
    );
    let imported = h.ws.project().clone();
    assert_eq!(imported.circuits.len(), 3);
    h.respond(Response::Cancel);
    assert!(h.files.dialog.is_none());
    h.ws.editor.undo();
    assert!(!h.files.present(&h.ws).dirty);
    h.ws.editor.redo();
    let moved = h.config_dir.path("Moved.lrs");
    fs::rename(installed, &moved).unwrap();
    h.file(FileAction::ManageLibraries);
    assert_eq!(h.library_status(), Status::Offline);
    h.library_op(Op::Relink(h.first_token()));
    h.respond(Response::Pick(moved));
    h.library_op(Op::Confirm);
    assert_eq!(h.library_status(), Status::Synced);
    assert!(
        h.manager()
            .notice
            .as_ref()
            .unwrap()
            .contains("Applied 1 library change.")
    );
    h.library_op(Op::Detach(h.first_token()));
    h.library_op(Op::Confirm);
    assert!(matches!(&h.manager().page, Page::Project(rows) if rows.is_empty()));
    assert!(
        h.manager()
            .notice
            .as_ref()
            .unwrap()
            .contains("Applied 1 library change.")
    );
    assert!(h.ws.project().circuits.iter().all(|c| !c.is_read_only()));
    h.respond(Response::Cancel);
    h.ws.editor.undo();
    assert!(h.ws.project().circuits[1].is_read_only());
    h.ws.editor.undo();
    assert_eq!(h.ws.project(), &imported);
    let plugin = dir.join("logic.wasm");
    fs::write(
        &plugin,
        crate::tests::support::plugins::fixture("test.logic", 1).1,
    )
    .unwrap();
    h.add_library(&plugin);
    assert_eq!(h.ws.project().plugin_sources.len(), 1);
    assert_eq!(h.ws.explorer(LayoutTab::Components, "").plugins.len(), 1);
    assert!(h.ws.explorer(LayoutTab::Circuits, "").plugins.is_empty());
    assert_eq!(
        h.ws.explorer(LayoutTab::Components, "plugin-only")
            .plugins
            .len(),
        1
    );
    h.ws.editor.undo();
    h.files.sync_sources(&mut h.ws, &mut h.sim);
    assert!(h.ws.libraries.is_empty());
    assert_eq!(h.ws.project(), &imported);
}

#[test]
fn updates_require_matching_review_for_both_compatible_and_breaking_changes() {
    let mut h = Harness::default();
    let dir = h.ws.library_paths().user_dir.unwrap();
    fs::create_dir(&dir).unwrap();
    let path = dir.join("Blocks.lrs");
    let mut upstream = blocks(&path);
    h.add_library(&path);
    let id = h.ws.explorer(LayoutTab::Circuits, "").libraries[0].circuits[0].id;
    h.ws.editor
        .set_tool(slew_editor::editor::Tool::Place(Kind::Subcircuit(id)));
    h.ws.editor.place(Point::new(200, 200));
    let before = h.ws.project().clone();
    for bits in [1, 8] {
        h.file(FileAction::ManageLibraries);
        let pin = &mut upstream.main_circuit_mut().circuit.components[1];
        pin.label = "Control".into();
        pin.bits = bits;
        let bytes = slew_file::serialize_native(&upstream).unwrap();
        fs::write(&path, &bytes).unwrap();
        h.library_op(Op::Check);
        assert_eq!(h.library_status(), Status::UpdateAvailable);
        h.library_op(Op::Preview(h.first_token()));
        let Page::Preview { diff, .. } = &h.manager().page else {
            panic!()
        };
        assert_eq!(diff.interface_compatible, bits == 1);
        let c = diff.circuits.iter().find(|c| c.circuit == id).unwrap();
        assert_eq!(c.changed_pins.len(), usize::from(bits != 1));
        assert_eq!(c.parent_contacts.len(), 1);
        assert_eq!(c.parent_contacts[0].parent_circuit, before.main);
        assert_eq!(h.ws.project(), &before);
        h.library_op(Op::Apply);
        h.library_op(Op::Confirm);
        assert_eq!(h.library_status(), Status::Synced);
        assert!(
            h.manager()
                .notice
                .as_ref()
                .unwrap()
                .contains("Applied 1 library change.")
        );
        assert_eq!(
            h.ws.project().circuit_libraries[0].content_sha256,
            slew_file::libraries::sha256(&bytes)
        );
        h.respond(Response::Cancel);
        h.ws.editor.undo();
        assert_eq!(h.ws.project(), &before);
    }
    h.file(FileAction::ManageLibraries);
    h.library_op(Op::Preview(h.first_token()));
    blocks(&path);
    h.library_op(Op::Apply);
    h.library_op(Op::Confirm);
    assert!(h.manager().error.as_ref().unwrap().contains("changed"));
    assert_eq!(h.ws.project(), &before);
}

#[test]
fn switch_a_live_native_snapshot_and_relink_a_synced_row_without_moving_wires() {
    let mut h = Harness::default();
    let dir = h.ws.library_paths().user_dir.unwrap();
    fs::create_dir_all(&dir).unwrap();
    let local_dir = h.config_dir.path("local");
    fs::create_dir_all(&local_dir).unwrap();
    let local = local_dir.join("lib.lrs");
    blocks(&local);
    h.ws.host
        .libraries
        .directories
        .push(local_dir.display().to_string());
    h.add_library(&local);
    let store = dir.join("lib.lrs");
    fs::copy(&local, &store).unwrap();
    let id = h.ws.project().named("lib::Public block").unwrap().id;
    h.ws.editor
        .set_tool(slew_editor::editor::Tool::Place(Kind::Subcircuit(id)));
    h.ws.editor.place(Point::new(140, 140));
    h.ws.editor
        .session
        .circuit
        .add_wire(Point::new(80, 140), Point::new(140, 140))
        .unwrap();
    h.ws.editor.sync_project();
    let original = h.ws.project().clone();
    h.file(FileAction::ManageLibraries);
    h.library_op(Op::Remove(h.first_token()));
    assert!(h.manager().error.is_none());
    h.library_op(Op::Browse);
    assert_eq!(h.search("user store lib.lrs"), 1);
    let token = h.first_token();
    h.library_op(Op::Add(token));
    assert_eq!(
        h.manager().pending_row(token).unwrap().label,
        "Pending switch"
    );
    assert_eq!(h.ws.project(), &original);
    h.library_op(Op::Confirm);
    let switched = h.ws.project().clone();
    assert_eq!(
        switched.circuit_libraries[0].fallback,
        store.to_str().unwrap()
    );
    assert_eq!(original.circuits, switched.circuits);
    h.search("");
    h.library_op(Op::Project);
    assert_eq!(h.library_status(), Status::Synced);
    let Page::Project(rows) = &h.manager().page else {
        panic!()
    };
    assert!(rows[0].actions().any(|a| a == Op::Relink(rows[0].token)));
    h.library_op(Op::Relink(h.first_token()));
    h.respond(Response::Pick(local));
    assert_eq!(h.ws.project(), &switched);
    h.library_op(Op::Confirm);
    assert_eq!(h.ws.project(), &original);
    h.ws.editor.undo();
    assert_eq!(h.ws.project(), &switched);
    h.ws.editor.undo();
    assert_eq!(h.ws.project(), &original);
}

#[test]
fn stale_manager_scan_cannot_replace_the_current_document() {
    let mut h = Harness::default();
    let (tx, rx) = std::sync::mpsc::channel();
    h.files
        .enable_loading(move || {
            let _ = tx.send(());
        })
        .unwrap();
    h.file(FileAction::ManageLibraries);
    rx.recv_timeout(crate::background::support::TIMEOUT)
        .unwrap();
    let id = h.ws.active_circuit();
    h.ws.apply_action(Action::Visibility(id, CircuitVisibility::Private));
    assert!(h.files.receive_load(&mut h.ws, &mut h.sim));
    assert!(!h.files.busy());
    h.files.shutdown_loading();
}

impl Harness {
    fn search(&mut self, query: &str) -> usize {
        let mut state = crate::dialogs::DialogState::default();
        state.present_host(self.files.present_dialog(|| unreachable!()).unwrap());
        state.typing(&mut self.ws, crate::dialogs::Input::LibraryQuery, query);
        self.files
            .dialog
            .as_mut()
            .unwrap()
            .accept_edits(state.host.unwrap());
        self.manager().match_count()
    }
}

#[test]
fn bilingual_search_retains_exact_rows_and_survives_offline_relink_review_and_detach() {
    let mut h = Harness::default();
    let dir = h.ws.library_paths().user_dir.unwrap();
    fs::create_dir_all(dir.join("east")).unwrap();
    fs::create_dir(dir.join("west")).unwrap();
    let first = dir.join("alpha.lrs");
    blocks(&first);
    let east = dir.join("east/Étage.lrs");
    let west = dir.join("west/Étage.lrs");
    blocks(&east);
    let mut source = blocks(&west);
    source.main_circuit_mut().name = "逻辑模组".into();
    let bytes = slew_file::serialize_native(&source).unwrap();
    fs::write(&west, &bytes).unwrap();
    let digest = slew_file::libraries::sha256(&bytes);
    let id = slew_core::AgentIdKind::Circuit.encode(200);
    let invalid = dir.join("bad.lrs");
    fs::write(&invalid, "bad").unwrap();
    h.add_library(&first);
    h.file(FileAction::ManageLibraries);
    assert_eq!(h.search("étage"), 0);
    h.library_op(Op::Browse);
    let session = h.manager().stamp.session_id;
    assert_eq!(h.manager().match_count(), 2);
    let Page::Browse(rows) = &h.manager().page else {
        panic!()
    };
    let keys = h
        .manager()
        .visible()
        .iter()
        .map(|&i| rows[i].token.widget_key())
        .collect::<Vec<_>>();
    assert_ne!(keys[0], keys[1]);
    let error = rows
        .iter()
        .find(|r| r.path == invalid)
        .unwrap()
        .error
        .clone()
        .unwrap();
    fs::remove_file(invalid).unwrap();
    assert_eq!(h.search(&format!("bad.lrs {error}")), 1);
    assert_eq!(h.search("hidden"), 0);
    assert_eq!(h.search("逻辑 east"), 0);
    assert_eq!(
        h.search(&format!(" ÉTAGE  用户库目录 \t逻辑  circuit {id} {digest}")),
        1
    );
    let old = h.first_token();
    assert_eq!(old.widget_key(), keys[1]);
    h.library_op(Op::Browse);
    h.library_op(Op::Add(old));
    assert_eq!(h.ws.project().circuit_libraries.len(), 1);
    assert!(h.manager().error.as_ref().unwrap().contains("changed"));
    h.library_op(Op::Add(h.first_token()));
    h.library_op(Op::Confirm);
    assert_eq!(h.ws.project().circuit_libraries[1].content_sha256, digest);
    assert_eq!(h.manager().match_count(), 1);
    assert_eq!(h.search("逻辑 ÉTAGE"), 1);
    h.library_op(Op::Project);
    assert_eq!(h.manager().visible(), [1]);
    let old = h.first_token();
    fs::remove_file(&east).unwrap();
    let moved = h.config_dir.path("renamed.lrs");
    fs::rename(&west, &moved).unwrap();
    h.library_op(Op::Check);
    assert_eq!(h.search(&format!("源文件离线 west Étage {id} 逻辑")), 1);
    h.library_op(Op::Detach(old));
    assert_eq!(h.ws.project().circuit_libraries.len(), 2);
    h.library_op(Op::Relink(h.first_token()));
    h.respond(Response::Cancel);
    assert_eq!(h.manager().visible(), [1]);
    h.library_op(Op::Relink(h.first_token()));
    h.respond(Response::Pick(moved.clone()));
    h.library_op(Op::Confirm);
    assert_eq!(h.manager().match_count(), 0);
    assert_eq!(h.ws.project().circuit_libraries[0].id, "alpha");
    assert_eq!(h.search("renamed.lrs 已同步"), 1);
    let before = h.ws.project().clone();
    source.main_circuit_mut().name = "Second".into();
    let changed = slew_file::serialize_native(&source).unwrap();
    fs::write(&moved, &changed).unwrap();
    h.library_op(Op::Check);
    assert_eq!(h.search("renamed.lrs 有可用更新"), 1);
    fs::write(&moved, &bytes).unwrap();
    h.library_op(Op::Preview(h.first_token()));
    assert!(matches!(h.manager().page, Page::Project(_)));
    assert!(h.manager().error.as_ref().unwrap().contains("changed"));
    fs::write(&moved, &changed).unwrap();
    h.library_op(Op::Preview(h.first_token()));
    assert!(matches!(h.manager().page, Page::Preview { .. }));
    h.library_op(Op::Project);
    assert_eq!(h.manager().query(), "renamed.lrs 有可用更新");
    assert_eq!(h.manager().visible(), [1]);
    assert_eq!(h.manager().focus(), Some(Op::Preview(h.first_token())));
    h.library_op(Op::Preview(h.first_token()));
    h.library_op(Op::Apply);
    h.library_op(Op::Confirm);
    assert_eq!(h.manager().match_count(), 0);
    assert_eq!(h.manager().stamp.session_id, session);
    assert_eq!(
        h.ws.project().circuit_libraries[1].content_sha256,
        slew_file::libraries::sha256(&changed)
    );
    assert_eq!(h.search("renamed.lrs"), 1);
    h.library_op(Op::Detach(h.first_token()));
    h.library_op(Op::Confirm);
    assert_eq!(
        h.ws.project().circuit_libraries,
        before.circuit_libraries[..1]
    );
    assert_eq!(h.manager().query(), "renamed.lrs");
    assert_eq!(h.manager().match_count(), 0);
}

#[test]
fn plugin_dictionary_and_manifest_names_are_searchable_on_both_tabs() {
    let mut h = Harness::default();
    let dir = h.ws.library_paths().user_dir.unwrap();
    fs::create_dir(&dir).unwrap();
    let bytes = slew_plugin_fixtures::keyboard();
    fs::write(dir.join("input.wasm"), bytes).unwrap();
    h.file(FileAction::ManageLibraries);
    h.library_op(Op::Browse);
    let query = "按键控制器 交互输入 key controller wasm";
    assert_eq!(h.search(query), 1);
    h.library_op(Op::Add(h.first_token()));
    h.library_op(Op::Confirm);
    h.library_op(Op::Project);
    assert_eq!(h.manager().query(), query);
    assert_eq!(h.manager().match_count(), 1);
    assert_eq!(h.library_status(), Status::Synced);
}

#[test]
fn plugin_search_uses_saved_tool_names_and_relinks_only_the_selected_identity() {
    let mut h = Harness::default();
    let (mut project, bytes) = crate::tests::support::plugins::fixture("test.logic", 1);
    let (other, wrong) = crate::tests::support::plugins::fixture("test.aaa", 0);
    project.plugin_sources.extend(other.plugin_sources);
    h.ws.replace_project(project);
    let file = h.config_dir.path("target.wasm");
    let other = h.config_dir.path("other.wasm");
    fs::write(&file, &bytes).unwrap();
    fs::write(&other, wrong).unwrap();
    h.file(FileAction::ManageLibraries);
    assert_eq!(h.search("missing.wasm PLUGIN-only test.logic 1.0"), 1);
    assert_eq!(h.manager().visible(), [1]);
    let op = Op::Relink(h.first_token());
    h.library_op(op);
    h.respond(Response::Pick(other));
    h.library_op(Op::Confirm);
    assert_eq!(h.ws.project().plugin_sources[0].path, "missing.wasm");
    h.library_op(op);
    h.respond(Response::Pick(file.clone()));
    h.library_op(Op::Confirm);
    let digest = slew_file::libraries::sha256(&bytes);
    assert_eq!(
        h.search(&format!(
            "target.wasm {digest} 已同步 plugin-only test.logic"
        )),
        1
    );
    assert_eq!(h.ws.project().plugin_sources[1].path, "missing.wasm");
    let dir = h.ws.library_paths().user_dir.unwrap();
    fs::create_dir(&dir).unwrap();
    fs::copy(&file, dir.join("logic.WASM")).unwrap();
    h.library_op(Op::Browse);
    assert_eq!(
        h.search(&format!("EXTERNAL tool test.logic 1.0 用户库目录 {digest}")),
        1
    );
    let token = h.first_token();
    fs::write(dir.join("logic.WASM"), b"changed").unwrap();
    let before = h.ws.project().clone();
    h.library_op(Op::Add(token));
    h.library_op(Op::Confirm);
    assert!(h.manager().error.as_ref().unwrap().contains("changed"));
    assert_eq!(h.ws.project(), &before);
}

#[test]
fn latest_scan_wins_and_install_publication_cannot_be_cancelled_or_overwritten() {
    use crate::{background::support::TIMEOUT, dialogs::libraries::Busy};
    let mut h = Harness::default();
    let (tx, rx) = std::sync::mpsc::channel();
    h.files
        .enable_loading(move || {
            tx.send(std::thread::current().id()).unwrap();
        })
        .unwrap();
    let worker = || {
        assert_ne!(
            rx.recv_timeout(TIMEOUT).unwrap(),
            std::thread::current().id()
        )
    };
    let source = h.config_dir.path("Blocks.lrs");
    blocks(&source);
    h.file(FileAction::ManageLibraries);
    let first = h.manager().stamp;
    worker();
    assert!(h.files.load_ready());
    h.library_op(Op::Browse);
    assert!(h.manager().stamp.scan_token > first.scan_token);
    worker();
    h.respond(Response::Cancel);
    h.file(FileAction::ManageLibraries);
    assert_ne!(h.manager().stamp.session_id, first.session_id);
    worker();
    assert!(h.files.receive_load(&mut h.ws, &mut h.sim));
    assert!(matches!(h.manager().page, Page::Project(_)));
    h.library_op(Op::Browse);
    worker();
    assert_eq!(h.manager().busy, Some(Busy::Scanning));
    assert!(h.files.receive_load(&mut h.ws, &mut h.sim));
    h.search("not here");
    h.library_op(Op::Install);
    h.respond(Response::Cancel);
    assert!(matches!(h.manager().page, Page::Browse(_)));
    assert_eq!(h.manager().query(), "not here");
    h.library_op(Op::Install);
    h.respond(Response::Pick(source));
    h.library_op(Op::Confirm);
    assert_eq!(h.manager().busy, Some(Busy::Validating));
    worker();
    assert!(
        h.ws.library_paths()
            .user_dir
            .unwrap()
            .join("Blocks.lrs")
            .exists()
    );
    h.respond(Response::Cancel);
    h.files.cancel_load();
    h.library_op(Op::Project);
    assert_eq!(h.manager().busy, Some(Busy::Validating));
    assert!(h.files.receive_load(&mut h.ws, &mut h.sim));
    assert_eq!(h.manager().busy, Some(Busy::Scanning));
    worker();
    let old_view = h.files.present_dialog(|| unreachable!()).unwrap();
    h.library_op(Op::Browse);
    worker();
    assert!(h.files.receive_load(&mut h.ws, &mut h.sim));
    let stamp = h.manager().stamp;
    h.files.answer(
        (old_view, Response::Cancel),
        &mut h.ws,
        &mut h.sim,
        &mut h.preferences,
    );
    assert_eq!(h.manager().stamp, stamp);
    assert!(
        h.manager()
            .notice
            .as_ref()
            .unwrap()
            .contains("Applied 1 library change.")
    );
    assert_eq!(h.manager().match_count(), 0);
    h.library_op(Op::ClearMatches);
    assert_eq!(h.manager().match_count(), 1);
    let token = h.first_token();
    h.respond(Response::Cancel);
    h.file(FileAction::ManageLibraries);
    worker();
    h.library_op(Op::Browse);
    worker();
    assert!(h.files.receive_load(&mut h.ws, &mut h.sim));
    h.library_op(Op::Add(token));
    assert!(h.ws.project().circuit_libraries.is_empty());
    assert!(!h.files.loading());
    let current = h.first_token();
    assert!(
        h.manager()
            .unique(current, &[current, current], |t| *t)
            .is_none()
    );
    h.search("unrelated query");
    h.library_op(Op::Add(current));
    assert!(!h.files.loading());
    h.search("blocks");
    h.library_op(Op::Add(current));
    h.library_op(Op::Confirm);
    assert_eq!(h.manager().busy, Some(Busy::Validating));
    h.search("hidden while adding");
    worker();
    assert!(h.files.receive_load(&mut h.ws, &mut h.sim));
    assert_eq!(h.manager().busy, Some(Busy::Scanning));
    worker();
    assert!(h.files.receive_load(&mut h.ws, &mut h.sim));
    assert_eq!(h.manager().query(), "hidden while adding");
    assert_eq!(h.manager().match_count(), 0);
    assert!(
        h.manager()
            .notice
            .as_ref()
            .unwrap()
            .contains("Applied 1 library change.")
    );
    assert_eq!(h.ws.project().circuit_libraries.len(), 1);
    h.respond(Response::Cancel);
    h.files.shutdown_loading();
}
use crate::dialogs::bundle::{Bundle, Op as TransferOp};

impl Harness {
    fn bundle_op(&mut self, op: TransferOp) {
        self.respond(Response::Bundle(op));
    }
    fn bundle(&self) -> &Bundle {
        match self.files.dialog.as_ref() {
            Some(Dialog::Bundle(t)) => &t.view,
            Some(Dialog::Message { body, .. }) => panic!("{body}"),
            _ => panic!("expected portable bundle dialog"),
        }
    }
    fn export_to(&mut self, path: &Path, include: bool) {
        self.file(FileAction::ExportBundle);
        assert!(matches!(
            self.bundle(),
            Bundle::Export {
                include_library_sources: false,
                ..
            }
        ));
        if include {
            self.bundle_op(TransferOp::IncludeSources);
        }
        self.bundle_op(TransferOp::Destination);
        self.respond(Response::Pick(path.to_owned()));
        self.bundle_op(TransferOp::Export);
    }
}

#[test]
fn portable_bundle_reopens_with_live_wasm_in_local_and_global_modes() {
    let mut h = Harness::default();
    let dir = h.ws.library_paths().user_dir.unwrap();
    fs::create_dir(&dir).unwrap();
    let source = dir.join("Blocks.lrs");
    blocks(&source);
    let (mut project, wasm) = crate::tests::support::plugins::fixture("test.bundle", 1);
    let plugin = dir.join("tool.wasm");
    project.plugin_sources[0].path = "tool.wasm".into();
    fs::write(&plugin, wasm).unwrap();
    h.ws.replace_project(project);
    h.file(FileAction::SaveAs);
    let original = h.config_dir.path("Logic.lrs");
    h.respond(Response::Pick(original.clone()));
    h.add_library(&source);
    let before = h.ws.project().clone();
    let path = h.config_dir.path("Transfer.lrsb");
    h.export_to(&path, true);
    if !path.exists() {
        let _ = h.bundle();
        panic!("not exported")
    }
    h.respond(Response::Cancel);
    assert_eq!(h.files.storage.path.as_ref(), Some(&original));
    assert_eq!(h.ws.project(), &before);
    assert!(h.files.present(&h.ws).dirty);
    fs::remove_file(&source).unwrap();
    let rejected = h.config_dir.path("offline.lrsb");
    h.export_to(&rejected, true);
    assert!(matches!(&h.files.dialog,Some(Dialog::Message{body,..}) if body.contains("offline")));
    assert!(!rejected.exists());
    h.respond(Response::Cancel);
    h.export_to(&rejected, false);
    assert!(rejected.exists());
    h.respond(Response::Cancel);
    fs::remove_file(&plugin).unwrap();
    let missing = h.config_dir.path("missing.lrsb");
    h.export_to(&missing, false);
    assert!(
        matches!(&h.files.dialog,Some(Dialog::Message{body,..}) if body.contains("test.bundle"))
    );
    assert!(!missing.exists());

    for global in [false, true] {
        let mut dest = Harness::default();
        let folder = dest.config_dir.path("import");
        fs::create_dir(&folder).unwrap();
        if global {
            dest.files
                .startup(Some(path.clone()), &mut dest.ws, &mut dest.sim);
        } else {
            dest.file(FileAction::ImportBundle);
            dest.respond(Response::Pick(path.clone()));
        }
        let Bundle::Import {
            summary,
            global: false,
            ..
        } = dest.bundle()
        else {
            panic!()
        };
        assert_eq!(summary.project_name, "Logic.lrs");
        assert_eq!(summary.circuits.count, 3);
        assert_eq!(summary.wasm_modules[0].plugin, "test.bundle");
        assert_eq!(summary.circuit_libraries[0].id, "blocks");
        dest.bundle_op(TransferOp::Global(global));
        dest.bundle_op(TransferOp::Destination);
        dest.respond(Response::Pick(folder.clone()));
        dest.bundle_op(TransferOp::Import);
        let Bundle::Imported(report) = dest.bundle() else {
            panic!()
        };
        let store = if global {
            dest.ws.library_paths().user_dir.unwrap()
        } else {
            folder.clone()
        };
        for entry in report.wasm_modules.iter().chain(&report.circuit_libraries) {
            assert!(entry.path.starts_with(&store) && entry.path.is_file());
            assert_eq!(entry.status, slew_file::bundle::ImportStatus::Written);
        }
        dest.bundle_op(TransferOp::Open);
        assert_eq!(dest.files.storage.path, Some(folder.join("Logic.lrs")));
        assert!(!dest.files.busy() && !dest.files.present(&dest.ws).dirty);
        dest.sim
            .synchronize(dest.ws.project(), dest.ws.active_circuit());
        dest.sim.settle().unwrap();
        let id = dest.ws.project().main_circuit().circuit.components[0].id;
        assert_eq!(
            dest.sim
                .view(&[])
                .unwrap()
                .port_value(id, 0)
                .unwrap()
                .number(),
            Some(1)
        );
        dest.file(FileAction::ManageLibraries);
        let Page::Project(rows) = &dest.manager().page else {
            panic!()
        };
        assert_eq!(rows.len(), 2);
        assert!(rows.iter().all(|r| r.status == Status::Synced));
        dest.respond(Response::Cancel);
        dest.file(FileAction::Open);
        dest.respond(Response::Pick(path.clone()));
        dest.bundle_op(TransferOp::Global(global));
        dest.bundle_op(TransferOp::Destination);
        dest.respond(Response::Pick(folder));
        dest.bundle_op(TransferOp::Import);
        assert!(
            matches!(&dest.files.dialog,Some(Dialog::Message{body,..}) if body.contains("already exists"))
        );
    }
}

impl Harness {
    fn sync_sources(&mut self) {
        self.files.sync_sources(&mut self.ws, &mut self.sim);
    }

    fn assert_plugin_available(&mut self, probe: &Project, expected: bool) {
        let count = usize::from(expected);
        assert_eq!(self.files.plugins.manifests().count(), count);
        assert_eq!(
            self.ws.explorer(LayoutTab::Components, "").plugins.len(),
            count
        );
        // Ask the actual host to run a separate circuit with this tool. Empty
        // projects cannot expose a stale simulator registry on their own.
        self.sim.synchronize(probe, probe.main);
        self.sim.settle().unwrap();
        assert_eq!(self.sim.plugin_failures().is_empty(), expected);
        if expected {
            let id = probe.main_circuit().circuit.components[0].id;
            assert_eq!(
                self.sim
                    .view(&[])
                    .unwrap()
                    .port_value(id, 0)
                    .unwrap()
                    .number(),
                Some(1)
            );
        }
    }
}

#[test]
fn remove_native_keeps_filter_disk_and_checkpoint_and_round_trips_both_versions() {
    let mut h = Harness::default();
    let dir = h.ws.library_paths().user_dir.unwrap();
    fs::create_dir(&dir).unwrap();
    let file = dir.join("Blocks.lrs");
    blocks(&file);
    let original = fs::read(&file).unwrap();
    h.add_library(&file);
    let document = h.config_dir.path("Saved.lrs");
    h.file(FileAction::SaveAs);
    h.respond(Response::Pick(document.clone()));
    let check_version = |version: u16| {
        let bytes = fs::read(&document).unwrap();
        assert_eq!(bytes[4..6], version.to_be_bytes());
        let reopened = slew_file::parse_native(&bytes).unwrap();
        assert_eq!(slew_file::serialize_native(&reopened).unwrap(), bytes);
        assert_eq!(reopened.uses_v2_features(), version == 2);
    };
    check_version(2);
    let before = h.ws.project().clone();
    let revision = h.ws.document_revision();
    h.file(FileAction::ManageLibraries);
    assert_eq!(h.search("blocks"), 1);
    let token = h.first_token();
    let session = h.manager().stamp.session_id;
    h.library_op(Op::Remove(token));
    assert_eq!(
        h.manager().pending_row(token).unwrap().label,
        "Pending removal"
    );
    let view = h.files.present_dialog(|| unreachable!()).unwrap();
    assert_eq!(view.escape(), Some(Response::Cancel));
    h.respond(view.escape().unwrap());
    assert!(matches!(h.manager().guard, Some(Guard::Discard)));
    h.respond(Response::Cancel);
    assert_eq!(h.manager().focus(), Some(Op::Undo(token)));
    h.library_op(Op::Undo(token));
    assert_eq!(h.ws.document_revision(), revision);
    assert!(!h.files.present(&h.ws).dirty);
    h.library_op(Op::Check);
    h.library_op(Op::Remove(token));
    assert_eq!(h.manager().pending_count(), 0);
    h.library_op(Op::Remove(h.first_token()));
    assert_eq!(h.ws.project(), &before);
    h.library_op(Op::Confirm);
    assert_eq!(h.manager().stamp.session_id, session);
    assert_eq!(h.manager().query(), "blocks");
    assert_eq!(h.manager().match_count(), 0);
    assert!(
        h.manager()
            .notice
            .as_ref()
            .unwrap()
            .contains("Applied 1 library change.")
    );
    assert!(h.ws.host.available_libraries.is_empty());
    assert!(h.ws.explorer(LayoutTab::Circuits, "").libraries.is_empty());
    assert!(h.files.present(&h.ws).dirty);
    h.ws.editor.undo();
    h.sync_sources();
    assert_eq!(h.ws.project(), &before);
    assert!(h.ws.host.available_libraries.contains("blocks"));
    assert_eq!(h.manager().match_count(), 1);
    assert!(!h.files.present(&h.ws).dirty);
    h.ws.editor.redo();
    h.sync_sources();
    assert_eq!(h.manager().match_count(), 0);
    h.respond(Response::Cancel);
    h.file(FileAction::Save);
    check_version(1);
    assert_eq!(fs::read(file).unwrap(), original);
}

#[test]
fn stale_native_confirmation_cannot_remove_new_uses_and_whole_detach_is_undoable() {
    let mut h = Harness::default();
    let dir = h.ws.library_paths().user_dir.unwrap();
    fs::create_dir(&dir).unwrap();
    let path = dir.join("Blocks.lrs");
    blocks(&path);
    h.add_library(&path);
    let bytes = fs::read(&path).unwrap();
    h.file(FileAction::ManageLibraries);
    let stale = h.first_token();
    h.library_op(Op::Remove(stale));
    let id = h.ws.project().named("Blocks::Public block").unwrap().id;
    h.ws.editor
        .set_tool(slew_editor::editor::Tool::Place(Kind::Subcircuit(id)));
    h.ws.editor.place(Point::new(140, 140));
    h.ws.editor
        .session
        .circuit
        .add_wire(Point::new(80, 140), Point::new(140, 140))
        .unwrap();
    h.ws.editor.sync_project();
    let before = h.ws.project().clone();
    let revision = h.ws.document_revision();
    h.library_op(Op::Confirm);
    assert!(h.manager().error.as_ref().unwrap().contains("changed"));
    assert_eq!(h.ws.document_revision(), revision);
    h.sync_sources();
    let token = h.first_token();
    h.library_op(Op::Remove(token));
    assert!(h.manager().error.is_none());
    h.library_op(Op::Confirm);
    let error = h.manager().error.as_ref().unwrap();
    assert!(
        error.contains("Instances in use 1")
            && error.contains("Blocks::Public block")
            && error.contains("Detach to Local")
    );
    assert_eq!(h.manager().pending_count(), 1);
    assert_eq!(h.ws.document_revision(), revision);
    h.library_op(Op::Detach(token));
    h.library_op(Op::Confirm);
    let detached = h.ws.project().clone();
    assert!(detached.circuit_libraries.is_empty());
    assert!(detached.circuits.iter().all(|d| !d.is_read_only()));
    for def in &before.circuits {
        assert_eq!(detached.circuit(def.id).unwrap().circuit, def.circuit);
    }
    h.respond(Response::Cancel);
    h.ws.editor.undo();
    h.sync_sources();
    assert_eq!(h.ws.project(), &before);
    assert!(h.ws.host.available_libraries.contains("blocks"));
    h.ws.editor.redo();
    h.sync_sources();
    assert_eq!(h.ws.project(), &detached);
    assert!(h.ws.host.available_libraries.is_empty());
    assert_eq!(fs::read(path).unwrap(), bytes);
}

#[test]
fn unused_synced_plugin_removal_refreshes_simulation_tools_and_fallback_on_history() {
    let mut h = Harness::default();
    let (probe, bytes) = crate::tests::support::plugins::fixture("test.removal", 1);
    let dir = h.config_dir.path("fallback");
    fs::create_dir(&dir).unwrap();
    let path = dir.join("missing.wasm");
    fs::write(&path, &bytes).unwrap();
    h.ws.host.fallback_directory = Some(dir);
    let mut project = Project::default();
    project.plugin_sources.clone_from(&probe.plugin_sources);
    h.ws.replace_project(project.clone());
    h.files.storage.bind(h.ws.editor.session.checkpoint());
    h.file(FileAction::ManageLibraries);
    assert_eq!(h.library_status(), Status::Synced);
    assert_eq!(h.ws.host.fallback_sources, project.plugin_sources);
    h.assert_plugin_available(&probe, true);
    h.ws.apply_action(Action::Plugin(0, 0));
    let token = h.first_token();
    h.library_op(Op::Remove(token));
    h.library_op(Op::Discard);
    assert!(!h.files.present(&h.ws).dirty);
    let token = h.first_token();
    h.library_op(Op::Remove(token));
    h.library_op(Op::Confirm);
    assert!(h.files.present(&h.ws).dirty);
    assert_eq!(h.ws.editor.tool, slew_editor::editor::Tool::Select);
    assert!(h.ws.host.fallback_sources.is_empty());
    assert!(h.ws.project().plugin_sources.is_empty());
    assert_eq!(h.manager().total(), 0);
    h.assert_plugin_available(&probe, false);
    h.respond(Response::Cancel);
    h.ws.editor.undo();
    h.sync_sources();
    assert_eq!(h.ws.project(), &project);
    assert!(!h.files.present(&h.ws).dirty);
    assert_eq!(h.ws.host.fallback_sources, project.plugin_sources);
    h.assert_plugin_available(&probe, true);
    h.ws.editor.redo();
    h.sync_sources();
    assert!(h.ws.host.fallback_sources.is_empty());
    h.assert_plugin_available(&probe, false);
    assert_eq!(fs::read(path).unwrap(), bytes);
}

#[test]
fn missing_and_inferred_plugin_instances_offer_relink_instead_of_removal() {
    for explicit in [true, false] {
        let mut h = Harness::default();
        let (mut project, bytes) = crate::tests::support::plugins::fixture("test.blocked", 1);
        if !explicit {
            project.plugin_sources.clear();
        }
        h.ws.replace_project(project.clone());
        h.file(FileAction::ManageLibraries);
        let token = h.first_token();
        h.library_op(Op::Remove(token));
        assert!(h.manager().error.is_none());
        h.library_op(Op::Confirm);
        let error = h.manager().error.as_ref().unwrap();
        assert!(
            error.contains("Plugin-only tool")
                && error.contains("main")
                && error.contains("Instances in use 1")
        );
        assert_eq!(h.manager().pending_count(), 1);
        h.library_op(Op::Undo(token));
        assert_eq!(h.ws.project(), &project);
        assert!(!h.ws.editor.can_undo());
        let path = h.config_dir.path("repair.wasm");
        fs::write(&path, &bytes).unwrap();
        h.library_op(Op::Relink(token));
        h.respond(Response::Pick(path.clone()));
        h.library_op(Op::Confirm);
        assert_eq!(h.library_status(), Status::Synced);
        h.assert_plugin_available(&project, true);
        let token = h.first_token();
        h.library_op(Op::Remove(token));
        assert!(h.manager().enabled(Op::Relink(token)));
        assert_eq!(fs::read(path).unwrap(), bytes);
    }
}

#[test]
fn removing_snapshot_with_inferred_tool_drops_only_its_runtime_dependency() {
    let mut h = Harness::default();
    let dir = h.ws.library_paths().user_dir.unwrap();
    fs::create_dir(&dir).unwrap();
    let path = dir.join("Blocks.lrs");
    let (probe, bytes) = crate::tests::support::plugins::fixture("test.helper", 1);
    fs::write(dir.join("helper.wasm"), &bytes).unwrap();
    let mut upstream = blocks(&path);
    let helper = upstream.named("hidden").unwrap().id;
    let c = &mut upstream.circuit_mut(helper).unwrap().circuit;
    let id = c.add_component(probe.main_circuit().circuit.components[0].clone());
    c.agent_ids.items.insert(id, 301);
    fs::write(&path, slew_file::serialize_native(&upstream).unwrap()).unwrap();
    h.add_library(&path);
    assert!(h.ws.project().plugin_sources.is_empty());
    h.assert_plugin_available(&probe, true);
    h.file(FileAction::ManageLibraries);
    assert_eq!(h.search("test.helper"), 1);
    h.library_op(Op::Remove(h.first_token()));
    h.library_op(Op::Confirm);
    assert!(
        h.manager()
            .error
            .as_ref()
            .unwrap()
            .contains("Blocks::hidden")
    );
    assert_eq!(h.search("blocks"), 1);
    let token = h.first_token();
    h.library_op(Op::Remove(token));
    h.library_op(Op::Confirm);
    h.assert_plugin_available(&probe, false);
    h.respond(Response::Cancel);
    h.ws.editor.undo();
    h.sync_sources();
    assert!(h.ws.project().plugin_sources.is_empty());
    h.assert_plugin_available(&probe, true);
    h.ws.editor.redo();
    h.sync_sources();
    h.assert_plugin_available(&probe, false);
}

#[test]
fn history_supersedes_pending_removal_scan_and_dismissing_still_refreshes_the_host() {
    use crate::background::support::TIMEOUT;
    let mut h = Harness::default();
    let dir = h.ws.library_paths().user_dir.unwrap();
    fs::create_dir(&dir).unwrap();
    let path = dir.join("available.wasm");
    let (probe, bytes) = crate::tests::support::plugins::fixture("test.pending", 1);
    fs::write(&path, &bytes).unwrap();
    h.add_library(&path);
    let (tx, rx) = std::sync::mpsc::channel();
    h.files
        .enable_loading(move || tx.send(()).unwrap())
        .unwrap();
    let ready = || rx.recv_timeout(TIMEOUT).unwrap();
    h.file(FileAction::ManageLibraries);
    ready();
    assert!(h.files.receive_load(&mut h.ws, &mut h.sim));
    let session = h.manager().stamp.session_id;
    assert_eq!(h.search("test.pending"), 1);
    let token = h.first_token();
    h.library_op(Op::Remove(token));
    h.library_op(Op::Confirm);
    ready();
    assert!(h.files.receive_load(&mut h.ws, &mut h.sim));
    ready();
    // Undo before consuming the scanner's now obsolete registry.
    h.ws.editor.undo();
    assert!(h.files.receive_load(&mut h.ws, &mut h.sim));
    ready();
    assert!(h.files.receive_load(&mut h.ws, &mut h.sim));
    assert_eq!(h.manager().stamp.session_id, session);
    assert_eq!(h.manager().query(), "test.pending");
    assert_eq!(h.manager().match_count(), 1);
    h.assert_plugin_available(&probe, true);

    h.ws.editor.redo();
    h.sync_sources();
    ready();
    h.respond(Response::Cancel);
    assert!(h.files.dialog.is_none());
    assert!(h.files.suspends_simulation());
    ready();
    assert!(h.files.receive_load(&mut h.ws, &mut h.sim));
    assert!(!h.files.busy());
    h.assert_plugin_available(&probe, false);
    assert_eq!(fs::read(path).unwrap(), bytes);
    h.files.shutdown_loading();
}

#[cfg(unix)]
mod store {
    use super::*;
    use crate::dialogs::libraries::{Busy, RowToken};
    use crate::tests::support::plugins::fixture;

    fn setup() -> (Harness, PathBuf) {
        let mut h = Harness::default();
        let dir = h.config_dir.0.canonicalize().unwrap();
        h.preferences =
            crate::preferences::Preferences::at(Some(dir.join("preferences.json")), &mut h.ws);
        let root = h.ws.library_paths().user_dir.unwrap();
        fs::create_dir(&root).unwrap();
        (h, root)
    }

    impl Harness {
        fn browse_store(&mut self, query: &str) -> RowToken {
            self.file(FileAction::ManageLibraries);
            self.library_op(Op::Browse);
            assert_eq!(self.search(query), 1);
            self.first_token()
        }

        fn reviewing(&self) -> bool {
            matches!(&self.manager().guard, Some(Guard::Store { .. }))
        }
        fn assert_blocked(&mut self, path: &Path, usage: &str) {
            let token = self.browse_store(path.file_name().unwrap().to_str().unwrap());
            self.library_op(Op::Delete(token));
            assert!(self.manager().guard.is_none() && self.manager().error.is_none());
            self.library_op(Op::Confirm);
            let reason = self.manager().error.as_ref().unwrap();
            assert!(
                reason.contains("test.required 1.0") && reason.contains(usage),
                "{reason}"
            );
            assert!(!self.manager().enabled(Op::Commit));
            self.library_op(Op::Commit);
            assert!(path.exists());
            assert_eq!(self.manager().pending_count(), 1);
            self.library_op(Op::Discard);
            self.respond(Response::Cancel);
        }
    }

    #[test]
    fn source_only_global_ambiguous_and_saved_fallback_wasm_are_blocked() {
        for source in ["explicit", "global", "fallback", "ambiguous", "active"] {
            let (mut h, root) = setup();
            let path = root.join("chosen.wasm");
            let (probe, bytes) = fixture("test.required", 1);
            let (_, other) = fixture("test.unrelated", 1);
            fs::write(&path, &bytes).unwrap();
            let mut project = Project::default();
            let mut s = probe.plugin_sources[0].clone();
            match source {
                "explicit" => s.path = path.display().to_string(),
                "global" => s.path.clear(),
                "ambiguous" | "fallback" => {
                    let shadow = h.config_dir.path("first.wasm");
                    fs::write(&shadow, &bytes).unwrap();
                    s.path = shadow.display().to_string();
                    if source == "fallback" {
                        s.fallback = path.display().to_string();
                        fs::write(&path, &other).unwrap();
                    }
                }
                "active" => s.path.clear(),
                _ => unreachable!(),
            }
            project.plugin_sources.push(s);
            h.ws.replace_project(project.clone());
            if source == "active" {
                h.sync_sources();
                h.assert_plugin_available(&probe, true);
                fs::write(&path, other).unwrap();
                fs::write(root.join("alternate.wasm"), &bytes).unwrap();
            }
            h.assert_blocked(&path, "Project plugin source");
            assert_eq!(h.ws.project(), &project);
        }
    }

    #[test]
    fn final_relink_or_removal_allows_store_delete_and_discard_never_changes_disk() {
        for relink in [false, true] {
            let (mut h, root) = setup();
            let path = root.join("chosen.wasm");
            let (mut project, bytes) = fixture("test.required", 1);
            fs::write(&path, &bytes).unwrap();
            let other = h.config_dir.path("other.wasm");
            fs::write(&other, &bytes).unwrap();
            project.plugin_sources[0].path = path.display().to_string();
            if !relink {
                project.main_circuit_mut().circuit.components.clear();
            }
            h.ws.replace_project(project.clone());
            let token = h.browse_store("chosen.wasm");
            h.library_op(Op::Delete(token));
            h.respond(Response::Cancel);
            h.library_op(Op::DiscardClose);
            assert!(h.files.dialog.is_none());
            assert!(path.exists());
            let token = h.browse_store("chosen.wasm");
            h.library_op(Op::Delete(token));
            h.library_op(Op::Project);
            assert_eq!(h.library_status(), Status::Synced);
            let token = h.first_token();
            if relink {
                h.library_op(Op::Relink(token));
                h.respond(Response::Pick(other.clone()));
            } else {
                h.library_op(Op::Remove(token));
            }
            h.library_op(Op::Confirm);
            assert!(h.reviewing());
            h.respond(Response::Cancel);
            assert_eq!(h.manager().pending_count(), 2);
            assert_eq!(h.ws.project(), &project);
            assert_eq!(fs::read(&path).unwrap(), bytes);
            h.library_op(Op::Confirm);
            h.library_op(Op::Commit);
            assert!(!path.exists());
            if relink {
                assert_eq!(
                    h.ws.project().plugin_sources[0].path,
                    other.to_str().unwrap()
                );
                h.assert_plugin_available(&project, true);
            } else {
                assert!(h.ws.project().plugin_sources.is_empty());
            }
            h.ws.editor.undo();
            assert_eq!(h.ws.project(), &project);
        }
    }

    #[test]
    fn fresh_legacy_fallback_and_recovery_alias_veto_an_open_review() {
        use std::os::unix::fs::symlink;
        let (mut h, root) = setup();
        let module = root.join("chosen.wasm");
        let (mut probe, bytes) = fixture("test.required", 1);
        let (_, other) = fixture("test.other", 1);
        fs::write(&module, &other).unwrap();
        let first = h.config_dir.path("first.wasm");
        fs::write(&first, bytes).unwrap();
        probe.plugin_sources[0].path = first.display().to_string();
        let legacy = h.config_dir.path("legacy");
        fs::create_dir(&legacy).unwrap();
        h.ws.host.fallback_directory = Some(legacy.clone());
        h.ws.replace_project(probe);
        let token = h.browse_store("chosen.wasm");
        h.library_op(Op::Delete(token));
        h.library_op(Op::Confirm);
        assert!(h.reviewing());
        symlink(&module, legacy.join("first.wasm")).unwrap();
        h.library_op(Op::Commit);
        assert_eq!(fs::read(&module).unwrap(), other);
        assert!(matches!(h.manager().page, Page::Browse(_)));
        h.library_op(Op::Delete(h.first_token()));
        h.library_op(Op::Confirm);
        assert!(
            h.manager()
                .error
                .as_ref()
                .unwrap()
                .contains("This project needs")
        );
        h.library_op(Op::Discard);
        h.respond(Response::Cancel);
        let recovery = h.config_dir.path("recovery");
        symlink(&root, &recovery).unwrap();
        h.files.autosave = crate::recovery::Autosave::unobserved(Some(recovery));
        let token = h.browse_store("chosen.wasm");
        assert!(!h.manager().enabled(Op::Delete(token)));
    }

    #[test]
    fn document_and_display_path_cannot_grant_store_authority() {
        let (mut h, root) = setup();
        let path = root.join("Current.lrs");
        blocks(&path);
        let spoof = h.config_dir.path("decoy");
        fs::create_dir_all(spoof.join("libraries")).unwrap();
        blocks(&spoof.join("libraries/Other.lrs"));
        h.ws.host.config_path = Some(spoof.join("preferences.json").display().to_string());
        assert_eq!(
            h.ws.library_paths().user_dir.as_deref(),
            Some(root.as_path())
        );
        assert!(h.files.load(&path, &mut h.ws, &mut h.sim));
        let token = h.browse_store("Current.lrs");
        assert!(!h.manager().enabled(Op::Delete(token)));
        h.library_op(Op::Delete(token));
        assert!(matches!(h.manager().page, Page::Browse(_)));
        assert!(path.is_file());
    }

    #[test]
    fn transitive_helper_without_registration_blocks_wasm_deletion() {
        let (mut h, root) = setup();
        let path = root.join("Blocks.lrs");
        let module = root.join("helper.wasm");
        let (probe, bytes) = fixture("test.required", 1);
        fs::write(&module, bytes).unwrap();
        let mut upstream = blocks(&path);
        let helper = upstream.named("hidden").unwrap().id;
        let c = &mut upstream.circuit_mut(helper).unwrap().circuit;
        let id = c.add_component(probe.main_circuit().circuit.components[0].clone());
        c.agent_ids.items.insert(id, 303);
        fs::write(&path, slew_file::serialize_native(&upstream).unwrap()).unwrap();
        h.add_library(&path);
        assert!(h.ws.project().plugin_sources.is_empty());
        h.assert_blocked(&module, "Blocks::hidden");
        h.assert_plugin_available(&probe, true);
    }

    #[test]
    fn offline_or_alternate_snapshot_refresh_preserves_hints_history_and_search() {
        for alternate in [false, true] {
            let (mut h, root) = setup();
            let path = root.join("Blocks.lrs");
            blocks(&path);
            h.add_library(&path);
            if alternate {
                let other = h.config_dir.path("alternate");
                fs::create_dir(&other).unwrap();
                blocks(&other.join("Blocks.lrs"));
                h.ws.host
                    .libraries
                    .directories
                    .push(other.display().to_string());
            }
            let before = h.ws.project().clone();
            let revision = h.ws.document_revision();
            let token = h.browse_store("user store blocks");
            let session = h.manager().stamp.session_id;
            h.library_op(Op::Delete(token));
            h.library_op(Op::Confirm);
            assert!(matches!(
                &h.manager().guard,
                Some(Guard::Store {
                    snapshots: true,
                    ..
                })
            ));
            assert!(h.manager().enabled(Op::Commit));
            h.library_op(Op::Commit);
            assert!(!path.exists());
            assert_eq!(h.manager().stamp.session_id, session);
            assert_eq!(h.manager().query(), "user store blocks");
            assert_eq!(h.manager().match_count(), 0);
            assert_eq!(h.ws.document_revision(), revision);
            assert_eq!(h.ws.project(), &before);
            assert_eq!(h.ws.host.available_libraries.contains("blocks"), alternate);
            h.library_op(Op::Project);
            assert_eq!(
                h.library_status(),
                if alternate {
                    Status::Synced
                } else {
                    Status::Offline
                }
            );
            h.respond(Response::Cancel);
            h.ws.editor.undo();
            assert!(h.ws.project().circuit_libraries.is_empty());
            assert!(!path.exists());
        }
    }

    #[test]
    fn changed_bytes_stale_tokens_and_new_protections_require_fresh_review() {
        let (mut h, root) = setup();
        let path = root.join("Blocks.lrs");
        let mut upstream = blocks(&path);
        let stale = h.browse_store("blocks");
        h.library_op(Op::Browse);
        h.library_op(Op::Delete(stale));
        assert!(matches!(h.manager().page, Page::Browse(_)));
        let token = h.first_token();
        h.library_op(Op::Delete(token));
        h.library_op(Op::Confirm);
        assert!(h.reviewing());
        h.library_op(Op::Undo(stale));
        assert!(h.reviewing());
        assert!(path.exists());
        upstream.main_circuit_mut().name = "Changed".into();
        let bytes = slew_file::serialize_native(&upstream).unwrap();
        fs::write(&path, &bytes).unwrap();
        h.library_op(Op::Commit);
        assert_eq!(fs::read(&path).unwrap(), bytes);
        assert!(
            h.manager()
                .error
                .as_ref()
                .unwrap()
                .contains("Review it again")
        );
        h.library_op(Op::Discard);
        h.library_op(Op::Browse);
        assert_eq!(h.search("changed"), 1);
        let token = h.first_token();
        h.library_op(Op::Delete(token));
        h.library_op(Op::Confirm);
        let lease = slew_file::libraries::StoreWriter::acquire(&root).unwrap();
        h.library_op(Op::Commit);
        assert!(h.manager().error.as_ref().unwrap().contains("Try again"));
        assert!(path.exists());
        drop(lease);
        h.library_op(Op::Confirm);
        h.ws.host
            .libraries
            .directories
            .push(root.display().to_string());
        h.library_op(Op::Commit);
        assert!(matches!(h.manager().page, Page::Browse(_)));
        h.library_op(Op::Discard);
        h.library_op(Op::Browse);
        assert!(!h.manager().enabled(Op::Delete(h.first_token())));
        assert_eq!(fs::read(&path).unwrap(), bytes);
    }

    #[test]
    fn equal_plugin_sources_are_rechecked_and_undo_cannot_restore_disk_or_cached_code() {
        let (mut h, root) = setup();
        let module = root.join("available.wasm");
        let (mut probe, bytes) = fixture("test.required", 1);
        fs::write(&module, &bytes).unwrap();
        h.add_library(&module);
        let extra = root.join("unrelated.lrs");
        blocks(&extra);
        let token = h.browse_store("unrelated.lrs");
        h.library_op(Op::Delete(token));
        h.library_op(Op::Confirm);
        let before = h.ws.project().clone();
        fs::remove_file(&module).unwrap();
        h.library_op(Op::Commit);
        h.assert_plugin_available(&probe, false);
        assert_eq!(h.ws.project(), &before);
        h.library_op(Op::Project);
        assert_eq!(h.library_status(), Status::Missing);
        h.search("");
        let token = h.first_token();
        h.library_op(Op::Remove(token));
        h.library_op(Op::Confirm);
        fs::write(&module, &bytes).unwrap();
        h.library_op(Op::Browse);
        let token = h.first_token();
        h.library_op(Op::Delete(token));
        h.library_op(Op::Confirm);
        assert!(h.reviewing());
        h.library_op(Op::Commit);
        assert!(!module.exists());
        h.respond(Response::Cancel);
        h.ws.editor.undo();
        h.sync_sources();
        assert_eq!(h.ws.project(), &before);
        assert!(!module.exists());
        assert!(matches!(h.files.dialog, Some(Dialog::Plugins(_))));
        h.respond(Response::Cancel);
        probe.plugin_sources[0].path.clear();
        let c = &mut probe.main_circuit_mut().circuit;
        c.agent_ids.circuit = Some(1001);
        c.agent_ids.items.insert(c.components[0].id, 1002);
        let saved = h.config_dir.path("saved.lrs");
        fs::write(&saved, slew_file::serialize_native(&probe).unwrap()).unwrap();
        assert!(h.files.load(&saved, &mut h.ws, &mut h.sim));
        assert!(matches!(h.files.dialog, Some(Dialog::Plugins(_))));
        h.assert_plugin_available(&probe, false);
        let id = probe.main_circuit().circuit.components[0].id;
        let view = h.sim.view(&[]).unwrap();
        assert_eq!(view.port_value(id, 0).unwrap().bit(0), slew_sim::Bit::Error);
        assert_eq!(view.plugin_graphics(id).unwrap(), &[]);
        assert!(
            !h.ws.project().main_circuit().circuit.components[0]
                .plugin
                .as_ref()
                .unwrap()
                .tool
                .graphics
                .is_empty()
        );
    }

    #[test]
    fn stale_queued_store_commit_restores_files_and_joins() {
        use crate::background::support::TIMEOUT;
        use std::sync::mpsc;
        let (mut h, root) = setup();
        let path = root.join("Blocks.lrs");
        blocks(&path);
        let token = h.browse_store("Blocks");
        let (wake, ready) = mpsc::channel();
        let (release, barrier) = mpsc::channel();
        let block = std::cell::Cell::new(Some(barrier));
        h.files
            .enable_loading(move || {
                wake.send(()).unwrap();
                if let Some(rx) = block.take() {
                    rx.recv_timeout(TIMEOUT).unwrap();
                }
            })
            .unwrap();
        h.library_op(Op::Delete(token));
        h.library_op(Op::Confirm);
        ready.recv_timeout(TIMEOUT).unwrap();
        assert!(h.files.receive_load(&mut h.ws, &mut h.sim));
        h.library_op(Op::Commit);
        assert_eq!(h.manager().busy, Some(Busy::Applying));
        assert!(!h.manager().enabled(Op::Commit));
        let local = h.ws.active_circuit();
        h.ws.apply_action(Action::Visibility(local, CircuitVisibility::Private));
        release.send(()).unwrap();
        ready.recv_timeout(TIMEOUT).unwrap();
        // The worker has published, but the foreground rejects its stale reply.
        assert!(!path.exists());
        assert!(h.files.receive_load(&mut h.ws, &mut h.sim));
        ready.recv_timeout(TIMEOUT).unwrap();
        assert!(h.files.receive_load(&mut h.ws, &mut h.sim));
        assert_eq!(h.manager().pending_count(), 1);
        assert!(path.exists());
        assert_eq!(h.manager().query(), "Blocks");
        assert!(matches!(h.manager().page, Page::Browse(_)));
        h.files.shutdown_loading();
        assert!(h.files.loader_stopped());
    }
}

mod repositories {
    use super::*;
    use crate::{
        dialogs::{
            DialogState, Input,
            libraries::{Busy, RepositoryRow, RepositoryStatus},
        },
        test_support::{repository::Server, wait_until},
    };
    use slew_plugin_fixtures::keyboard;

    impl Harness {
        fn reference(&mut self, text: &str) {
            let mut state = DialogState::default();
            state.present_host(self.files.present_dialog(|| unreachable!()).unwrap());
            state.typing(&mut self.ws, Input::RepositoryRef, text);
            self.files
                .dialog
                .as_mut()
                .unwrap()
                .accept_edits(state.host.unwrap());
        }

        fn finish_repository(&mut self) {
            wait_until(|| {
                self.files.receive_load(&mut self.ws, &mut self.sim);
                !self.files.loading()
            });
            assert_eq!(self.manager().busy, None);
        }

        fn fetch(&mut self, url: &str) {
            self.reference(url);
            self.library_op(Op::Fetch);
            assert_eq!(self.manager().busy, Some(Busy::Remote));
            assert_eq!(self.manager().progress_label(), "Fetching manifest…");
            self.finish_repository();
        }

        fn remote_rows(&self) -> &[RepositoryRow] {
            let m = self.manager();
            assert!(matches!(m.page, Page::Repositories));
            m.repositories
                .iter()
                .find(|r| r.reference == m.reference())
                .map_or(&[], |r| &r.rows)
        }
    }

    fn foo(value: u32) -> (Project, Vec<u8>) {
        crate::tests::support::plugins::versioned_fixture("org.slew.foo", "1.0.0", value)
    }

    #[test]
    fn switch_used_local_wasm_to_remote_or_exact_installed_copy_in_one_undo() {
        for (local_value, installed) in [(1, false), (0, false), (0, true)] {
            let mut h = Harness::default();
            let (mut project, local) = foo(local_value);
            let (_, remote) = foo(1);
            assert_eq!(local == remote, local_value == 1);
            let server = Server::plugin(&remote, "org.slew.foo", "foo.wasm");
            h.files.allow_loopback_repositories();
            let path = h.config_dir.path("plugins/foo/foo.wasm");
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(&path, &local).unwrap();
            let dest = h.ws.library_paths().user_dir.unwrap().join("foo.wasm");
            if installed {
                fs::create_dir_all(dest.parent().unwrap()).unwrap();
                fs::write(&dest, &remote).unwrap();
            }
            project.plugin_sources[0].path = path.display().to_string();
            h.ws.replace_project(project.clone());
            h.file(FileAction::ManageLibraries);
            assert_eq!(h.library_status(), Status::Synced);
            let token = h.first_token();
            h.library_op(Op::Remove(token));
            assert!(h.manager().error.is_none());
            assert_eq!(
                h.manager().pending_row(token).unwrap().label,
                "Pending removal"
            );
            h.library_op(Op::Repositories);
            h.fetch(&server.url("slew-plugins.json"));
            let row = &h.remote_rows()[1];
            assert_eq!(
                row.status,
                if installed {
                    RepositoryStatus::Installed
                } else {
                    RepositoryStatus::Available
                }
            );
            let token = row.token;
            h.library_op(if local_value == 1 {
                Op::Download(token)
            } else {
                Op::Stage(token)
            });
            assert_eq!(
                h.manager().pending_row(token).unwrap().label,
                "Pending switch"
            );
            assert_eq!(server.requests(), 1);
            assert_eq!(h.ws.project(), &project);
            assert_eq!(dest.exists(), installed);
            h.library_op(Op::Confirm);
            h.finish_repository();
            assert_eq!(h.manager().error, None);
            assert_eq!(h.manager().pending_count(), 0);
            assert_eq!(server.requests(), if installed { 1 } else { 2 });
            assert_eq!(
                h.ws.project().plugin_sources[0].path,
                dest.to_str().unwrap()
            );
            assert_eq!(h.files.active_paths.values().next(), Some(&dest));
            assert_eq!(fs::read(&dest).unwrap(), remote);
            h.assert_plugin_available(&project, true);
            h.ws.editor.undo();
            h.sync_sources();
            assert_eq!(h.ws.project(), &project);
            assert!(!h.ws.editor.can_undo());
            assert_eq!(h.files.active_paths.values().next(), Some(&path));
            assert_eq!(fs::read(&path).unwrap(), local);
            assert_eq!(fs::read(&dest).unwrap(), remote);
        }
    }

    #[test]
    fn two_expanded_repositories_share_search_and_commit_a_single_draft() {
        let mut h = Harness::default();
        let (_, module) = foo(1);
        let a = Server::plugin(&module, "org.slew.foo", "foo.wasm");
        let b = Server::new(keyboard());
        h.files.allow_loopback_repositories();
        h.ws.host.libraries.repositories = vec![a.url("slew-plugins.json")];
        h.file(FileAction::ManageLibraries);
        h.library_op(Op::Repositories);
        assert_eq!((a.requests(), b.requests()), (0, 0));
        h.library_op(Op::ToggleRepository(0));
        h.finish_repository();
        h.fetch(&b.url("slew-plugins.json"));
        assert_eq!(h.manager().repositories.len(), 2);
        assert!(h.manager().repositories.iter().all(|r| r.expanded));
        assert_eq!(h.manager().total(), 6);
        assert_eq!(h.search("future"), 4);
        assert_eq!(h.search("foo.wasm"), 1);
        let first = h.first_token();
        h.library_op(Op::Stage(first));
        h.library_op(Op::ToggleRepository(0));
        assert_eq!(h.manager().match_count(), 0);
        assert!(!h.manager().enabled(Op::Undo(first)));
        assert_eq!(h.search("交互输入"), 1);
        h.library_op(Op::Stage(h.first_token()));
        h.library_op(Op::ToggleRepository(0));
        assert_eq!(h.manager().match_count(), 2);
        assert_eq!(h.manager().pending_count(), 4);
        assert!(h.manager().pending_row(first).unwrap().download);
        h.library_op(Op::Project);
        h.library_op(Op::Repositories);
        assert!(h.manager().repositories.iter().all(|r| r.expanded));
        assert_eq!(h.manager().match_count(), 2);
        assert_eq!((a.requests(), b.requests()), (1, 1));
        assert!(h.ws.project().plugin_sources.is_empty());
        h.library_op(Op::Confirm);
        h.finish_repository();
        assert_eq!(h.manager().error, None);
        assert_eq!((a.requests(), b.requests()), (2, 2));
        assert_eq!(h.manager().pending_count(), 0);
        assert_eq!(h.ws.project().plugin_sources.len(), 2);
        let dir = h.ws.library_paths().user_dir.unwrap();
        assert_eq!(fs::read(dir.join("foo.wasm")).unwrap(), module);
        assert_eq!(fs::read(dir.join("input.wasm")).unwrap(), keyboard());
        for repo in &h.manager().repositories {
            assert_eq!(repo.rows[1].status, RepositoryStatus::Installed);
        }
        h.ws.editor.undo();
        assert!(h.ws.project().plugin_sources.is_empty());
        assert!(!h.ws.editor.can_undo());
    }

    #[test]
    fn expanding_after_a_full_page_reveals_the_new_card_and_preserves_other_sources_on_error() {
        use crate::dialogs::libraries::WINDOW;
        let mut h = Harness::default();
        let server = Server::new(keyboard());
        h.files.allow_loopback_repositories();
        h.ws.host.libraries.repositories = vec![
            server.url("many"),
            server.url("slew-plugins.json"),
            server.url("reserved"),
        ];
        h.file(FileAction::ManageLibraries);
        h.library_op(Op::Repositories);
        for i in 0..2 {
            h.library_op(Op::ToggleRepository(i));
            h.finish_repository();
        }
        assert_eq!(h.manager().first(), WINDOW);
        assert_eq!(h.manager().visible_plugins(0).count(), 1);
        assert_eq!(h.manager().visible_plugins(1).count(), 3);
        let token = h.manager().repositories[1].rows[1].token;
        h.library_op(Op::Stage(token));
        h.library_op(Op::ToggleRepository(2));
        h.finish_repository();
        assert!(
            h.manager().repositories[2]
                .error
                .as_deref()
                .unwrap()
                .contains("circuit")
        );
        assert!(h.manager().pending_row(token).is_some());
        h.library_op(Op::Previous);
        assert!(!h.manager().enabled(Op::Undo(token)));
        h.library_op(Op::ToggleRepository(1));
        h.library_op(Op::ToggleRepository(1));
        assert_eq!(h.manager().first(), WINDOW);
        assert!(h.manager().enabled(Op::Undo(token)));
        h.library_op(Op::Undo(token));
        assert_eq!(h.manager().pending_count(), 0);
        assert_eq!(server.requests(), 3);
    }

    #[test]
    fn identical_entries_keep_pending_actions_on_the_selected_source() {
        let mut h = Harness::default();
        let a = Server::new(keyboard());
        let b = Server::new(keyboard());
        h.files.allow_loopback_repositories();
        h.ws.host.libraries.repositories =
            vec![a.url("slew-plugins.json"), b.url("slew-plugins.json")];
        h.file(FileAction::ManageLibraries);
        h.library_op(Op::Repositories);
        h.library_op(Op::ToggleRepository(0));
        h.finish_repository();
        h.library_op(Op::Stage(h.manager().repositories[0].rows[1].token));
        b.pause(true);
        h.library_op(Op::ToggleRepository(1));
        wait_until(|| b.requests() == 1);
        h.library_op(Op::ToggleRepository(1));
        b.pause(false);
        h.finish_repository();
        assert!(!h.manager().repositories[1].expanded);
        h.library_op(Op::ToggleRepository(1));
        assert!(!h.files.loading());
        let first = h.manager().repositories[0].rows[1].token;
        let second = h.manager().repositories[1].rows[1].token;
        assert_ne!(first.widget_key(), second.widget_key());
        assert!(h.manager().enabled(Op::Undo(first)));
        assert!(!h.manager().enabled(Op::Undo(second)));
        h.library_op(Op::Stage(second));
        assert!(!h.manager().enabled(Op::Undo(first)));
        assert!(h.manager().enabled(Op::Undo(second)));
        h.library_op(Op::RefreshRepository(1));
        h.finish_repository();
        assert!(
            h.manager()
                .pending_row(h.manager().repositories[1].rows[1].token)
                .unwrap()
                .download
        );
        assert!(!h.manager().enabled(Op::Undo(second)));
        h.library_op(Op::Discard);
        assert_eq!(h.manager().pending_count(), 0);
        assert_eq!((a.requests(), b.requests()), (1, 2));
        assert!(!h.ws.library_paths().user_dir.unwrap().exists());
    }

    #[test]
    fn a_failed_second_download_keeps_both_bindings_and_files_unpublished() {
        let mut h = Harness::default();
        let before = h.ws.project().clone();
        let root = h.ws.library_paths().user_dir.unwrap();
        let (_, foo) = foo(1);
        let good = Server::plugin(&foo, "org.slew.foo", "foo.wasm");
        let bad = Server::new(keyboard());
        h.files.allow_loopback_repositories();
        h.file(FileAction::ManageLibraries);
        h.library_op(Op::Repositories);
        h.fetch(&good.url("slew-plugins.json"));
        h.library_op(Op::Stage(h.remote_rows()[1].token));
        h.fetch(&bad.url("bad-digest"));
        h.library_op(Op::Stage(h.remote_rows()[0].token));
        h.library_op(Op::Confirm);
        h.finish_repository();
        assert_eq!((good.requests(), bad.requests()), (2, 2));
        assert!(h.manager().error.as_deref().unwrap().contains("SHA-256"));
        assert_eq!(h.manager().pending_count(), 4);
        assert_eq!(h.ws.project(), &before);
        assert!(!h.ws.editor.can_undo());
        assert!(!root.exists());
        h.library_op(Op::Undo(h.remote_rows()[0].token));
        h.library_op(Op::Confirm);
        h.finish_repository();
        assert_eq!(h.manager().pending_count(), 0);
        assert_eq!(fs::read(root.join("foo.wasm")).unwrap(), foo);
        assert_eq!(h.ws.project().plugin_sources.len(), 1);
    }

    #[test]
    fn reject_a_verified_download_that_does_not_match_every_saved_tool() {
        let mut h = Harness::default();
        let (mut project, module) = foo(1);
        let mut different = project.main_circuit().circuit.components[0].clone();
        different.plugin.as_mut().unwrap().tool.name = "Other definition".into();
        let helper = project.add("helper".into()).unwrap();
        let circuit = project.circuit_mut(helper).unwrap();
        circuit.visibility = CircuitVisibility::Private;
        circuit.circuit.add_component(different);
        let server = Server::plugin(&module, "org.slew.foo", "foo.wasm");
        h.files.allow_loopback_repositories();
        h.ws.replace_project(project.clone());
        h.file(FileAction::ManageLibraries);
        h.library_op(Op::Repositories);
        h.fetch(&server.url("slew-plugins.json"));
        h.library_op(Op::Stage(h.remote_rows()[1].token));
        h.library_op(Op::Confirm);
        h.finish_repository();
        assert!(
            h.manager()
                .error
                .as_deref()
                .unwrap()
                .contains("definition differs")
        );
        assert_eq!(h.manager().pending_count(), 2);
        assert_eq!(h.ws.project(), &project);
        assert!(!h.ws.editor.can_undo());
        assert!(!h.ws.library_paths().user_dir.unwrap().exists());
    }

    #[cfg(unix)]
    #[test]
    fn replace_active_store_module_only_after_review_without_redownloading() {
        for local in [false, true] {
            let mut h = Harness::default();
            let (mut project, old) = foo(0);
            let (_, new) = foo(1);
            let server = Server::plugin(&new, "org.slew.foo", "foo.wasm");
            h.files.allow_loopback_repositories();
            let dest = h.ws.library_paths().user_dir.unwrap().join("foo.wasm");
            fs::create_dir_all(dest.parent().unwrap()).unwrap();
            fs::write(&dest, &old).unwrap();
            let binding = if local {
                let path = h.config_dir.path("local.wasm");
                fs::write(&path, &old).unwrap();
                path
            } else {
                dest.clone()
            };
            project.plugin_sources[0].path = binding.display().to_string();
            h.ws.replace_project(project.clone());
            h.file(FileAction::ManageLibraries);
            h.library_op(Op::Browse);
            let token = h.first_token();
            h.library_op(Op::Delete(token));
            assert!(h.manager().error.is_none());
            h.library_op(Op::Confirm);
            assert!(
                h.manager()
                    .error
                    .as_ref()
                    .unwrap()
                    .contains("This project needs")
            );
            assert_eq!(h.manager().pending_count(), 1);
            assert_eq!(fs::read(&dest).unwrap(), old);
            h.library_op(Op::Repositories);
            h.fetch(&server.url("slew-plugins.json"));
            assert_eq!(h.remote_rows()[1].status, RepositoryStatus::UpdateAvailable);
            h.library_op(Op::Download(h.remote_rows()[1].token));
            h.library_op(Op::Confirm);
            h.finish_repository();
            assert!(
                matches!(&h.manager().guard, Some(Guard::Store{files,..}) if files==&[(dest.clone(),true)])
            );
            assert_eq!(fs::read(&dest).unwrap(), old);
            assert_eq!(h.ws.project(), &project);
            h.library_op(Op::Commit);
            assert_eq!(h.manager().error, None);
            assert_eq!(server.requests(), 2);
            assert_eq!(fs::read(&dest).unwrap(), new);
            assert_eq!(h.files.store_epoch, 1);
            assert_eq!(h.files.active_epoch, 1);
            assert_eq!(h.manager().pending_count(), 0);
            assert_eq!(h.files.active_paths.values().next(), Some(&binding));
            assert_eq!(h.ws.project(), &project);
            assert!(!h.ws.editor.can_undo());
            if local {
                assert_eq!(fs::read(binding).unwrap(), old);
            } else {
                h.assert_plugin_available(&project, true);
            }
        }
    }

    #[test]
    fn removing_every_saved_repository_leaves_the_manager_empty() {
        let mut h = Harness::default();
        h.ws.host.libraries.repositories.clear();
        h.file(FileAction::ManageLibraries);
        h.library_op(Op::Repositories);
        assert!(h.manager().repositories.is_empty());
    }

    #[test]
    fn opening_and_resolution_stay_offline_until_explicit_fetch_and_verified_install() {
        let mut h = Harness::default();
        let server = Server::new(keyboard());
        let url = server.url("slew-plugins.json");
        h.files.allow_loopback_repositories();
        // Inject a saved loopback URL only in this isolated fixture.
        h.ws.host.libraries.repositories = vec![url.clone()];
        let path = h.config_dir.path("using.lrs");
        let mut project = Project::default();
        project.main_circuit_mut().circuit.agent_ids.circuit = Some(100);
        project
            .plugin_sources
            .push(slew_core::plugin::PluginSource {
                plugin: "org.slew.input".into(),
                version: "1.0.0".into(),
                path: "input.wasm".into(),
                fallback: String::new(),
            });
        fs::write(&path, slew_file::serialize_native(&project).unwrap()).unwrap();
        assert!(h.files.load(&path, &mut h.ws, &mut h.sim));
        assert!(matches!(h.files.dialog, Some(Dialog::Plugins(_))));
        h.respond(Response::Cancel);
        let before = h.ws.project().clone();
        let revision = h.ws.document_revision();
        h.file(FileAction::ManageLibraries);
        assert_eq!(h.library_status(), Status::Missing);
        h.library_op(Op::Check);
        h.library_op(Op::Browse);
        h.library_op(Op::Repositories);
        assert_eq!(h.manager().repositories[0].reference, url);
        assert!(!h.manager().repositories[0].expanded);
        assert_eq!(server.requests(), 0);
        h.reference(&url);
        h.library_op(Op::ToggleRepository(0));
        assert!(h.manager().repositories[0].busy);
        h.finish_repository();
        assert_eq!(server.requests(), 1);
        h.library_op(Op::ToggleRepository(0));
        assert_eq!(h.manager().total(), 0);
        h.library_op(Op::ToggleRepository(0));
        assert!(!h.files.loading());
        assert_eq!(server.requests(), 1);
        assert_eq!(h.remote_rows().len(), 3);
        let rows = h.remote_rows();
        assert_eq!(
            rows[0].status,
            RepositoryStatus::Incompatible("Requires ABI 6.".into())
        );
        assert_eq!(
            rows[2].status,
            RepositoryStatus::Incompatible("Requires Slew 999.0.0 or later.".into())
        );
        assert_eq!(rows[1].status, RepositoryStatus::Available);
        for i in [0, 2] {
            let op = Op::Download(h.remote_rows()[i].token);
            assert!(!h.manager().enabled(op));
            h.library_op(op);
        }
        let token = h.remote_rows()[1].token;
        assert_eq!(h.search("test.abi"), 1);
        h.library_op(Op::Download(token));
        assert!(!h.files.loading());
        assert_eq!(
            h.search("交互输入 interactive ORG.SLEW.Input 1.0.0 input.wasm"),
            1
        );
        assert_eq!(h.manager().visible(), [1]);
        assert_eq!(server.requests(), 1);
        h.library_op(Op::Download(token));
        assert_eq!(server.requests(), 1);
        h.library_op(Op::Confirm);
        assert_eq!(h.manager().progress_label(), "Downloading…");
        h.finish_repository();
        assert_eq!(h.files.store_epoch, 1);
        assert_eq!(h.files.active_epoch, 1);
        assert_eq!(
            h.manager().notice.as_deref(),
            Some("Applied 1 library change.")
        );
        assert_eq!(h.remote_rows()[1].status, RepositoryStatus::Installed);
        assert!(!h.manager().enabled(Op::Download(h.first_token())));
        assert_eq!(
            fs::read(h.ws.library_paths().user_dir.unwrap().join("input.wasm")).unwrap(),
            keyboard()
        );
        assert!(h.ws.plugin_dependencies().next().unwrap().1);
        h.search("");
        h.library_op(Op::Browse);
        assert!(
            matches!(&h.manager().page,Page::Browse(rows) if rows.iter().any(|r|r.title.contains("org.slew.input")))
        );
        h.library_op(Op::Project);
        assert_eq!(h.library_status(), Status::Synced);
        h.library_op(Op::Repositories);
        assert_eq!(h.remote_rows()[1].status, RepositoryStatus::Installed);
        h.library_op(Op::Download(token));
        assert_eq!(server.requests(), 2);
        assert_eq!(&before, h.ws.project());
        assert_eq!(h.ws.document_revision(), revision);
        assert!(!h.ws.editor.can_undo() && !h.files.present(&h.ws).dirty);
    }

    #[test]
    fn disallowed_manifests_and_unverified_assets_never_reach_the_store() {
        let mut h = Harness::default();
        let server = Server::new(keyboard());
        h.file(FileAction::ManageLibraries);
        h.library_op(Op::Repositories);
        h.fetch(&server.url("slew-plugins.json"));
        assert!(
            h.manager()
                .repositories
                .last()
                .unwrap()
                .error
                .as_ref()
                .unwrap()
                .contains("HTTPS")
        );
        assert_eq!(server.requests(), 0);
        h.files.allow_loopback_repositories();
        h.fetch(&server.url("reserved"));
        assert!(h.remote_rows().is_empty());
        assert!(
            h.manager()
                .repositories
                .last()
                .unwrap()
                .error
                .as_ref()
                .unwrap()
                .contains("circuit")
        );
        assert_eq!(server.requests(), 1);
        let dir = h.ws.library_paths().user_dir.unwrap();
        for (path, reason) in [("bad-digest", "SHA-256"), ("bad-id", "identity or version")] {
            h.fetch(&server.url(path));
            h.library_op(Op::Download(h.remote_rows()[0].token));
            h.library_op(Op::Confirm);
            h.finish_repository();
            assert!(h.manager().error.as_ref().unwrap().contains(reason));
            assert!(!dir.exists());
            h.library_op(Op::Discard);
        }
        assert_eq!(server.requests(), 5);
        assert_eq!(h.files.store_epoch, 0);
    }

    #[test]
    fn available_update_never_clobbers_the_users_module_or_accepts_a_previous_token() {
        let mut h = Harness::default();
        let server = Server::new(keyboard());
        h.files.allow_loopback_repositories();
        let dir = h.ws.library_paths().user_dir.unwrap();
        fs::create_dir_all(&dir).unwrap();
        let mut manifest = slew_plugin::Plugin::load(keyboard())
            .unwrap()
            .manifest()
            .clone();
        manifest.version = "0.9.0".into();
        let previous = slew_plugin_fixtures::Fixture::new(manifest).wasm();
        let path = dir.join("input.wasm");
        fs::write(&path, &previous).unwrap();
        h.file(FileAction::ManageLibraries);
        h.library_op(Op::Repositories);
        let url = server.url("slew-plugins.json");
        h.fetch(&url);
        let stale = h.remote_rows()[1].token;
        let index = h.manager().repositories.len() - 1;
        h.library_op(Op::RefreshRepository(index));
        h.finish_repository();
        h.library_op(Op::Download(stale));
        assert!(!h.files.loading());
        assert_eq!(server.requests(), 2);
        assert_eq!(h.remote_rows()[1].status, RepositoryStatus::UpdateAvailable);
        h.library_op(Op::Download(h.remote_rows()[1].token));
        h.library_op(Op::Confirm);
        h.finish_repository();
        assert!(
            h.manager()
                .error
                .as_ref()
                .unwrap()
                .contains("different library")
        );
        assert_eq!(fs::read(path).unwrap(), previous);
        assert_eq!(h.files.store_epoch, 0);
        assert_eq!(server.requests(), 3);
    }

    #[test]
    fn cancellation_and_dismissal_discard_late_replies_and_join_workers() {
        let mut h = Harness::default();
        let slow = Server::new(keyboard());
        let fast = Server::new(keyboard());
        h.files.allow_loopback_repositories();
        h.file(FileAction::ManageLibraries);
        h.library_op(Op::Repositories);
        slow.pause(true);
        h.reference(&slow.url("other"));
        h.library_op(Op::Fetch);
        wait_until(|| slow.requests() == 1);
        let serial = h.manager().remote_serial;
        h.library_op(Op::CancelRemote);
        assert!(!h.files.loading());
        assert_eq!(h.manager().notice.as_deref(), Some("Cancelled"));
        h.fetch(&fast.url("slew-plugins.json"));
        assert!(h.manager().remote_serial > serial);
        assert_eq!(h.remote_rows().len(), 3);
        slow.pause(false);
        wait_until(|| h.files.load_ready());
        assert!(!h.files.receive_load(&mut h.ws, &mut h.sim));
        assert_eq!(h.remote_rows().len(), 3);
        let session = h.manager().stamp.session_id;
        let old_token = h.remote_rows()[1].token;
        fast.pause(true);
        h.library_op(Op::Download(old_token));
        h.library_op(Op::Confirm);
        wait_until(|| fast.requests() == 2);
        let old_view = h.files.present_dialog(|| unreachable!()).unwrap();
        h.respond(Response::Cancel);
        assert!(matches!(h.manager().guard, Some(Guard::Discard)));
        h.library_op(Op::DiscardClose);
        assert!(!h.files.busy());
        h.file(FileAction::ManageLibraries);
        h.library_op(Op::Repositories);
        h.fetch(&slow.url("slew-plugins.json"));
        assert_ne!(h.manager().stamp.session_id, session);
        h.files.answer(
            (old_view, Response::Library(Op::CancelRemote)),
            &mut h.ws,
            &mut h.sim,
            &mut h.preferences,
        );
        h.library_op(Op::Download(old_token));
        fast.pause(false);
        wait_until(|| h.files.load_ready());
        assert!(!h.files.receive_load(&mut h.ws, &mut h.sim));
        assert_eq!(h.remote_rows()[1].status, RepositoryStatus::Available);
        assert!(
            h.manager().notice.is_none()
                && h.manager().repositories.iter().all(|r| r.error.is_none())
        );
        assert_eq!(h.files.store_epoch, 0);
        assert!(
            !h.ws
                .library_paths()
                .user_dir
                .unwrap()
                .join("input.wasm")
                .exists()
        );
        h.library_op(Op::Fetch);
        h.files.shutdown_loading();
        assert!(!h.files.loading() && !h.files.load_ready());
    }
}
