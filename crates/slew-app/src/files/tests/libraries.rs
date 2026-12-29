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

use crate::dialogs::libraries::{Manager, Op, Page, Status};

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
        assert!(!self.files.loading());
        assert!(matches!(self.manager().page, Page::Browse(_)));
        assert!(self.manager().notice.as_ref().unwrap().contains("Added"));
        self.respond(Response::Cancel);
        assert!(!self.files.busy());
    }
    fn first_token(&self) -> crate::dialogs::libraries::RowToken {
        let m = self.manager();
        let i = m.visible()[0];
        match &m.page {
            Page::Project(rows) => rows[i].token,
            Page::Browse(rows) => rows[i].token,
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
fn browse_install_add_relink_and_detach_are_explicit() {
    let mut h = Harness::default();
    let source = h.config_dir.path("Blocks.lrs");
    let mut upstream = blocks(&source);
    h.file(FileAction::ManageLibraries);
    h.library_op(Op::Browse);
    let dir = h.ws.library_paths().user_dir.unwrap();
    let installed = dir.join("Blocks.lrs");
    for notice in [
        "Library installed",
        "Already installed",
        "A different library",
    ] {
        if notice == "A different library" {
            upstream.main_circuit_mut().name = "Changed".into();
            fs::write(&source, slew_file::serialize_native(&upstream).unwrap()).unwrap();
        }
        h.library_op(Op::Install);
        h.respond(Response::Pick(source.clone()));
        assert!(h.manager().notice.as_ref().unwrap().contains(notice));
        let Page::Browse(rows) = &h.manager().page else {
            panic!()
        };
        assert_eq!(rows[0].circuits, ["Public block"]);
    }
    assert!(!h.files.present(&h.ws).dirty);
    h.library_op(Op::Add(h.first_token()));
    assert!(matches!(h.manager().page, Page::Browse(_)));
    assert!(
        h.manager()
            .notice
            .as_ref()
            .unwrap()
            .contains("Added Blocks to project.")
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
    assert_eq!(h.library_status(), Status::Synced);
    assert!(
        h.manager()
            .notice
            .as_ref()
            .unwrap()
            .contains("Relinked Blocks.")
    );
    h.library_op(Op::Detach(h.first_token()));
    assert!(matches!(&h.manager().page, Page::Project(rows) if rows.is_empty()));
    assert!(
        h.manager()
            .notice
            .as_ref()
            .unwrap()
            .contains("Detached Blocks.")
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
        assert_eq!(h.library_status(), Status::Synced);
        assert!(
            h.manager()
                .notice
                .as_ref()
                .unwrap()
                .contains("Updated Blocks.")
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
    assert!(h.manager().notice.as_ref().unwrap().contains("changed"));
    assert_eq!(h.ws.project(), &before);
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
    assert!(h.manager().notice.as_ref().unwrap().contains("changed"));
    h.library_op(Op::Add(h.first_token()));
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
    assert!(h.manager().notice.as_ref().unwrap().contains("changed"));
    fs::write(&moved, &changed).unwrap();
    h.library_op(Op::Preview(h.first_token()));
    assert!(matches!(h.manager().page, Page::Preview { .. }));
    h.library_op(Op::Project);
    assert_eq!(h.manager().query(), "renamed.lrs 有可用更新");
    assert_eq!(h.manager().visible(), [1]);
    assert_eq!(h.manager().focus(), Some(Op::Preview(h.first_token())));
    h.library_op(Op::Preview(h.first_token()));
    h.library_op(Op::Apply);
    assert_eq!(h.manager().match_count(), 0);
    assert_eq!(h.manager().stamp.session_id, session);
    assert_eq!(
        h.ws.project().circuit_libraries[1].content_sha256,
        slew_file::libraries::sha256(&changed)
    );
    assert_eq!(h.search("renamed.lrs"), 1);
    h.library_op(Op::Detach(h.first_token()));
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
    let bytes = include_bytes!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../plugins/input/input.wasm"
    ));
    fs::write(dir.join("input.wasm"), bytes).unwrap();
    h.file(FileAction::ManageLibraries);
    h.library_op(Op::Browse);
    let query = "按键控制器 交互输入 key controller wasm";
    assert_eq!(h.search(query), 1);
    h.library_op(Op::Add(h.first_token()));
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
    assert_eq!(h.ws.project().plugin_sources[0].path, "missing.wasm");
    h.library_op(op);
    h.respond(Response::Pick(file.clone()));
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
    assert!(h.manager().notice.as_ref().unwrap().contains("changed"));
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
    assert_eq!(h.manager().busy, Some(Busy::Installing));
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
    assert_eq!(h.manager().busy, Some(Busy::Installing));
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
            .contains("Library installed")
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
    assert_eq!(h.manager().busy, Some(Busy::Preparing));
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
            .contains("Added Blocks")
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

    fn removal(&self) -> &crate::dialogs::libraries::Removal {
        let Page::Removal { impact, .. } = &self.manager().page else {
            panic!("expected a removal confirmation")
        };
        impact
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
    assert!(h.removal().removable());
    let view = h.files.present_dialog(|| unreachable!()).unwrap();
    assert_eq!(view.escape(), Some(Response::Cancel));
    h.respond(view.escape().unwrap());
    assert_eq!(h.manager().focus(), Some(Op::Remove(h.first_token())));
    assert_eq!(h.ws.document_revision(), revision);
    assert!(!h.files.present(&h.ws).dirty);
    let fresh = h.first_token();
    h.library_op(Op::Remove(token));
    assert!(matches!(h.manager().page, Page::Project(_)));
    h.library_op(Op::Remove(fresh));
    h.library_op(Op::ConfirmRemove(token));
    assert_eq!(h.ws.project(), &before);
    h.library_op(Op::ConfirmRemove(fresh));
    assert_eq!(h.manager().stamp.session_id, session);
    assert_eq!(h.manager().query(), "blocks");
    assert_eq!(h.manager().match_count(), 0);
    assert!(
        h.manager()
            .notice
            .as_ref()
            .unwrap()
            .contains("Removed Blocks")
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
    h.library_op(Op::ConfirmRemove(stale));
    assert!(h.manager().notice.as_ref().unwrap().contains("changed"));
    assert_eq!(h.ws.document_revision(), revision);
    h.respond(Response::Cancel);
    let token = h.first_token();
    h.library_op(Op::Remove(token));
    assert_eq!(h.removal().usage().instances, 1);
    assert!(!h.manager().enabled(Op::ConfirmRemove(token)));
    assert!(h.manager().enabled(Op::Detach(token)));
    h.library_op(Op::ConfirmRemove(token));
    assert_eq!(h.ws.document_revision(), revision);
    h.library_op(Op::Detach(token));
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
    assert!(h.removal().removable());
    h.respond(Response::Cancel);
    assert!(!h.files.present(&h.ws).dirty);
    let token = h.first_token();
    h.library_op(Op::Remove(token));
    h.library_op(Op::ConfirmRemove(token));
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
    use crate::dialogs::libraries::Removal;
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
        let Removal::Plugin(impact) = h.removal() else {
            panic!()
        };
        assert_eq!(impact.explicit, explicit);
        assert_eq!(impact.usage.parents[0].targets["Plugin-only tool"].len(), 1);
        assert!(!h.manager().enabled(Op::ConfirmRemove(token)));
        assert!(!h.manager().enabled(Op::Detach(token)));
        assert!(h.manager().enabled(Op::Relink(token)));
        h.library_op(Op::ConfirmRemove(token));
        assert_eq!(h.ws.project(), &project);
        assert!(!h.ws.editor.can_undo());
        let path = h.config_dir.path("repair.wasm");
        fs::write(&path, &bytes).unwrap();
        h.library_op(Op::Relink(token));
        h.respond(Response::Pick(path.clone()));
        assert_eq!(h.library_status(), Status::Synced);
        h.assert_plugin_available(&project, true);
        let token = h.first_token();
        h.library_op(Op::Remove(token));
        assert!(!h.removal().removable());
        assert!(!h.manager().enabled(Op::Relink(token)));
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
    assert_eq!(h.removal().usage().parents[0].name, "Blocks::hidden");
    h.respond(Response::Cancel);
    assert_eq!(h.search("blocks"), 1);
    let token = h.first_token();
    h.library_op(Op::Remove(token));
    h.library_op(Op::ConfirmRemove(token));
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
    h.library_op(Op::ConfirmRemove(token));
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
