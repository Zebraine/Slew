//! Run from the workspace root. Fixture generation and comparison use no file writes.
use slew_core::{Component, Kind, Pla, PlaInput, Point, Project};
use slew_file::{native::study, parse_native};
use std::{env, fs::File, io::Read};

fn memory_board() -> Project {
    let mut p = Project::default();
    let mut rom = Component::new(Kind::Rom, Point::ZERO);
    rom.bits = 32;
    rom.memory.address_bits = 14;
    for i in 0..8192u32 {
        rom.memory
            .contents
            .fill(i, i + 1, (i + 1).wrapping_mul(2654435761));
    }
    let mut pla = Component::new(Kind::PlaRom, Point::new(300, 200));
    pla.pla = Pla::new(32, 32, 32);
    for r in 0..32 {
        for c in 0..32 {
            pla.pla.set_input(
                r,
                c,
                [PlaInput::Disconnected, PlaInput::Direct, PlaInput::Inverted]
                    [(usize::from(r) + usize::from(c)) % 3],
            );
            pla.pla.set_output(r, c, (r + c) % 3 == 0);
        }
    }
    let circuit = &mut p.main_circuit_mut().circuit;
    circuit.agent_ids.circuit = Some(1);
    let rom = circuit.add_component(rom);
    let pla = circuit.add_component(pla);
    circuit.agent_ids.items.extend([(rom, 2), (pla, 3)]);
    p
}
fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut args = env::args().skip(1);
    let runs = args
        .next()
        .ok_or("usage: lrs-codec-study RUNS FILE.lrs|large-rom-pla ...")?
        .parse()?;
    for sample in args {
        let p = if sample == "large-rom-pla" {
            memory_board()
        } else {
            if !slew_file::is_project_path(std::path::Path::new(&sample)) {
                return Err("Expected a .lrs study sample.".into());
            }
            let mut bytes = Vec::new();
            File::open(&sample)?
                .take(slew_file::MAX_BYTES as u64 + 1)
                .read_to_end(&mut bytes)?;
            if bytes.len() > slew_file::MAX_BYTES {
                return Err("Study sample exceeds 8 MiB".into());
            }
            parse_native(&bytes)?
        };
        println!(
            "{}",
            serde_json::json!({"sample":sample,"runs":runs,"formats":study::report(&p,runs)?})
        );
    }
    Ok(())
}
