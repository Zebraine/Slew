//! Reproducible circuit authoring and assembly tools; never linked into the desktop host.
mod assembler;
mod board;
mod builder;
mod cpu;
#[cfg(test)]
mod lumenos;
use std::path::Path;
fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<_> = std::env::args_os().skip(1).collect();
    match args.first().and_then(|s| s.to_str()) {
        Some("assemble") if args.len() == 3 => {
            let words = assembler::assemble(&std::fs::read_to_string(&args[1])?)?;
            std::fs::write(&args[2], assembler::hex(&words))?;
            println!("Assembled {} words", words.len());
        }
        Some("generate") if args.len() == 5 => {
            if logisim_file::ProjectFormat::from_extension(Path::new(&args[4]))
                != Some(logisim_file::ProjectFormat::Lrs)
            {
                return Err("Choose an .lrs output file".into());
            }
            let image = logisim_file::parse_hex(&std::fs::read_to_string(&args[1])?, 16, 32)
                .map_err(|e| format!("Invalid hex image: {e:?}"))?;
            let input = logisim_plugin::Plugin::load(&std::fs::read(&args[2])?)?;
            let display = logisim_plugin::Plugin::load(&std::fs::read(&args[3])?)?;
            let words: Vec<_> = (0..65536).map(|i| image.get(i)).collect();
            let project = board::generate(&input, &display, &words)?;
            let bytes = logisim_file::serialize_native(&project)?;
            let parsed = logisim_file::parse_native(&bytes)?;
            assert!(
                logisim_file::serialize_native(&parsed)? == bytes,
                "Roundtrip changes circuit"
            );
            std::fs::write(&args[4], bytes)?;
            println!("Generated {} circuit definitions", project.circuits.len());
        }
        Some("check") if args.len() == 2 => board::check(Path::new(&args[1]))?,
        _ => {
            return Err(concat!(
                "Usage: cpu-tool assemble program.asm program.hex | ",
                "generate program.hex input.wasm display.wasm game.lrs | ",
                "check examples/game"
            )
            .into());
        }
    }
    Ok(())
}
