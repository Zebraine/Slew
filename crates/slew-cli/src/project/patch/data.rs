//! Document programming operations. Runtime RAM and published files are untouched.
use super::*;
use crate::project::{memory, pla, schema::Rule};
use crate::simulation::{memory::MAX_WORDS, word};
use std::path::PathBuf;

#[derive(Debug, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Mode {
    Overlay,
    Replace,
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Rom {
    #[serde(flatten)]
    scope: Scope,
    target: connect::Target,
    address: Value,
    #[serde(
        default,
        deserialize_with = "crate::supplied",
        skip_serializing_if = "Option::is_none"
    )]
    words: Option<Vec<Value>>,
    #[serde(
        default,
        deserialize_with = "crate::supplied",
        skip_serializing_if = "Option::is_none"
    )]
    hex_path: Option<PathBuf>,
    mode: Mode,
}

fn part<'a>(
    project: &'a mut Project,
    scope: &Scope,
    target: &connect::Target,
    aliases: &Aliases,
    change: &mut Value,
    kind: Kind,
) -> Result<&'a mut Component> {
    let owner = scope.required(project, aliases)?;
    let c = target.component(project, owner, aliases, false)?;
    if c.kind != kind {
        return Err(Error::new(
            "invalid_target",
            format!("Expected {}.", kind.name()),
        ));
    }
    let id = c.id;
    change["circuit"] = owner.into();
    change["id"] = id.into();
    Ok(circuit(project, owner)?
        .components
        .iter_mut()
        .find(|c| c.id == id)
        .unwrap())
}

impl Rom {
    pub(super) fn apply(
        &self,
        project: &mut Project,
        aliases: &Aliases,
        root: Option<&Root>,
        change: &mut Value,
        reads: &mut crate::project::instances::InputReads,
    ) -> Result<()> {
        let c = part(
            project,
            &self.scope,
            &self.target,
            aliases,
            change,
            Kind::Rom,
        )?;
        let capacity = c.memory_capacity();
        let bits = c.bits;
        let mask = u32::MAX >> (32 - bits);
        let evidence = |mut e: Error, i: u32| {
            e.details = json!({"address":self.address,"word_index":i,"capacity":capacity,"data_bits":bits,"max_word":mask,"max_words":MAX_WORDS,"max_runs":memory::MAX_RUNS,"max_bytes":slew_file::MAX_BYTES});
            e
        };
        let start = u32::deserialize(&self.address)
            .ok()
            .filter(|a| *a < capacity)
            .ok_or_else(|| evidence(invalid("Address outside ROM."), 0))?;
        let image = &mut c.memory.contents;
        if matches!(self.mode, Mode::Replace) {
            image.clear();
        }
        let count = match (&self.words, &self.hex_path) {
            (Some(words), None) => {
                if words.is_empty()
                    || words.len() > MAX_WORDS as usize
                    || words.len() > (capacity - start) as usize
                {
                    return Err(evidence(
                        invalid("Expected 1 to 4096 words fitting the ROM."),
                        if words.is_empty() {
                            0
                        } else {
                            (capacity - start).min(MAX_WORDS)
                        },
                    ));
                }
                for (i, v) in words.iter().enumerate() {
                    let value = word(v, bits).map_err(|e| evidence(e, i as u32))?;
                    image.set(start + i as u32, value);
                }
                words.len() as u32
            }
            (None, Some(path)) => {
                let path = root.map_or_else(|| Ok(path.clone()), |root| root.resolve(path))?;
                let bytes = crate::io::read_limited(&path, slew_file::MAX_BYTES)?;
                if let Some(reads) = reads {
                    reads.push((path, crate::digest::sha256(&bytes)));
                }
                let text = std::str::from_utf8(&bytes).map_err(|e| Error::new("invalid_hex", e))?;
                let mut index = 0;
                slew_file::visit_hex(text, capacity - start, |a, b, v, line| {
                    if !(0..=i64::from(mask)).contains(&v) {
                        return Err(slew_file::HexError::Word { line });
                    }
                    image.fill(start + a, start + b, v as u32);
                    index = b;
                    Ok(())
                })
                .map_err(|error| {
                    if matches!(error, slew_file::HexError::Capacity { .. }) {
                        index = capacity - start;
                    }
                    evidence(
                        Error::new("invalid_hex", format!("Bad v2.0 raw image: {error:?}")),
                        index,
                    )
                })?
            }
            _ => return Err(Error::invalid("Choose exactly one of words and hex_path.")),
        };
        memory::check_budget(c).map_err(|e| evidence(e, count))?;
        change["count"] = count.into();
        Ok(())
    }
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Pla {
    #[serde(flatten)]
    scope: Scope,
    target: connect::Target,
    cells: Vec<Value>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Cell {
    plane: String,
    row: u8,
    column: u8,
    value: Value,
}

impl Pla {
    pub(super) fn apply(
        &self,
        project: &mut Project,
        aliases: &Aliases,
        change: &mut Value,
    ) -> Result<()> {
        let c = part(
            project,
            &self.scope,
            &self.target,
            aliases,
            change,
            Kind::PlaRom,
        )?;
        let (inputs, terms, outputs) = c.pla.dimensions();
        for (i, cell) in self.cells.iter().enumerate() {
            let mut update = || {
                if !cell.is_object() {
                    return Err(Error::invalid("Expected a named PLA cell."));
                }
                let Cell {
                    plane,
                    row,
                    column,
                    value,
                } = Cell::deserialize(cell).map_err(Error::invalid)?;
                match plane.as_str() {
                    "and" | "input" | "input_plane" if row < terms && column < inputs => {
                        c.pla.set_input(
                            row,
                            column,
                            edit::choice("value", &value, pla::INPUT_CODES)?,
                        )
                    }
                    "or" | "output" | "output_plane" if row < terms && column < outputs => c
                        .pla
                        .set_output(row, column, edit::decode("value", &value)?),
                    _ => return Err(invalid("Invalid PLA plane, row or column.")),
                }
                Ok(())
            };

            update().map_err(|mut e|{
                e.details=json!({"cell_index":i,"plane":cell["plane"],"row":cell["row"],"column":cell["column"],"inputs":inputs,"terms":terms,"outputs":outputs,"max_dimension":32,"field_path":format!("cells[{i}]")});e
            })?;
        }
        Ok(())
    }
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Label {
    #[serde(flatten)]
    scope: Scope,
    #[serde(
        default,
        deserialize_with = "crate::supplied",
        skip_serializing_if = "Option::is_none"
    )]
    text: Option<String>,
    #[serde(
        default,
        deserialize_with = "crate::supplied",
        skip_serializing_if = "Option::is_none"
    )]
    up: Option<String>,
    #[serde(
        default,
        deserialize_with = "crate::supplied",
        skip_serializing_if = "Option::is_none"
    )]
    font: Option<Map<String, Value>>,
    #[serde(
        default,
        deserialize_with = "crate::supplied",
        skip_serializing_if = "Option::is_none"
    )]
    color: Option<[u8; 3]>,
}

impl Label {
    pub(super) fn apply(
        &self,
        project: &mut Project,
        aliases: &Aliases,
        change: &mut Value,
    ) -> Result<()> {
        let owner = self.scope.required(project, aliases)?;
        let label = &mut circuit(project, owner)?.label;
        if let Some(text) = &self.text {
            Rule::Label.validate("text", &json!(text))?;
            label.text.clone_from(text);
        }
        if let Some(up) = &self.up {
            label.up = edit::facing("up", &json!(up))?;
        }
        if let Some(font) = &self.font {
            Rule::Font.validate("font", &json!(font))?;
            let mut full = json!(label.font);
            full.as_object_mut().unwrap().extend(font.clone());
            label.font = edit::decode("font", &full)?;
        }
        if let Some(color) = self.color {
            label.color = color;
        }
        change["circuit"] = owner.into();
        project.refresh_interfaces(false);
        Ok(())
    }
}
