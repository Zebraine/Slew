//! LumenSoC MMIO devices. The same explicit state drives Event and Stable execution.
mod buzzer;
mod clock;
mod keyboard;
mod model;
mod pixel;
mod terminal;
#[cfg(test)]
mod tests;

use buzzer::Buzzer;
use clock::Clock;
use logisim_plugin_api::*;
use pixel::Pixel;
use std::collections::VecDeque;
use terminal::Terminal;
use zerocopy::{FromBytes, IntoBytes};

logisim_plugin_sdk::export_plugin!(
    handle,
    stable_with_flags = stable_frame,
    presentation = presentation,
    reconfiguration = reconfiguration,
    interaction = interaction,
    raster = raster,
    wall_clock = wall_clock,
    audio = audio_frame
);

pub fn presentation() -> presentation::Presentation {
    presentation::Presentation {
        translations: [(
            "zh-CN".into(),
            serde_json::from_str(include_str!("../locales/zh-CN.json"))
                .expect("embedded translations"),
        )]
        .into(),
        ..Default::default()
    }
}
pub fn interaction() -> interaction::Interaction {
    interaction::Interaction {
        keyboards: vec![interaction::Keyboard {
            tool: "ext_keyboard".into(),
            action: "input".into(),
            keys: vec![],
            text: true,
        }],
    }
}
pub fn wall_clock() -> wall_clock::WallClock {
    wall_clock::WallClock {
        clocks: vec![wall_clock::ClockBinding {
            tool: "rtc_clock".into(),
            action: "sync_wall_clock".into(),
        }],
    }
}
pub fn reconfiguration() -> reconfiguration::Policy {
    reconfiguration::Policy {
        preserve: [
            ("pixel_array".into(), vec!["scale".into()]),
            ("rtc_clock".into(), vec!["base_epoch".into()]),
        ]
        .into(),
    }
}

const INVALID: &str = "Invalid Lumen I/O state.";
fn known(s: Signal) -> Option<u32> {
    (s.unknown == 0 && s.error == 0).then_some(s.value)
}
fn write(i: &[Signal]) -> Option<(u32, u32)> {
    if known(i[2]) == Some(1) && known(i[3]) == Some(1) {
        Some((known(i[4])?, known(i[5])?))
    } else {
        None
    }
}
fn reading(i: &[Signal], address: u32) -> bool {
    known(i[2]) == Some(1) && known(i[3]) == Some(0) && known(i[4]) == Some(address)
}

enum Device {
    Terminal(Box<Terminal>),
    Pixel(Box<Pixel>),
    Keyboard(VecDeque<u8>),
    Clock(Clock),
    Buzzer(Box<Buzzer>),
}

struct State {
    clock: u8,
    reset: bool,
    device: Device,
}

impl State {
    fn decode(tool: &Tool, bytes: &[u8]) -> Result<Self, String> {
        let (clock, reset, data) = match bytes {
            [] => (2, false, None),
            [1, clock @ 0..=2, reset @ 0..=1, tail @ ..] => (*clock, *reset == 1, Some(tail)),
            _ => return Err(INVALID.into()),
        };
        fn unpack<T: FromBytes + Default>(bytes: Option<&[u8]>) -> Result<T, String> {
            match bytes {
                None => Ok(T::default()),
                Some(b) => T::read_from_bytes(b).map_err(|_| INVALID.into()),
            }
        }
        let device = match tool.id.as_str() {
            "ansi_tty" => {
                let tty: Terminal = unpack(data)?;
                tty.validate()?;
                Device::Terminal(Box::new(tty))
            }
            "pixel_array" => {
                let pixel: Pixel = unpack(data)?;
                pixel.validate()?;
                Device::Pixel(Box::new(pixel))
            }
            "ext_keyboard" => {
                let bytes = data.unwrap_or_default();
                if bytes.len() > 255 {
                    return Err(INVALID.into());
                }
                Device::Keyboard(bytes.iter().copied().collect())
            }
            "rtc_clock" => {
                let rtc: Clock = unpack(data)?;
                rtc.validate()?;
                Device::Clock(rtc)
            }
            "ext_buzzer" => {
                let buzzer: Buzzer = unpack(data)?;
                buzzer.validate()?;
                Device::Buzzer(Box::new(buzzer))
            }
            _ => unreachable!(),
        };
        Ok(Self {
            clock,
            reset,
            device,
        })
    }

    fn encode(&mut self) -> Vec<u8> {
        let bytes = match &mut self.device {
            Device::Terminal(s) => s.as_bytes(),
            Device::Pixel(s) => s.as_bytes(),
            Device::Keyboard(s) => s.make_contiguous(),
            Device::Clock(s) => s.as_bytes(),
            Device::Buzzer(s) => s.as_bytes(),
        };
        let mut result = Vec::with_capacity(3 + bytes.len());
        result.extend([1, self.clock, self.reset as u8]);
        result.extend_from_slice(bytes);
        result
    }

    fn sample(&mut self, i: &[Signal], properties: &Properties) -> Result<bool, String> {
        let clock = known(i[0]).unwrap_or(2) as u8;
        let rising = self.clock == 0 && clock == 1;
        self.clock = clock;
        let reset = known(i[1]) == Some(1);
        let asserted = reset && !self.reset;
        self.reset = reset;
        // A held reset is a fixed point, including the two raster revision counters.
        if asserted {
            match &mut self.device {
                Device::Terminal(s) => s.reset()?,
                Device::Pixel(s) => s.reset()?,
                Device::Keyboard(s) => s.clear(),
                Device::Clock(s) => *s = Clock::default(),
                Device::Buzzer(s) => s.reset(),
            }
            return Ok(true);
        }
        if !rising && let Device::Clock(s) = &mut self.device {
            return Ok(s.update_base(properties));
        }
        if reset || !rising {
            return Ok(false);
        }
        Ok(match &mut self.device {
            Device::Terminal(s) => s.tick(i)?,
            Device::Pixel(s) => s.tick(i)?,
            Device::Keyboard(s) => {
                known(i[2]) == Some(1) && known(i[3]) == Some(0) && s.pop_front().is_some()
            }
            Device::Clock(s) => s.tick(properties),
            Device::Buzzer(s) => s.tick(i)?,
        })
    }

    fn action(&mut self, id: &str, argument: &str, properties: &Properties) -> Result<(), String> {
        if self.reset {
            return Ok(());
        }
        match &mut self.device {
            Device::Terminal(s) => s.clear(),
            Device::Keyboard(s) => keyboard::action(s, id, argument),
            Device::Clock(s) if id == "sync_wall_clock" => s.sync_wall_clock(properties, argument),
            Device::Clock(s) if id == "set_epoch" => s.set_epoch(properties, argument),
            _ => Err("Unsupported action.".into()),
        }
    }

    fn outputs(
        &self,
        tool: &Tool,
        p: &Properties,
        i: &[Signal],
        no_graphics: bool,
    ) -> StableOutputs {
        let (rdata, graphics) = match &self.device {
            Device::Terminal(_) => (reading(i, 1) as u32, vec![]),
            Device::Pixel(s) => (s.read(i), vec![]),
            Device::Keyboard(s) => keyboard::outputs(s, i, no_graphics),
            Device::Clock(s) => s.outputs(p, i, no_graphics),
            Device::Buzzer(s) => s.outputs(i, no_graphics),
        };
        let avail = matches!(&self.device, Device::Keyboard(q) if !q.is_empty());
        let outputs = tool
            .ports
            .iter()
            .map(|port| Signal {
                width: port.width,
                unknown: 0,
                error: 0,
                value: match port.id.as_str() {
                    "rdata" => rdata,
                    "avail" => avail as u32,
                    _ => 0,
                },
            })
            .collect();
        StableOutputs { outputs, graphics }
    }
}

pub fn audio_frame(
    c: &StableConfig,
    previous_seq: u64,
    bytes: &[u8],
) -> Result<audio::Output, String> {
    let tool = model::tool(&c.tool)?;
    tool.validate_stable_config(c)?;
    if c.tool != "ext_buzzer" {
        return Ok(audio::Output::None);
    }
    let Device::Buzzer(buzzer) = State::decode(tool, bytes)?.device else {
        unreachable!()
    };
    buzzer.audio(previous_seq)
}

pub fn raster(
    c: &StableConfig,
    bytes: &[u8],
    previous: Option<u64>,
) -> Result<raster::Output, String> {
    let tool = model::tool(&c.tool)?;
    tool.validate_stable_config(c)?;
    if !matches!(c.tool.as_str(), "ansi_tty" | "pixel_array") {
        return Ok(raster::Output::None);
    }
    let state = State::decode(tool, bytes)?;
    Ok(match state.device {
        Device::Terminal(s) => s.image(previous),
        Device::Pixel(s) => s.image(&c.properties, previous),
        _ => unreachable!(),
    })
}

pub fn stable_frame(
    c: &StableConfig,
    op: frame::Operation,
    i: &[Signal],
    bytes: &[u8],
    no_graphics: bool,
) -> Result<frame::Output, String> {
    let tool = model::tool(&c.tool)?;
    tool.validate_stable_values(&c.tool, &c.properties, i, bytes)?;
    let mut s = State::decode(tool, bytes)?;
    Ok(match op {
        frame::Operation::Outputs => {
            frame::Output::Outputs(s.outputs(tool, &c.properties, i, no_graphics))
        }
        frame::Operation::Transition => {
            let outputs_changed = s.sample(i, &c.properties)?;
            frame::Output::Transition(StateTransition {
                state: s.encode(),
                outputs_changed,
                fixed_point: true,
            })
        }
    })
}

fn stable(e: StableEvaluation, op: frame::Operation) -> Result<Response, String> {
    let c = StableConfig {
        tool: e.tool,
        properties: e.properties,
    };
    Ok(match stable_frame(&c, op, &e.inputs, &e.state, false)? {
        frame::Output::Outputs(out) => Response::StableOutputs(out),
        frame::Output::Transition(out) => Response::StableTransition(out),
    })
}

pub fn handle(request: Request) -> Response {
    respond(request).unwrap_or_else(Response::Error)
}
fn respond(request: Request) -> Result<Response, String> {
    Ok(match request {
        Request::Describe => Response::Manifest(model::manifest().clone()),
        Request::StableContract(c) => {
            let tool = model::tool(&c.tool)?;
            tool.validate_stable_config(&c)?;
            Response::StableContract(Some(model::contract(tool)))
        }
        Request::StableOutputs(r) => return stable(r, frame::Operation::Outputs),
        Request::StableTransition(r) => return stable(r, frame::Operation::Transition),
        Request::Evaluate(r) => {
            let tool = model::tool(&r.tool)?;
            tool.validate_evaluation(&r)?;
            let mut s = State::decode(
                tool,
                if r.event == Event::Reset {
                    &[]
                } else {
                    &r.state
                },
            )?;
            s.sample(&r.inputs, &r.properties)?;
            if let Event::Action { id, argument } = r.event {
                s.action(&id, &argument, &r.properties)?;
            }
            let StableOutputs { outputs, graphics } =
                s.outputs(tool, &r.properties, &r.inputs, false);
            Response::Update(Update {
                outputs,
                graphics,
                state: s.encode(),
            })
        }
    })
}
