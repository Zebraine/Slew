//! Instance-local RAM edits and bounded projections of RAM or document ROM.
use super::{Runtime, Scope, target::Identity, word};
use crate::{Error, Result, io, supplied};
use serde::Deserialize;
use serde_json::{Value, json};
use slew_core::{Component, Kind, MemoryContents, Project};
use std::path::PathBuf;

pub(crate) const MAX_WORDS: u32 = 4096;

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MemoryRead {
    pub(crate) session: String,
    #[serde(flatten)]
    target: Identity,
    #[serde(default)]
    path: Vec<Value>,
    #[serde(default)]
    address: u32,
    #[serde(default, deserialize_with = "supplied")]
    count: Option<u32>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MemoryWrite {
    pub(crate) session: String,
    #[serde(flatten)]
    pub(super) target: Identity,
    #[serde(default)]
    pub(super) path: Vec<Value>,
    #[serde(flatten)]
    pub(crate) edit: MemoryEdit,
    #[serde(flatten)]
    pub(super) options: super::observe::Options,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct MemoryEdit {
    #[serde(default, deserialize_with = "supplied")]
    address: Option<u32>,
    #[serde(default, deserialize_with = "supplied")]
    count: Option<u32>,
    #[serde(default, deserialize_with = "supplied")]
    words: Option<Vec<Value>>,
    #[serde(default, deserialize_with = "supplied")]
    fill: Option<Value>,
    #[serde(default, deserialize_with = "supplied")]
    clear: Option<bool>,
    #[serde(default, deserialize_with = "supplied")]
    pub(crate) hex_path: Option<PathBuf>,
}

pub(super) fn range_end(c: &Component, address: u32, count: u32) -> Result<u32> {
    address
        .checked_add(count)
        .filter(|&end| (1..=MAX_WORDS).contains(&count) && end <= c.memory_capacity())
        .ok_or_else(|| Error::invalid("Expected 1 to 4096 words within memory capacity."))
}

fn nonzero(contents: &MemoryContents) -> Value {
    // Boundaries include the final transition to zero, even at the capacity limit.
    let mut first = None;
    let mut end = 0;
    let mut count = 0;
    let mut start = None;
    for (address, word) in contents.boundaries() {
        if let Some(previous) = start {
            count += address - previous;
            end = address;
        }
        if word != 0 {
            first.get_or_insert(address);
            start = Some(address);
        } else {
            start = None;
        }
    }
    json!({"start":first,"end_exclusive":first.map(|_| end),"count":count})
}

impl Runtime {
    pub(super) fn contents<'a>(
        &'a self,
        scope: &Scope<'_>,
        c: &'a Component,
    ) -> Result<&'a MemoryContents> {
        let contents = match c.kind {
            Kind::Ram => self
                .sim
                .view(&scope.path)
                .and_then(|s| s.memory_contents(c.id))
                .ok_or_else(|| Error::new("invalid_state", "RAM instance is unavailable."))?,
            Kind::Rom => &c.memory.contents,
            _ => {
                return Err(Error::new(
                    "invalid_target",
                    "Expected a RAM or ROM component.",
                ));
            }
        };
        Ok(contents)
    }

    pub(crate) fn memory_read(&self, project: &Project, request: MemoryRead) -> Result<Value> {
        let scope = Scope::resolve(project, &self.sim, &request.path)?;
        let c = scope.component(&request.target)?;
        let contents = self.contents(&scope, c)?;
        let count = request.count.unwrap_or(1);
        let end = range_end(c, request.address, count)?;
        let words: Vec<_> = (request.address..end).map(|a| contents.get(a)).collect();
        let digits = usize::from(c.bits.div_ceil(4));
        let hex: Vec<_> = words.iter().map(|v| format!("0x{v:0digits$X}")).collect();
        let mut data = scope.describe_component(c);
        data["session_id"] = request.session.into();
        data["address_bits"] = c.memory.address_bits.into();
        data["data_bits"] = c.bits.into();
        data["address"] = request.address.into();
        data["count"] = count.into();
        data["words"] = words.into();
        data["hex"] = hex.into();
        data["nonzero"] = nonzero(contents);
        Ok(data)
    }

    pub(crate) fn memory_write(
        &mut self,
        project: &Project,
        request: MemoryWrite,
    ) -> Result<Value> {
        let options = request.options;
        options.validate_command()?;
        let scope = if request.path.is_empty() {
            Scope::root(project, &self.sim)
        } else {
            Scope::resolve(project, &self.sim, &request.path)?
        };
        if self.progress.fault.is_none() {
            self.progress = Default::default();
        }
        let mut result = self.write_image(
            project,
            &request.session,
            &scope,
            &request.target,
            request.edit,
        );
        if let Ok(data) = &mut result {
            data["breakpoint_hits"] = super::breakpoint_hits(&self.take_hits());
        }
        let data = match &mut result {
            Ok(v) => v,
            Err(e) => &mut e.details,
        };
        options.attach(self, project, &scope, Some(&request.session), data)?;
        result
    }

    pub(super) fn write_image(
        &mut self,
        project: &Project,
        session: &str,
        scope: &Scope<'_>,
        target: &Identity,
        edit: MemoryEdit,
    ) -> Result<Value> {
        self.require_ready()?;
        let c = scope.component(target)?;
        let path = &scope.path;
        if c.kind == Kind::Rom {
            return Err(Error::new(
                "read_only",
                "ROM belongs to the project. Only RAM supports runtime writes.",
            ));
        }
        let current = self
            .sim
            .view(path)
            .and_then(|s| s.memory_contents(c.id))
            .ok_or_else(|| Error::new("invalid_target", "Expected a live RAM component."))?;
        let address = edit.address.unwrap_or(0);
        let mut image = current.clone();
        match (edit.words, edit.fill, edit.clear, edit.hex_path, edit.count) {
            (Some(words), None, None, None, None) => {
                range_end(c, address, words.len().try_into().map_err(Error::invalid)?)?;
                for (i, v) in words.iter().enumerate() {
                    image.set(address + i as u32, word(v, c.bits)?);
                }
            }
            (None, Some(fill), None, None, Some(count)) => {
                let end = range_end(c, address, count)?;
                image.fill(address, end, word(&fill, c.bits)?);
            }
            (None, None, Some(true), None, None) if edit.address.is_none() => {
                image.clear();
            }
            (None, None, None, Some(file), None) if edit.address.is_none() => {
                let bytes = io::read_limited(&file, slew_file::MAX_BYTES)?;
                let text = std::str::from_utf8(&bytes).map_err(|e| Error::new("invalid_hex", e))?;
                image = slew_file::parse_hex(text, c.memory.address_bits, c.bits)
                    .map_err(|e| Error::new("invalid_hex", format!("Bad v2.0 raw image: {e:?}")))?;
            }
            _ => {
                return Err(Error::invalid(
                    "Choose words, fill with count, clear:true or hex_path. Only words and fill accept address.",
                ));
            }
        }
        // Keep the live image and pending queue intact on rejected growth.
        let growth = image
            .estimated_bytes()
            .saturating_sub(current.estimated_bytes());
        self.lease.resize(self.lease.bytes() + growth)?;
        self.changed();
        self.sim.replace_memory(path, c.id, image);
        self.check_execution();
        if self.sim.enabled() {
            self.propagate_pending();
        }
        self.record();
        self.account()?;
        if let Some(fault) = &self.progress.fault {
            let mut error = Error::new(
                if self.sim.limited() {
                    "invalid_state"
                } else {
                    "plugin_error"
                },
                &fault.message,
            );
            self.attach_progress(&mut error.details);
            if error.code == "plugin_error" {
                self.attach_recovery(&mut error.details);
            } else {
                error.details["state"] = self.state(project, session);
            }
            return Err(error);
        }
        let mut data = scope.describe_component(c);
        data["session_id"] = session.into();
        data["enabled"] = self.sim.enabled().into();
        data["pending_count"] = self.sim.pending_count().into();
        data["ticks"] = self.sim.ticks().into();
        data["steps"] = (self.sim.steps() - self.step_origin).into();
        Ok(data)
    }
}
