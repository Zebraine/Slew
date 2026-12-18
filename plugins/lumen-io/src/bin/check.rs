//! Exercise the shipped module through the Event and Stable circuit schedulers.
#![forbid(unsafe_code)]

use logisim_core::{Circuit, Component as Part, Id, Kind, Point, Project};
use logisim_plugin::{Plugin, Registry};
use logisim_plugin_api::{
    Component, Shape, Signal,
    audio::{Command, CommandKind, Waveform},
    interaction::{InputEvent, Key, SpecialKey},
    raster::Image,
};
use logisim_sim::{ProjectSimulator, Simulator};
use std::sync::Arc;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let path = std::env::args_os().nth(1).ok_or("Expected lumen-io.wasm")?;
    let plugin = Plugin::load(&std::fs::read(path)?)?;
    let [binding] = plugin.wall_clock().clocks.as_slice() else {
        panic!("Expected one clock binding")
    };
    assert_eq!(binding.tool, "rtc_clock");
    assert_eq!(binding.action, "sync_wall_clock");
    let library = plugin.library();
    assert_eq!(library.manifest.id, "org.logisim-rs.lumen-io");
    assert_eq!(library.manifest.tools.len(), 5);
    let [keyboard] = library.interaction.keyboards.as_slice() else {
        panic!("Expected one keyboard")
    };
    assert_eq!(keyboard.tool, "ext_keyboard");
    assert_eq!(keyboard.action, "input");
    assert!(keyboard.text && keyboard.keys.is_empty());
    let mut registry = Registry::default();
    registry.insert(plugin)?;
    for c in library.manifest.components() {
        assert_ne!(
            library.presentation.text("zh-CN", &c.tool.name),
            c.tool.name
        );
        if c.tool.id == "rtc_clock" {
            clock_hierarchy(&registry, &c);
        }
        let mut vm = registry
            .instantiate_stable(&c)?
            .ok_or("Missing Stable contract")?;
        assert!(vm.uses_linear_memory());
        let mut inputs: Vec<_> = c
            .tool
            .ports
            .iter()
            .map(|p| Signal {
                width: p.width,
                value: 0,
                unknown: 0,
                error: 0,
            })
            .collect();
        let reset = vm.reset(&inputs)?;
        inputs[0].value = 1;
        let idle = vm.transition(&inputs, &reset.state)?;
        assert!(idle.fixed_point && !idle.outputs_changed);
        assert_eq!(vm.transition(&inputs, &idle.state)?.state, idle.state);
        if let Some(blank) = vm.raster(&reset.state, None)? {
            assert!(Arc::ptr_eq(
                &blank,
                &vm.raster(&idle.state, Some(&blank))?.unwrap()
            ));
        }
        for stable in [false, true] {
            let mut rig = Rig::new(&registry, &c, stable);
            assert_eq!(rig.sim.has_wall_clock_plugins(), c.tool.id == "rtc_clock");
            match c.tool.id.as_str() {
                "ansi_tty" => terminal(&mut rig),
                "pixel_array" => pixel(&mut rig),
                "ext_keyboard" => keyboard_fifo(&mut rig),
                "rtc_clock" => clock(&mut rig),
                "ext_buzzer" => buzzer(&mut rig),
                _ => panic!("Unexpected tool"),
            }
        }
        println!(
            "{} passed Event and Stable ({} state bytes at reset)",
            c.tool.id,
            reset.state.len()
        );
    }
    Ok(())
}

struct Rig {
    sim: Simulator,
    circuit: Circuit,
    part: Id,
    pins: Vec<Id>,
    stable: bool,
}
impl Rig {
    fn new(registry: &Registry, c: &Component, stable: bool) -> Self {
        let mut circuit = Circuit::default();
        let part = circuit.add_component(Part::from_plugin(c.clone(), Point::new(100, 0)));
        let mut pins = vec![];
        for port in c.tool.ports.iter().filter(|p| !p.output) {
            let at = Point::new(40, port.at[1]);
            let mut pin = Part::new(Kind::Pin, at);
            pin.bits = port.width;
            pins.push(circuit.add_component(pin));
            circuit.add_wire(at, Point::new(100, at.y));
        }
        let mut sim = Simulator::default();
        sim.set_plugins(registry.clone());
        sim.synchronize(&circuit);
        let mut rig = Self {
            sim,
            circuit,
            part,
            pins,
            stable,
        };
        rig.settle();
        rig
    }
    fn settle(&mut self) {
        if self.stable {
            self.sim.settle_compiled().expect("Stable convergence");
        } else {
            self.sim.advance(4096);
        }
        assert_eq!(self.sim.plugin_errors().next(), None);
    }
    fn level(&mut self, port: usize, value: u32) {
        self.sim.set_input(self.pins[port], value);
        self.settle();
    }
    fn bus(&mut self, values: &[u32]) -> u32 {
        assert_eq!(values.len(), self.pins.len() - 2);
        for (&pin, &value) in self.pins[2..].iter().zip(values) {
            self.sim.set_input(pin, value);
        }
        self.level(0, 0);
        self.output(0)
    }
    fn edge(&mut self) {
        self.level(0, 1);
    }
    fn tick(&mut self, values: &[u32]) {
        self.bus(values);
        self.edge();
    }
    fn reset(&mut self) {
        self.level(1, 1);
        self.level(1, 0);
    }
    fn output(&self, offset: usize) -> u32 {
        self.sim
            .port_value(self.part, self.pins.len() + offset)
            .unwrap()
            .number()
            .expect("Known drive")
    }
    fn action(&mut self, id: &str, arg: &str) {
        self.sim.plugin_action(self.part, id.into(), arg.into());
        self.settle();
    }
    fn edit(&mut self, key: &str, value: &str) {
        let device = self
            .circuit
            .components
            .iter_mut()
            .find(|p| p.id == self.part)
            .unwrap();
        device
            .plugin
            .as_mut()
            .unwrap()
            .properties
            .insert(key.into(), value.into());
        self.sim.synchronize(&self.circuit);
        self.settle();
    }
    fn label(&self, expected: &str) {
        let graphics = self.sim.plugin_graphics(self.part).unwrap();
        assert!(
            graphics
                .iter()
                .any(|shape| matches!(shape,Shape::Text{text,..} if text==expected)),
            "Missing {expected:?} in {graphics:?}"
        );
    }
    fn image(&self) -> Arc<Image> {
        self.sim.plugin_raster(self.part).unwrap().clone()
    }
    fn pixel(&self, x: usize, y: usize) -> [u8; 4] {
        let img = self.image();
        let index = (y * img.width as usize + x) * 4;
        img.pixels[index..index + 4].try_into().unwrap()
    }
    fn write(&mut self, addr: u32, data: u32) {
        self.tick(&[1, 1, addr, data]);
        assert_eq!(self.output(0), 0);
    }
    fn tx(&mut self, bytes: &[u8]) {
        for &b in bytes {
            self.write(0, b as u32);
        }
    }
}

fn terminal(r: &mut Rig) {
    let blank = r.image();
    assert_eq!((blank.width, blank.height), (480, 250));
    assert_eq!(r.bus(&[1, 0, 1, 0]), 1);
    assert_eq!(r.bus(&[0, 0, 1, 0]), 0);
    r.edge();
    assert!(Arc::ptr_eq(&blank, &r.image()));
    r.tx(b"\x1b[?25l\x1b[2;3H\x1b[1;31;44mA");
    let blue = [0, 0, 170, 255];
    let red = [255, 85, 85, 255];
    assert_eq!(r.pixel(12, 11), blue);
    assert_eq!(r.pixel(13, 11), red);
    assert_eq!(r.pixel(12, 14), red);
    r.tx(b"\x1b[2J");
    assert!(
        r.image()
            .pixels
            .as_chunks::<4>()
            .0
            .iter()
            .all(|p| *p == blue)
    );
    r.tx(b"\x1b[49m\x1b[K");
    assert_eq!(r.pixel(17, 10), blue);
    assert_eq!(r.pixel(18, 10), [0, 0, 0, 255]);
    r.tx(b"\x1b[25;80HA");
    assert_eq!(r.pixel(475, 241), red);
    r.tx(b"A");
    assert_eq!(r.pixel(475, 231), red);
    assert_eq!(r.pixel(1, 241), red);
    r.action("clear", "");
    assert_eq!(r.pixel(1, 241), [0, 0, 0, 255]);
    r.write(4, 3);
    r.tx(b"A");
    assert_eq!(r.pixel(1, 1), [170, 170, 170, 255]);
    r.reset();
    assert_eq!(r.image().pixels, blank.pixels);
}

fn pixel(r: &mut Rig) {
    let ctrl = |r: &mut Rig, off, data| r.tick(&[1, 0, 1, 15, off, data]);
    assert_eq!(r.bus(&[1, 0, 0, 0, 0x20000400, 0]), 160);
    assert_eq!(r.bus(&[1, 0, 0, 0, 4, 0]), 120);
    let image = r.image();
    assert_eq!((image.width, image.height), (160, 120));
    assert_eq!(image.bounds, [[60, 24], [380, 264]]);
    ctrl(r, 12, 0xff);
    ctrl(r, 8, 10);
    assert_eq!(r.pixel(159, 119), [255; 4]);
    // Exercise the largest opaque state and decimal JSON byte widths under Event fuel.
    for word in 0..128 {
        r.tick(&[0, 1, 1, 15, 0x3003_fffc - 4 * word, u32::MAX]);
    }
    assert_eq!(r.bus(&[0, 1, 0, 0, 0x3003_ffff, 0]), u32::MAX);
    ctrl(r, 12, 0x69);
    ctrl(r, 16, (119 << 16) | 158);
    ctrl(r, 20, 0xffff_ffff);
    ctrl(r, 8, 13);
    assert_eq!(r.bus(&[1, 0, 0, 0, 24, 0]), 0x10001);
    assert_eq!(r.pixel(157, 119), [255; 4]);
    assert_eq!(r.pixel(159, 119), [109, 72, 85, 255]);
    r.tick(&[0, 1, 1, 5, 0x3000_0001, 0x11223344]);
    r.tick(&[0, 1, 1, 0, 0, 0]);
    assert_eq!(r.bus(&[0, 1, 0, 0, 0, 0]), 0xff22ff44);
    r.edit("scale", "1x");
    assert_eq!(r.image().bounds, [[140, 84], [300, 204]]);
    assert_eq!(r.bus(&[0, 1, 0, 0, 0, 0]), 0xff22ff44);
    ctrl(r, 8, 0);
    assert_eq!(r.pixel(1, 0), [0, 0, 0, 255]);
    assert_eq!(r.bus(&[0, 1, 0, 0, 0, 0]), 0xff22ff44);
    r.reset();
    assert_eq!(r.bus(&[0, 1, 0, 0, 0, 0]), 0);
    assert_eq!(r.bus(&[1, 0, 0, 0, 24, 0]), 1);
    assert_eq!(r.bus(&[0, 1, 0, 0, 0x3_fffc, 0]), u32::MAX);
    r.tick(&[0, 1, 1, 10, 0x3_fffc, 0x12345678]);
    assert_eq!(r.bus(&[0, 1, 0, 0, 0x3_fffc, 0]), 0x12ff56ff);
}

fn keyboard_fifo(r: &mut Rig) {
    for e in [
        InputEvent::Text {
            text: "L\r\n\t\u{7f}é".into(),
        },
        InputEvent::Special {
            key: SpecialKey::ArrowUp,
        },
        InputEvent::Ctrl { key: Key::C },
        InputEvent::Key {
            key: Key::Z,
            pressed: true,
        },
        InputEvent::ReleaseAll {},
    ] {
        r.action("input", &e.argument());
    }
    r.action("keys_hex", "6f 0A");
    assert_eq!(r.bus(&[0, 0]), 0);
    assert_eq!(r.output(1), 1);
    assert_eq!(r.bus(&[1, 1]), 0x801);
    for b in [b'L', 10, 9, 8, 0x80, 3, b'o', 10] {
        assert_eq!(r.bus(&[1, 0]), b as u32);
        r.edge();
    }
    assert_eq!(r.output(1), 0);
    r.action("keys_hex", &"41".repeat(256));
    r.action("keys_hex", "42");
    assert_eq!(r.bus(&[1, 1]), 0xff01);
    assert_eq!(r.bus(&[1, 0]), 65);
    r.edge();
    assert_eq!(r.bus(&[1, 1]), 0xfe01);
    r.action("clear", "");
    assert_eq!(r.output(1), 0);
    r.action("keys_hex", "01");
    r.reset();
    assert_eq!(r.output(1), 0);
}

fn clock_hierarchy(registry: &Registry, clock: &Component) {
    let mut project = Project::default();
    let child = project.add("Timers".into()).unwrap();
    let empty = project.add("Empty".into()).unwrap();
    let rtc = project
        .circuit_mut(child)
        .unwrap()
        .circuit
        .add_component(Part::from_plugin(clock.clone(), Point::new(100, 100)));
    let paths = [100, 500].map(|x| {
        let instance = project.instance(child, Point::new(x, 100)).unwrap();
        [project.main_circuit_mut().circuit.add_component(instance)]
    });
    let mut sim = ProjectSimulator::default();
    sim.set_plugins(registry.clone());
    sim.synchronize(&project, project.main);
    assert!(sim.has_wall_clock_plugins());
    assert!(sim.sync_wall_clock(1));
    sim.settle_compiled().unwrap();
    assert!(!sim.sync_wall_clock(1));
    sim.synchronize(&project, empty);
    assert!(!sim.has_wall_clock_plugins());
    assert!(!sim.sync_wall_clock(2));
    sim.synchronize(&project, project.main);
    for path in paths {
        assert!(
            sim.view(&path)
                .unwrap()
                .plugin_graphics(rtc)
                .unwrap()
                .iter()
                .any(|s| matches!(s, Shape::Text {text, ..} if text == "1970-01-01 00:00:01"))
        );
    }
    sim.set_headless(true);
    assert!(sim.sync_wall_clock(3));
    sim.settle_compiled().unwrap();
    assert!(!sim.sync_wall_clock(3));
}

fn clock(r: &mut Rig) {
    assert_eq!(r.bus(&[1, 1]), 1767225600);
    r.label("2026-01-01 00:00:00");
    for _ in 0..999 {
        r.tick(&[0, 0]);
    }
    assert_eq!(r.bus(&[1, 0]), 0);
    r.tick(&[0, 0]);
    assert_eq!(r.bus(&[1, 0]), 1);
    assert_eq!(r.bus(&[1, 1]), 1767225600);
    assert!(r.sim.sync_wall_clock(1_700_000_000));
    r.label("2023-11-14 22:13:20");
    r.settle();
    assert_eq!(r.output(0), 1_700_000_000);
    assert!(!r.sim.sync_wall_clock(1_700_000_000));
    assert!(r.sim.sync_wall_clock(1_700_000_001));
    r.settle();
    r.label("2023-11-14 22:13:21");
    assert_eq!(r.output(0), 1_700_000_001);
    r.edit("base_epoch", "4294967295");
    assert_eq!(r.bus(&[1, 0]), 1);
    assert_eq!(r.bus(&[1, 1]), u32::MAX);
    r.label("2106-02-07 06:28:15");
    assert!(r.sim.sync_wall_clock(1 << 32));
    r.settle();
    assert_eq!(r.output(0), 0);
    r.label("2106-02-07 06:28:16");
    r.action("set_epoch", "0");
    assert_eq!(r.output(0), 0);
    r.label("1970-01-01 00:00:00");
    assert!(r.sim.sync_wall_clock(42));
    r.settle();
    r.reset();
    assert_eq!(r.bus(&[1, 0]), 0);
    assert_eq!(r.bus(&[1, 1]), u32::MAX);
}

fn buzzer(r: &mut Rig) {
    let play = |seq, freq_hz, duration_ms, waveform| Command {
        seq,
        kind: CommandKind::Play {
            freq_hz,
            duration_ms,
            waveform,
        },
    };
    let stop = |seq| Command {
        seq,
        kind: CommandKind::Stop,
    };
    let drain = |r: &mut Rig| {
        r.sim
            .drain_audio()
            .into_iter()
            .map(|e| {
                assert!(e.path.is_empty());
                assert_eq!(e.component, r.part);
                e.command
            })
            .collect::<Vec<_>>()
    };
    r.write(0, 1);
    r.write(1, u32::MAX);
    r.write(2, 5);
    r.label("20 Hz · 10000 ms");
    r.label("TRIANGLE");
    assert_eq!(drain(r), [play(1, 20, 10000, Waveform::Triangle)]);
    assert!(drain(r).is_empty());
    for _ in 0..256 {
        r.write(2, 1);
    }
    assert_eq!(r.bus(&[1, 0, 3, 0]), 0xff01);
    assert_eq!(
        drain(r),
        (2..=256)
            .map(|seq| play(seq, 20, 10000, Waveform::Square))
            .collect::<Vec<_>>()
    );
    r.write(0, u32::MAX);
    r.write(1, 0);
    r.write(2, 11);
    r.label("20000 Hz · 1 ms");
    r.label("SINE");
    assert_eq!(r.bus(&[1, 0, 3, 0]), 1);
    r.write(2, 13);
    assert_eq!(
        drain(r),
        [
            stop(257),
            play(258, 20000, 1, Waveform::Sine),
            play(259, 20000, 1, Waveform::Noise),
        ]
    );
    assert_eq!(r.bus(&[1, 0, 3, 0]), 0x101);
    for _ in 0..998 {
        r.tick(&[0, 0, 0, 0]);
    }
    assert_eq!(r.bus(&[1, 0, 3, 0]), 0x101);
    r.edge();
    assert_eq!(r.output(0), 1);
    r.label("NOISE");
    for _ in 0..999 {
        r.tick(&[0, 0, 0, 0]);
    }
    assert_eq!(r.bus(&[1, 0, 3, 0]), 1);
    r.edge();
    assert_eq!(r.output(0), 0);
    r.label("IDLE");
    r.label("3");
    assert!(
        drain(r).is_empty(),
        "starting a queued note must not replay it"
    );
    r.reset();
    r.label("0");
    r.write(2, 1);
    assert_eq!(drain(r), [play(260, 0, 1, Waveform::Square)]);
    r.sim.set_headless(true);
    r.write(2, 2);
    assert!(drain(r).is_empty());
    r.sim.set_headless(false);
    r.write(2, 1);
    assert_eq!(drain(r), [play(262, 0, 1, Waveform::Square)]);
    for _ in 0..257 {
        r.write(2, 2);
    }
    assert_eq!(drain(r), (264..=519).map(stop).collect::<Vec<_>>());
    r.write(2, 2);
    r.sim.reset();
    r.settle();
    assert!(drain(r).is_empty());
    r.write(2, 2);
    assert_eq!(drain(r), [stop(1)]);
}
