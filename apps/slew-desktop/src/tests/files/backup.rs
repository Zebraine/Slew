use super::*;
use crate::tests::support::Temp;

use std::fs;

#[test]
fn first_save_binds_native_and_legacy_save_as_requires_a_type_and_confirmation() {
    let mut h = super::Harness::default();
    let dir = Temp::new();
    h.files.directory.clone_from(&dir.0);
    h.files.request(FileAction::New, &mut h.ws, &mut h.sim);
    h.files.request(FileAction::Save, &mut h.ws, &mut h.sim);
    assert!(matches!(
        h.dialog(),
        Some(Dialog::Picker(Picker {
            mode: Mode::Save(Format::Lrs),
            ..
        }))
    ));
    h.click("Save");
    let native = dir.path("Untitled.lrs");
    assert!(slew_file::parse_native(&fs::read(&native).unwrap()).is_ok());
    assert_eq!(h.files.storage.path.as_ref(), Some(&native));
    let legacy = dir.path("Untitled.circ");
    h.files.request(FileAction::SaveAs, &mut h.ws, &mut h.sim);
    h.click("Slew Project (*.lrs)");
    h.click("Legacy Logisim (*.circ)");
    h.click("Save");
    assert!(matches!(h.dialog(), Some(Dialog::ConfirmLegacy(_))));
    h.click("Cancel");
    assert!(!legacy.exists());
    assert_eq!(h.files.storage.path.as_ref(), Some(&native));
    h.files.request(FileAction::SaveAs, &mut h.ws, &mut h.sim);
    h.click("Slew Project (*.lrs)");
    h.click("Legacy Logisim (*.circ)");
    h.click("Save");
    h.click("Save");
    let first = fs::read(&legacy).unwrap();
    let xml = |bytes: &[u8]| ProjectFormat::Circ.parse(bytes).unwrap().document;
    let tag = xml(&first)
        .main_circuit()
        .circuit
        .agent_ids
        .circuit
        .unwrap();
    assert_eq!(
        h.ws.recent(),
        &[legacy.to_str().unwrap(), native.to_str().unwrap()]
    );
    h.files.request(FileAction::Save, &mut h.ws, &mut h.sim);
    assert_eq!(
        xml(&fs::read(&legacy).unwrap())
            .main_circuit()
            .circuit
            .agent_ids
            .circuit,
        Some(tag)
    );
    h.files.request(FileAction::SaveAs, &mut h.ws, &mut h.sim);
    assert!(matches!(
        h.dialog(),
        Some(Dialog::Picker(Picker {
            mode: Mode::Save(Format::Lrs),
            ..
        }))
    ));
}
