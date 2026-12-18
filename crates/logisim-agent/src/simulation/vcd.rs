//! Bounded IEEE 1364 change dump. Buffer until the run has completed so errors
//! cannot leave a partial file or replace an existing waveform.
use super::{Port, ProjectSimulator, Scope, Signal, resolve_watch};
use crate::{Error, Result, Service, native, supplied};
use logisim_core::Project;
use serde::Deserialize;
use serde_json::{Value, json};
use std::{collections::BTreeMap, fmt::Write, path::PathBuf};

pub(crate) const MAX_SAMPLES: u64 = 100_000;
const MAX_BYTES: usize = 16 * 1024 * 1024;

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Vcd {
    #[serde(alias = "path")]
    pub(super) output: PathBuf,
    #[serde(default, deserialize_with = "supplied")]
    signals: Option<Vec<Value>>,
    #[serde(default, deserialize_with = "supplied")]
    max_samples: Option<u64>,
}

impl Vcd {
    pub(crate) fn prepare(&mut self, service: &Service) -> Result<()> {
        if let Some(signals) = &self.signals {
            if signals.is_empty() {
                return Err(Error::invalid("VCD requires nonempty signals or watch."));
            }
            super::target::validate_watch(signals)?;
        }
        self.output = service.new_output(&self.output, "vcd")?;
        if self.output.try_exists().map_err(crate::io::file_error)? {
            return Err(Error::new("conflict", "Choose a new output file."));
        }
        if self
            .max_samples
            .is_some_and(|n| !(1..=MAX_SAMPLES).contains(&n))
        {
            return Err(Error::invalid("VCD max_samples must be 1 to 100000."));
        }
        Ok(())
    }
}

pub(super) struct Wave<'p> {
    spec: Vcd,
    ports: Vec<Port<'p>>,
    previous: Vec<Option<Signal>>,
    text: String,
    lease: crate::memory::MemoryLease,
    samples: u64,
    timestamp: Option<u64>,
}

// Simple Verilog identifiers only. Bound label expansion for deeply nested paths.
fn name(label: &str) -> String {
    let mut result = String::new();
    if !label.starts_with(|c: char| c.is_ascii_alphabetic()) {
        result.push('_');
    }
    for ch in label.chars().take(64) {
        result.push(if ch.is_ascii_alphanumeric() { ch } else { '_' });
    }
    result
}

#[derive(Default)]
struct Module {
    signals: Vec<usize>,
    children: BTreeMap<String, Module>,
}

impl Module {
    fn declare(&self, scope: &str, wave: &mut Wave<'_>, sim: &ProjectSimulator) -> Result<()> {
        writeln!(wave.text, "$scope module {scope} $end").unwrap();
        for &index in &self.signals {
            let port = &wave.ports[index];
            let width = port.read(sim).width();
            if width == 0 {
                return Err(Error::invalid("VCD signals need a nonzero width."));
            }
            let c = port.component;
            let label = name(if c.label.is_empty() {
                c.kind.name()
            } else {
                &c.label
            });
            write!(
                wave.text,
                "$var wire {width} v{index} {label}_{}_p{}_v{index}",
                c.id, port.port
            )
            .unwrap();
            if width > 1 {
                write!(wave.text, " [{}:0]", width - 1).unwrap();
            }
            wave.text.push_str(" $end\n");
        }
        for (name, child) in &self.children {
            child.declare(name, wave, sim)?;
        }
        wave.text.push_str("$upscope $end\n");
        check_size(wave.text.len())
    }
}

fn check_size(bytes: usize) -> Result<()> {
    if bytes > MAX_BYTES {
        Err(Error::new("too_large", "VCD exceeds 16 MiB."))
    } else {
        Ok(())
    }
}

impl<'p> Wave<'p> {
    pub fn new(
        spec: Vcd,
        memory: &std::sync::Arc<crate::memory::MemoryGovernor>,
        project: &'p Project,
        sim: &ProjectSimulator,
        scope: &Scope<'p>,
        watch: &[Value],
    ) -> Result<Self> {
        let ports = resolve_watch(
            project,
            sim,
            scope,
            spec.signals.as_deref().unwrap_or(watch),
        )?;
        if ports.is_empty() {
            return Err(Error::invalid("VCD requires nonempty signals or watch."));
        }
        let mut hierarchy = Module::default();
        for (index, port) in ports.iter().enumerate() {
            let mut module = &mut hierarchy;
            for (_, instance) in &port.scope.chain {
                let label = if instance.label.is_empty() {
                    &instance.interface.name
                } else {
                    &instance.label
                };
                module = module
                    .children
                    .entry(format!("{}_{}", name(label), instance.id))
                    .or_default();
            }
            module.signals.push(index);
        }
        let mut wave=Self{
            lease:memory.try_reserve(0,crate::memory::Category::Vcd)?,
            spec,previous:vec![None;ports.len()],ports,samples:0,timestamp:None,
            text:"$version logisim-agent $end\n$comment Each tick is 1 ns. X and conflict E both map to x. $end\n$timescale 1 ns $end\n".into(),
        };
        hierarchy.declare(&name(&Scope::root(project, sim).def.name), &mut wave, sim)?;
        wave.text.push_str("$enddefinitions $end\n");
        wave.capture(sim, 0)?;
        Ok(wave)
    }

    pub fn check_capacity(&self, additional: u64) -> Result<()> {
        if self.samples + additional > self.spec.max_samples.unwrap_or(MAX_SAMPLES) {
            return Err(Error::new(
                "too_large",
                "VCD exceeds max_samples including the initial sample.",
            ));
        }
        Ok(())
    }

    pub fn capture(&mut self, sim: &ProjectSimulator, tick: u64) -> Result<()> {
        self.check_capacity(1)?;
        let initial = self.samples == 0;
        self.samples += 1;
        for (index, port) in self.ports.iter().enumerate() {
            let v = port.read(sim);
            if self.previous[index].replace(v) == Some(v) {
                continue;
            }
            if self.timestamp != Some(tick) {
                writeln!(self.text, "#{tick}").unwrap();
                self.timestamp = Some(tick);
                if initial {
                    self.text.push_str("$dumpvars\n");
                }
            }
            if v.width() > 1 {
                self.text.push('b');
            }
            for bit in (0..v.width()).rev() {
                self.text.push(match v.bit(bit) {
                    super::Bit::Zero => '0',
                    super::Bit::One => '1',
                    _ => 'x',
                });
            }
            if v.width() > 1 {
                self.text.push(' ');
            }
            writeln!(self.text, "v{index}").unwrap();
        }
        if initial {
            self.text.push_str("$end\n");
        }
        check_size(self.text.len())?;
        self.lease.resize(self.text.capacity())
    }

    pub fn finish(self) -> Result<Value> {
        native::publish(&self.spec.output, self.text.as_bytes(), MAX_BYTES)?;
        Ok(
            json!({"path":self.spec.output,"signals":self.ports.len(),"samples":self.samples,"bytes":self.text.len()}),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn vcd_size_limit_is_inclusive() {
        assert!(check_size(16 * 1024 * 1024).is_ok());
        assert_eq!(
            check_size(16 * 1024 * 1024 + 1).unwrap_err().code,
            "too_large"
        );
    }
}
