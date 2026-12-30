//! End-to-end visual and audio acceptance against the shipped board and Wasm, without decoding guest state.
use slew_core::{
    Kind, Value,
    plugin::api::{
        Component, Shape,
        audio::{Command, CommandKind, Waveform},
        interaction::InputEvent,
        raster::Image,
    },
};
use slew_plugin::Registry;
use slew_sim::{PluginAudioEvent, ProjectSimulator};
use std::{collections::BTreeMap, fs, path::Path};

fn pixel(image: &Image, x: usize, y: usize) -> &[u8] {
    let offset = 4 * (y * image.width as usize + x);
    &image.pixels[offset..offset + 4]
}

// A 6×10 terminal cell has a 5×7 glyph. Compare ink against its own background
// so ANSI color changes and the cursor underline do not affect recognition.
fn glyph(image: &Image, col: usize, row: usize) -> u64 {
    let mut mask = 0;
    for y in 1..=7 {
        for x in 0..5 {
            let sample = pixel(image, 6 * col + x, 10 * row + y);
            mask = (mask << 1) | u64::from(sample != pixel(image, 6 * col + 5, 10 * row + y));
        }
    }
    mask
}

fn alphabet(plugins: &Registry, tty: &Component) -> BTreeMap<u64, char> {
    // Render a reference strip in an isolated terminal via its public MMIO contract.
    let mut vm = plugins.instantiate_stable(tty).unwrap();
    let mut bus = [1, 1, 1, 1, 3, 32, 32].map(|width| Value::known(width, 0).into());
    let mut state = vm.reset(&bus).unwrap().state;
    bus[2].value = 1;
    bus[3].value = 1;
    for ch in b' '..=b'~' {
        bus[5].value = u32::from(ch);
        for level in [0, 1] {
            bus[0].value = level;
            state = vm.transition(&bus, &state).unwrap().state;
        }
    }
    let strip = vm.raster(&state, None).unwrap().unwrap();
    (b' '..=b'~')
        .enumerate()
        .map(|(i, ch)| (glyph(&strip, i % 80, i / 80), char::from(ch)))
        .collect()
}

fn screen(image: &Image, letters: &BTreeMap<u64, char>) -> String {
    assert_eq!((image.width, image.height), (480, 250));
    let mut text = String::new();
    for row in 0..25 {
        for col in 0..80 {
            text.push(letters[&glyph(image, col, row)]);
        }
        text.push('\n');
    }
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn advance(sim: &mut ProjectSimulator, ticks: usize) {
    for _ in 0..ticks {
        assert!(sim.tick());
        sim.settle().unwrap();
    }
    assert!(sim.plugin_failures().is_empty());
    assert!(sim.diagnostics(&[]).is_empty());
}

#[test]
#[ignore = "full firmware and 320,000-cycle boot chime, run in release mode"]
fn lumenos_terminal_sunset_and_tone() {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples");
    let project = slew_file::parse_native(&fs::read(dir.join("lumen_soc.lrs")).unwrap()).unwrap();
    let firmware = |name| {
        let text = fs::read_to_string(dir.join("assets").join(name)).unwrap();
        slew_file::parse_hex(&text, 16, 32).unwrap()
    };
    let image = firmware("lumenos.hex");
    let diagnostic = firmware("bringup.hex");
    let mut bringup = project.clone();
    let mut roms = 0;
    for part in &mut bringup.main_circuit_mut().circuit.components {
        if part.kind == Kind::Rom {
            assert_eq!(part.memory.contents, image);
            part.memory.contents = diagnostic.clone();
            roms += 1;
        }
    }
    assert_eq!(roms, 2);
    let mut plugins = Registry::default();
    plugins
        .load(&fs::read(dir.join(&project.plugin_sources[0].path)).unwrap())
        .unwrap();
    let device = |name: &str| {
        project
            .main_circuit()
            .circuit
            .components
            .iter()
            .find(|p| p.plugin.as_ref().is_some_and(|c| c.tool.id == name))
            .unwrap()
    };
    let tty = device("ansi_tty");
    let letters = alphabet(&plugins, tty.plugin.as_ref().unwrap());
    let mut sim = ProjectSimulator::default();
    sim.set_plugins(plugins.clone());
    sim.synchronize(&bringup, bringup.main);
    sim.settle().unwrap();
    advance(&mut sim, 40_000);
    let components = &project.main_circuit().circuit.components;
    let display = components
        .iter()
        .find(|c| c.kind == Kind::HexDisplay)
        .unwrap();
    let bar = components.iter().find(|c| c.kind == Kind::LedBar).unwrap();
    let stop = components
        .iter()
        .find(|c| c.kind == Kind::Breakpoint)
        .unwrap();
    assert_eq!(display.io.hex_digits, 8);
    assert!(!display.io.hex_show_dp);
    let panel = |sim: &ProjectSimulator, word, leds, halted| {
        let view = sim.view(&[]).unwrap();
        let read = |id| view.port_value(id, 0).unwrap().number().unwrap();
        let probe = |name| read(components.iter().find(|p| p.label == name).unwrap().id);
        assert_eq!(probe("HEX"), word);
        assert_eq!(probe("LED"), leds);
        assert_eq!(read(display.id), word);
        assert_eq!(read(bar.id), leds);
        let digits = view.hex_indicators(display.id).unwrap();
        assert_eq!(digits.len(), 8);
        assert!(digits.iter().all(|digit| !digit[7]));
        assert_eq!(
            view.led_bar_lights(bar.id).unwrap(),
            (0..8)
                .rev()
                .map(|i| leds & (1 << i) != 0)
                .collect::<Vec<_>>()
        );
        assert_eq!(read(stop.id), u32::from(halted));
        assert_eq!(view.is_breakpoint_active(stop.id), halted);
        assert_eq!(probe("Running"), u32::from(!halted));
        probe("PC address")
    };
    let check_hit = |sim: &mut ProjectSimulator| {
        let hits = sim.take_breakpoint_hits();
        assert_eq!(hits.len(), 1);
        let hit = &hits[0];
        assert_eq!(hit.component, stop.id);
        assert_eq!(hit.label, "HALT");
        assert_eq!(hit.message, "LumenOS halted");
        assert_eq!(hit.hit_count, 1);
    };
    panel(&sim, 0x4c554d31, 0xff, true);
    check_hit(&mut sim);
    let mut sim = ProjectSimulator::default();
    sim.set_plugins(plugins);
    sim.synchronize(&project, project.main);
    sim.settle().unwrap();
    let terminal = |sim: &ProjectSimulator| {
        screen(
            sim.view(&[]).unwrap().plugin_raster(tty.id).unwrap(),
            &letters,
        )
    };
    advance(&mut sim, 12_000);
    panel(&sim, 0x4c4f5331, 0x7f, false);
    assert!(sim.take_breakpoint_hits().is_empty());
    let note = |seq, freq_hz, duration_ms, waveform| PluginAudioEvent {
        path: vec![],
        component: device("ext_buzzer").id,
        command: Command {
            seq,
            kind: CommandKind::Play {
                freq_hz,
                duration_ms,
                waveform,
            },
        },
    };
    assert_eq!(
        sim.drain_audio(),
        [
            note(1, 523, 85, Waveform::Sine),
            note(2, 659, 85, Waveform::Sine),
            note(3, 784, 150, Waveform::Sine),
        ]
    );
    assert!(sim.drain_audio().is_empty());
    let greeting = terminal(&sim);
    assert!(greeting.contains("Welcome to LumenOS 1.0"), "{greeting}");
    let type_text = |sim: &mut ProjectSimulator, text: &str| {
        let input = InputEvent::Text { text: text.into() };
        assert!(sim.plugin_action(
            &[],
            device("ext_keyboard").id,
            "input".into(),
            input.argument()
        ));
        sim.settle().unwrap();
    };
    type_text(
        &mut sim,
        "lumen\nuname\necho \"hello v070\" > /note.txt; grep v070 /note.txt; wc /note.txt\n",
    );
    advance(&mut sim, 30_000);
    let shell = terminal(&sim);
    assert!(shell.contains("uname LumenOS"), "{shell}");
    assert!(shell.contains("1:hello v070 1 2 11 /note.txt"), "{shell}");
    type_text(&mut sim, "py /demo/art.py\npy /demo/fib.py\nhalt\n");
    advance(&mut sim, 160_000);
    let halted_pc = panel(&sim, 0x48414c54, 0xff, true);
    check_hit(&mut sim);
    assert_eq!(sim.drain_audio(), [note(4, 880, 120, Waveform::Square)]);
    let output = terminal(&sim);
    assert!(output.contains("0 1 1 2 3 5 8 13 21 34"), "{output}");
    assert!(output.contains("System halted."), "{output}");
    let image = sim
        .view(&[])
        .unwrap()
        .plugin_raster(device("pixel_array").id)
        .unwrap();
    assert_eq!((image.width, image.height), (160, 120));
    // First sky band, sun, reflection and dark water in /demo/art.py (RGB332).
    assert_eq!(pixel(image, 0, 0), [0, 36, 255, 255]);
    assert_eq!(pixel(image, 80, 76), [255, 255, 0, 255]);
    assert_eq!(pixel(image, 80, 83), [255, 145, 0, 255]);
    assert_eq!(pixel(image, 0, 119), [0, 0, 85, 255]);

    // HALT stops instruction commits. The board clock keeps draining the boot
    // melody, then the queued LumenPy square wave must become the active tone.
    advance(&mut sim, 500_000);
    assert_eq!(panel(&sim, 0x48414c54, 0xff, true), halted_pc);
    assert!(sim.take_breakpoint_hits().is_empty());
    assert_eq!(terminal(&sim), output);
    assert!(sim.drain_audio().is_empty());
    let graphics = sim
        .view(&[])
        .unwrap()
        .plugin_graphics(device("ext_buzzer").id)
        .unwrap();
    for label in ["SQUARE", "880 Hz · 120 ms"] {
        assert!(
            graphics
                .iter()
                .any(|shape| matches!(shape, Shape::Text {text, ..} if text == label)),
            "{graphics:?}"
        );
    }
}
