//! A narrow reader for the host's compact serde_json requests. Only fixtures
//! use this code. Responses and metadata use the real ABI serializers.
use super::{Behavior, Fixture};
use slew_plugin_api::*;
use std::fmt::Write;

// [0, MAX_MESSAGE) belongs to the request. Scratch state is rebuilt on
// every call, including after a checkpoint restore or failed action.
const STATE: usize = MAX_MESSAGE;
const DATA: usize = STATE + 128;

#[derive(Default)]
struct Module {
    data: Vec<u8>,
    functions: String,
}

impl Module {
    fn store(&mut self, bytes: &[u8]) -> usize {
        let offset = DATA + self.data.len();
        self.data.extend_from_slice(bytes);
        offset
    }

    fn packed(&mut self, bytes: &[u8]) -> u64 {
        (bytes.len() as u64) << 32 | self.store(bytes) as u64
    }

    fn json(&mut self, value: &impl serde::Serialize) -> u64 {
        self.packed(&serde_json::to_vec(value).unwrap())
    }

    fn extension(&mut self, name: &str, metadata: &impl serde::Serialize) {
        let packed = self.json(metadata);
        writeln!(
            self.functions,
            r#"
            (func (export "slew_{name}_version") (result i32) i32.const 1)
            (func (export "slew_{name}") (result i64) i64.const {packed})"#
        )
        .unwrap();
    }

    fn find(&mut self, start: &str, needle: &str) -> String {
        let addr = self.store(needle.as_bytes());
        format!(
            "(call $find {start} (i32.const {addr}) (i32.const {}))",
            needle.len()
        )
    }

    fn contains(&mut self, needle: &str) -> String {
        self.find("(i32.const 0)", needle)
    }

    // Reserve fixed-width decimal slots. JSON permits spaces before numbers.
    // The optional text slot displays the same number inside a string.
    fn reply(&mut self, response: Response, values: &[String]) -> String {
        let json = serde_json::to_string(&response).unwrap();
        let offset = DATA + self.data.len();
        let packed = self.packed(json.as_bytes());
        let mut body = String::new();
        const STATE_PREFIX: &str = r#""state":["#;
        if let Some(start) = json.find(STATE_PREFIX)
            && json[start + STATE_PREFIX.len()..].starts_with("255")
        {
            writeln!(
                body,
                "(call $save (i32.const {}))",
                offset + start + STATE_PREFIX.len()
            )
            .unwrap();
        }
        let mut slots = json.match_indices("4294967295");
        for expr in values {
            let slot = offset + slots.next().unwrap().0;
            writeln!(body, "(call $put (i32.const {slot}) (i32.const 10) {expr})").unwrap();
        }
        assert!(values.is_empty() || slots.next().is_none());
        format!("{body} (return (i64.const {packed}))")
    }

    fn tool(&mut self, tool: &Tool, behavior: &Behavior) -> String {
        let mut outputs: Vec<_> = tool
            .ports
            .iter()
            .map(|p| Signal {
                width: p.width,
                value: 0,
                unknown: 0,
                error: 0,
            })
            .collect();
        let mut graphics = Vec::new();
        let mut values = Vec::new();
        let mut drive = |port: usize, expr: &str| {
            outputs[port].value = u32::MAX;
            values.push(expr.to_owned());
        };
        let (size, action) = match behavior {
            Behavior::Passive => (0, String::new()),
            Behavior::Constant { value, .. } => {
                outputs[0].value = *value;
                (0, String::new())
            }
            Behavior::Keyboard => {
                drive(3, "(i32.load8_u (global.get $state))");
                drive(
                    4,
                    "(i32.ne (i32.load8_u offset=1 (global.get $state)) (i32.const 0))",
                );
                drive(8, "(i32.load8_u offset=1 (global.get $state))");
                graphics.push(Shape::Text {
                    at: [10, 10],
                    text: u32::MAX.to_string(),
                    size: 12,
                    color: [0, 0, 0, 255],
                });
                values.push(values[0].clone());
                (2, self.keys())
            }
            Behavior::Registers => {
                for index in 0..2 {
                    drive(
                        index,
                        &format!(
                            "(i32.load (call $register (call $input (i32.const {}))))",
                            6 + index
                        ),
                    );
                }
                let error = self.json(&Response::Error("Expected register 1–31".into()));
                (
                    128,
                    format!(
                        r#"
                    (call $parse (local.get $arg) (i32.const 10))
                    local.set $index local.set $p
                    (if (i32.ge_u (i32.sub (local.get $index) (i32.const 1)) (i32.const 31))
                        (then (return (i64.const {error}))))
                    (call $parse (i32.add (local.get $p) (i32.const 1)) (i32.const 16))
                    local.set $word drop
                    (i32.store (call $register (local.get $index)) (local.get $word))"#
                    ),
                )
            }
            Behavior::Text => {
                drive(
                    2,
                    "(select (i32.load8_u (global.get $state)) (i32.const 0) (i32.and (call $input (i32.const 0)) (i32.eqz (call $input (i32.const 1)))))",
                );
                drive(3, "(i32.load8_u offset=1 (global.get $state))");
                (2, self.text())
            }
        };
        let inputs: Vec<_> = tool
            .ports
            .iter()
            .enumerate()
            .filter(|(_, p)| !p.output)
            .map(|(i, _)| i as u8)
            .collect();
        let contract = match behavior {
            Behavior::Constant {
                contract: Some(response),
                ..
            } => response.clone(),
            _ => Response::StableContract(StableContract {
                outputs: tool
                    .ports
                    .iter()
                    .enumerate()
                    .filter(|(_, p)| p.output)
                    .map(|(i, _)| OutputDependency {
                        port: i as u8,
                        inputs: inputs.clone(),
                    })
                    .collect(),
                no_graphics: false,
                graphics_inputs: vec![],
                state_inputs: match behavior {
                    Behavior::Registers => Some(vec![2, 3, 4, 5]),
                    _ => (size != 0).then(Vec::new),
                },
            }),
        };
        let contract = self.json(&contract);
        let state = vec![255; size];
        let update = self.reply(
            Response::Update(Update {
                outputs: outputs.clone(),
                graphics: graphics.clone(),
                state: state.clone(),
            }),
            &values,
        );
        let output = self.reply(
            Response::StableOutputs(StableOutputs { outputs, graphics }),
            &values,
        );
        let sample = self.reply(
            Response::StableTransition(StateTransition::conservative(state)),
            &[],
        );
        let level_write = if matches!(behavior, Behavior::Registers) {
            let high = self.contains(r#""trigger":"high""#);
            let low = self.contains(r#""trigger":"low""#);
            format!(
                r#"
                (local.set $index (call $input (i32.const 3)))
                (if (i32.and (call $input (i32.const 4)) (i32.ne (local.get $index) (i32.const 0)))
                    (then
                        (if (select {high} {low} (call $input (i32.const 5)))
                            (then (i32.store (call $register (local.get $index)) (call $input (i32.const 2)))))))"#
            )
        } else {
            String::new()
        };
        let config = self.contains(r#""type":"stable_contract""#);
        let transition = self.contains(r#""type":"stable_transition""#);
        let evaluate = self.contains(r#""type":"evaluate""#);
        let reset = self.contains(r#""type":"reset""#);
        let arg = self.contains(r#""argument":""#);
        let state_start = self.contains(r#""state":["#);
        format!(
            r#"
            (if {config} (then (return (i64.const {contract}))))
            (global.set $size (i32.const {size}))
            (memory.fill (global.get $state) (i32.const 0) (global.get $size))
            (if (i32.eqz {reset}) (then (call $restore {state_start})))
            (if {transition} (then {level_write} {sample}))
            (if {evaluate} (then
                (local.set $arg {arg})
                (if (local.get $arg) (then {action}))
                {update}))
            {output}"#
        )
    }

    fn keys(&mut self) -> String {
        let mut keys = String::new();
        for (index, key) in [
            "ArrowUp",
            "ArrowDown",
            "ArrowLeft",
            "ArrowRight",
            "Space",
            "Enter",
            "A",
            "B",
        ]
        .iter()
        .enumerate()
        {
            let found = self.find("(local.get $arg)", &format!(r#"\"{key}\""#));
            writeln!(
                keys,
                "(if {found} (then (local.set $mask (i32.const {}))))",
                1 << index
            )
            .unwrap();
        }
        let release = self.find("(local.get $arg)", "release_all");
        let pressed = self.find("(local.get $arg)", "true");
        format!(
            r#"
            {keys}
            (if {release} (then (i32.store16 (global.get $state) (i32.const 0)))
            (else
                (local.set $word (i32.load8_u (global.get $state)))
                (local.set $p (select
                    (i32.or (local.get $word) (local.get $mask))
                    (i32.and (local.get $word) (i32.xor (local.get $mask) (i32.const -1)))
                    {pressed}))
                (if (i32.ne (local.get $p) (local.get $word)) (then
                    (i32.store8 (global.get $state) (local.get $p))
                    (local.set $index (i32.load8_u offset=1 (global.get $state)))
                    (if (i32.lt_u (local.get $index) (i32.const 64)) (then
                        (i32.store8 offset=1 (global.get $state) (i32.add (local.get $index) (i32.const 1)))))))))"#
        )
    }

    fn text(&mut self) -> String {
        let arg = "(local.get $arg)";
        let clear = self.contains(r#""id":"clear""#);
        let hex = self.contains(r#""id":"keys_hex""#);
        let text = self.find(arg, r#"\"text\":\""#);
        let key = self.find(arg, r#"\"key\":\""#);
        let ctrl = self.find(arg, "ctrl");
        let left = self.find(arg, "ArrowLeft");
        format!(
            r#"
            (if {clear} (then (i32.store16 (global.get $state) (i32.const 0)))
            (else
                (if {hex} (then (call $parse {arg} (i32.const 16)) local.set $word drop))
                (if {text} (then (local.set $word (i32.load8_u {text}))))
                (if {ctrl} (then (local.set $word (i32.and (i32.load8_u {key}) (i32.const 31)))))
                (if {left} (then (local.set $word (i32.const 130))))
                (i32.store8 (global.get $state) (local.get $word))
                (i32.store8 offset=1 (global.get $state) (i32.const 1))))"#
        )
    }
}

pub(super) fn compile(fixture: &Fixture) -> Vec<u8> {
    let mut module = Module::default();
    let manifest = module.json(&Response::Manifest(fixture.manifest.clone()));
    if !fixture.interaction.keyboards.is_empty() {
        module.extension("interaction", &fixture.interaction);
    }
    if fixture.presentation != presentation::Presentation::default() {
        module.extension("ui", &fixture.presentation);
    }
    if !fixture.catalog.tools.is_empty() {
        module.extension("catalog_meta", &fixture.catalog);
    }
    if let Some(image) = &fixture.image {
        let mut frame = vec![];
        raster::write_output(&mut frame, &raster::Output::Image(image.clone())).unwrap();
        let packed = module.packed(&frame);
        writeln!(
            module.functions,
            r#"
            (func (export "slew_raster_version") (result i32) i32.const 1)
            (func (export "slew_raster_config") (param i32) (result i32) i32.const 0)
            (func (export "slew_raster_call") (param i32) (result i64) i64.const {packed})"#
        )
        .unwrap();
    }
    let describe = module.contains(r#""type":"describe""#);
    let mut dispatch = String::new();
    for (i, tool) in fixture.manifest.tools.iter().enumerate() {
        let matches = module.contains(&format!(r#""tool":"{}""#, tool.id));
        let behavior = if i == 0 {
            &fixture.behavior
        } else {
            &Behavior::Passive
        };
        let body = module.tool(tool, behavior);
        writeln!(dispatch, "(if {matches} (then {body}))").unwrap();
    }
    let value = module.find("(local.get $p)", r#""value":"#);
    let pages = (DATA + module.data.len()).div_ceil(65536);
    let data: String = module.data.iter().map(|b| format!("\\{b:02x}")).collect();
    let functions = module.functions;
    wat::parse_str(format!(
        r#"(module
        (memory (export "memory") {pages})
        (data (i32.const {DATA}) "{data}")
        (global $state i32 (i32.const {STATE}))
        (global $size (mut i32) (i32.const 0))
        (global $end (mut i32) (i32.const 0))
        (func (export "slew_abi5") (result i32) i32.const 5)
        (func (export "slew_buffer") (param i32) (result i32) i32.const 0)
        (func (export "slew_call") (param $n i32) (result i64)
            (local $arg i32) (local $mask i32) (local $index i32) (local $word i32) (local $p i32)
            (global.set $end (local.get $n))
            (if {describe} (then (return (i64.const {manifest}))))
            {dispatch}
            unreachable)
        (func $input (param $index i32) (result i32) (local $p i32)
            (loop $next
                (local.set $p {value})
                (if (i32.eqz (local.get $index)) (then
                    (call $parse (local.get $p) (i32.const 10)) local.set $p drop
                    (return (local.get $p))))
                (local.set $index (i32.sub (local.get $index) (i32.const 1)))
                br $next)
            unreachable)
        {functions}
        {HELPERS})"#
    ))
    .unwrap()
}

// $find returns the position after a matching literal, or zero.
// $parse returns the end position and the unsigned number, in that order.
const HELPERS: &str = r#"
(func $find (param $p i32) (param $s i32) (param $n i32) (result i32) (local $i i32)
    (loop $search
        (if (i32.gt_u (i32.add (local.get $p) (local.get $n)) (global.get $end))
            (then (return (i32.const 0))))
        (local.set $i (i32.const 0))
        (loop $compare
            (if (i32.eq (i32.load8_u (i32.add (local.get $p) (local.get $i)))
                        (i32.load8_u (i32.add (local.get $s) (local.get $i))))
                (then
                    (local.set $i (i32.add (local.get $i) (i32.const 1)))
                    (br_if $compare (i32.lt_u (local.get $i) (local.get $n)))
                    (return (i32.add (local.get $p) (local.get $n))))))
        (local.set $p (i32.add (local.get $p) (i32.const 1)))
        br $search)
    unreachable)
(func $parse (param $p i32) (param $base i32) (result i32 i32) (local $v i32) (local $d i32)
    (block $done (loop $next
        (local.set $d (i32.sub (i32.load8_u (local.get $p)) (i32.const 48)))
        (if (i32.lt_u (i32.sub (i32.and (local.get $d) (i32.const -33)) (i32.const 17)) (i32.const 6)) (then
            (local.set $d (i32.sub (i32.and (local.get $d) (i32.const -33)) (i32.const 7)))))
        (br_if $done (i32.ge_u (local.get $d) (local.get $base)))
        (local.set $v (i32.add (i32.mul (local.get $v) (local.get $base)) (local.get $d)))
        (local.set $p (i32.add (local.get $p) (i32.const 1)))
        br $next))
    local.get $p local.get $v)
(func $register (param $index i32) (result i32)
    (i32.add (global.get $state) (i32.mul (local.get $index) (i32.const 4))))
(func $put (param $p i32) (param $width i32) (param $v i32)
    (memory.fill (local.get $p) (i32.const 32) (local.get $width))
    (loop $digit
        (local.set $width (i32.sub (local.get $width) (i32.const 1)))
        (i32.store8 (i32.add (local.get $p) (local.get $width))
            (i32.add (i32.const 48) (i32.rem_u (local.get $v) (i32.const 10))))
        (local.set $v (i32.div_u (local.get $v) (i32.const 10)))
        (br_if $digit (local.get $v))))
(func $restore (param $p i32) (local $i i32) (local $v i32)
    (loop $next
        (if (i32.ge_u (local.get $i) (global.get $size)) (then return))
        (call $parse (local.get $p) (i32.const 10)) local.set $v local.set $p
        (i32.store8 (i32.add (global.get $state) (local.get $i)) (local.get $v))
        (local.set $p (i32.add (local.get $p) (i32.const 1)))
        (local.set $i (i32.add (local.get $i) (i32.const 1)))
        br $next))
(func $save (param $p i32) (local $i i32)
    (loop $next
        (call $put (local.get $p) (i32.const 3)
            (i32.load8_u (i32.add (global.get $state) (local.get $i))))
        (local.set $p (i32.add (local.get $p) (i32.const 4)))
        (local.set $i (i32.add (local.get $i) (i32.const 1)))
        (br_if $next (i32.lt_u (local.get $i) (global.get $size)))))
"#;
