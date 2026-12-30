//! Verify actual serialized circuits and Wasm; no CPU emulator is used by the application.
mod cases;
mod games;
mod machine;
mod model;
use super::*;
use crate::assembler;
use machine::Machine;
use model::Model;
use std::path::Path;
type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

pub fn check(path: &Path) -> Result<()> {
    let input = Plugin::load(&std::fs::read(path.join("../plugins/input/input.wasm"))?)?;
    let display = Plugin::load(&std::fs::read(
        path.join("../plugins/display/display.wasm"),
    )?)?;
    let assets = path.join("assets");
    let mut boards = Vec::new();
    for (program, circuit) in [
        ("cpu-demo", None),
        ("snake", Some("game.lrs")),
        ("ping-pong", Some("ping-pong.lrs")),
    ] {
        let source = std::fs::read_to_string(assets.join(format!("{program}.asm")))?;
        let code = assembler::compile(&source)?;
        let image = std::fs::read_to_string(assets.join(format!("{program}.hex")))?;
        assert_eq!(assembler::hex(&code.words), image, "Stale {program} image");
        let project = if let Some(circuit) = circuit {
            let bytes = std::fs::read(path.join(circuit))?;
            let project = slew_file::parse_native(&bytes)?;
            assert!(
                slew_file::serialize_native(&project)? == bytes,
                "File roundtrip {circuit}"
            );
            let [library] = project.circuit_libraries.as_slice() else {
                panic!("Expected the shared G16 core in {circuit}")
            };
            assert_eq!(library.path, "library/g16-core.lrs");
            assert!(library.fallback.is_empty());
            let mut roms = project
                .main_circuit()
                .circuit
                .components
                .iter()
                .filter(|part| part.kind == Kind::Rom);
            let rom = roms.next().expect("Missing program ROM");
            assert!(roms.next().is_none());
            assert_eq!((rom.memory.address_bits, rom.bits), (16, 32));
            let image = slew_file::parse_hex(&image, 16, 32).unwrap();
            assert_eq!(rom.memory.contents, image, "Stale program ROM in {circuit}");
            project
        } else {
            generate(&input, &display, &code.words)?
        };
        boards.push((project, code));
    }
    // Both serialized boards must agree on the same portable dependencies.
    let mut plugins = slew_plugin::Registry::default();
    let sources = &boards[1].0.plugin_sources;
    assert_eq!(sources, &boards[2].0.plugin_sources);
    for source in sources {
        plugins.load(&std::fs::read(path.join(&source.path))?)?;
    }
    cases::trace(&input, &display, &plugins)?;
    cases::peripherals(&boards[0].0, &plugins)?;
    cases::replacement(&input, &display, &plugins)?;
    games::check(&boards[1..], &plugins)?;
    println!(
        "Stable: ISA traces, memory, branches, faults, reset, isolation, keyboard, framebuffer and program replacement passed"
    );
    println!("G16: assembly/hex/ROM consistency and portable file roundtrip passed");
    Ok(())
}
fn compare(m: &Machine, model: &Model) {
    assert_eq!(m.state("pc"), u32::from(model.pc), "pc");
    assert_eq!(m.state("halted"), u32::from(model.halted), "halted");
    assert_eq!(m.state("fault"), u32::from(model.fault), "fault");
    for i in 0..8 {
        assert_eq!(m.register(i), model.regs[i], "r{i} at pc {}", model.pc);
    }
    for a in 0..4096 {
        assert_eq!(
            m.word(a),
            *model.ram.get(&(a as u16)).unwrap_or(&0),
            "RAM {a:04x}"
        );
    }
    assert_eq!(m.io("debug"), u32::from(model.debug));
}
