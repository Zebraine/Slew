//! Display evaluation and instance-local persistence measured from the reference runtime.
use crate::{
    Bit, Simulator, Value,
    execution::Entry,
    packed::{Packed, mask},
    plexers::{SEGMENTS, display_decoder},
};
use slew_core::{Circuit, Component, Id, Kind, MatrixInput};
use std::collections::BTreeMap;

#[derive(Clone)]
pub(crate) struct MatrixState {
    layout: (u8, u8, MatrixInput),
    until: Vec<u64>,
}
impl MatrixState {
    pub(crate) fn buffer_bytes(&self) -> usize {
        self.until.capacity() * size_of::<u64>()
    }

    pub(crate) fn persistence(&self, ticks: u64) -> impl Iterator<Item = bool> {
        self.until.iter().map(move |&until| until > ticks)
    }

    fn refresh(&mut self, entry: &Entry, values: &[Value], expire: u64) -> bool {
        let (cols, rows, mode) = self.layout;
        let ones = |port, width| {
            let p = Packed::from(entry.port(port, values));
            p.val & !p.unk & !p.err & mask(width)
        };
        let stride = usize::from(cols);
        let height = usize::from(rows);
        let mut mutated = false;
        let mut light = |row: usize, col: usize| {
            let until = &mut self.until[row * stride + col];
            mutated |= *until != expire;
            *until = expire;
        };
        // Match matrix()'s row-major coordinates. Only exact ones renew a cell.
        match mode {
            MatrixInput::Columns => {
                for col in 0..stride {
                    for_each_one(ones(col, rows), |bit| light(height - 1 - bit, col));
                }
            }
            MatrixInput::Rows => {
                for row in 0..height {
                    for_each_one(ones(row, cols), |bit| light(row, stride - 1 - bit));
                }
            }
            MatrixInput::Select => {
                let columns = ones(0, cols);
                let selected = ones(1, rows);
                if columns == 0 || selected == 0 {
                    return false;
                }
                for_each_one(selected, |bit| {
                    for_each_one(columns, |col| light(height - 1 - bit, col));
                });
            }
        }
        mutated
    }
}
fn for_each_one(mut bits: u32, mut visit: impl FnMut(usize)) {
    while bits != 0 {
        visit(bits.trailing_zeros() as usize);
        bits &= bits - 1;
    }
}
fn layout(c: &Component) -> (u8, u8, MatrixInput) {
    (
        c.io.matrix_columns.clamp(1, 32),
        c.io.matrix_rows.clamp(1, 32),
        c.io.matrix_input,
    )
}
impl Simulator {
    pub(crate) fn synchronize_displays(&mut self, circuit: &Circuit) {
        self.display_decoders.retain(|id, _| {
            circuit
                .component(*id)
                .is_some_and(|c| c.kind == Kind::Plexer(slew_core::Plexer::DisplayDecoder))
        });
        let mut previous = std::mem::take(&mut self.matrices);
        self.matrices = circuit
            .components
            .iter()
            .filter(|c| c.kind == Kind::DotMatrix && c.io.matrix_persistence > 0)
            .map(|c| {
                let layout = layout(c);
                let state = previous
                    .remove(&c.id)
                    .filter(|s| s.layout == layout)
                    .unwrap_or_else(|| MatrixState {
                        layout,
                        until: vec![0; usize::from(layout.0) * usize::from(layout.1)],
                    });
                (c.id, state)
            })
            .collect::<BTreeMap<_, _>>();
    }
    pub(crate) fn reset_displays(&mut self) {
        self.display_decoders.clear();
        self.display_ticks = 0;
        for state in self.matrices.values_mut() {
            state.until.fill(0);
        }
    }
    // EN=0 retains the raw segment drivers, independent of bus resolution.
    pub(crate) fn schedule_decoders(
        &mut self,
        initializing: bool,
        changed: Option<&crate::work::WorkSet>,
    ) -> (usize, bool) {
        let mut sampled = 0;
        let mut mutated = false;
        let mut scratch = [Value::filled(0, Bit::Unknown); 9];
        // Drives stay pending, so all decoders see the same resolved inputs.
        for i in 0..self.plan.decoders.len() {
            let entry = &self.plan.decoders[i];
            let c = &self.circuit.components[entry.component];
            let id = c.id;
            if !entry.affected(changed) || (initializing && self.display_decoders.contains_key(&id))
            {
                continue;
            }
            sampled += 1;
            let logic = c.plexer_logic().expect("display decoder");
            let inputs = entry.sample_state_from::<SEGMENTS>(&self.values, &mut scratch);
            let held = self
                .display_decoders
                .entry(id)
                .or_insert([Value::filled(1, Bit::Unknown); SEGMENTS]);
            if let Some(outputs) = display_decoder(&logic, inputs) {
                mutated |= *held != outputs;
                *held = outputs;
            }
            for (port, value) in (*held).into_iter().enumerate() {
                self.drive_port((id, port), value);
            }
        }
        (sampled, mutated)
    }
    pub(crate) fn has_active_persistence(&self) -> bool {
        self.matrices
            .values()
            .any(|s| s.persistence(self.display_ticks).any(|active| active))
    }
    pub(crate) fn update_displays(
        &mut self,
        changed: Option<&crate::work::WorkSet>,
    ) -> (usize, bool) {
        if self.matrices.is_empty() {
            return (0, false);
        }
        let mut sampled = 0;
        let mut mutated = false;
        for &index in &self.plan.persistent_matrices {
            let entry = &self.plan.matrices[index];
            if !entry.affected(changed) {
                continue;
            }
            sampled += 1;
            let c = &self.circuit.components[entry.component];
            let expire = self
                .display_ticks
                .saturating_add(u64::from(c.io.matrix_persistence));
            let state = self.matrices.get_mut(&c.id).expect("compiled matrix state");
            mutated |= state.refresh(entry, &self.values, expire);
        }
        (sampled, mutated)
    }
    fn display_ports(&self, c: &Component) -> Vec<Value> {
        (0..c.ports().len())
            .map(|i| self.port_value(c.id, i).expect("compiled display port"))
            .collect()
    }
    pub fn rgb_color(&self, id: Id) -> Option<[u8; 3]> {
        let c = self
            .circuit
            .component(id)
            .filter(|c| c.kind == Kind::RgbLed)?;
        Some(rgb(c, &self.display_ports(c)))
    }
    /// Row-major cells, from the top-left; Unknown and Error both render red.
    pub fn matrix_cells(&self, id: Id) -> Option<Vec<Bit>> {
        let c = self
            .circuit
            .component(id)
            .filter(|c| c.kind == Kind::DotMatrix)?;
        let mut cells = matrix(c, &self.display_ports(c));
        if c.io.matrix_persistence > 0
            && let Some(state) = self.matrices.get(&id)
        {
            for (cell, until) in cells.iter_mut().zip(&state.until) {
                if *cell == Bit::Zero && self.display_ticks < *until {
                    *cell = Bit::One;
                }
            }
        }
        Some(cells)
    }
}
fn rgb(c: &Component, ports: &[Value]) -> [u8; 3] {
    std::array::from_fn(|i| {
        ports[i].number().map_or(0, |n| {
            if c.io.rgb_multibit {
                n as u8
            } else if n == 1 {
                255
            } else {
                0
            }
        })
    })
}
fn matrix(c: &Component, ports: &[Value]) -> Vec<Bit> {
    let (cols, rows, mode) = layout(c);
    (0..rows)
        .flat_map(|r| {
            (0..cols).map(move |col| match mode {
                MatrixInput::Columns => ports[usize::from(col)].bit(rows - 1 - r),
                MatrixInput::Rows => ports[usize::from(r)].bit(cols - 1 - col),
                MatrixInput::Select => match ports[1].bit(rows - 1 - r) {
                    Bit::Zero => Bit::Zero,
                    Bit::One => ports[0].bit(col),
                    bit => bit,
                },
            })
        })
        .collect()
}

#[cfg(test)]
mod tests;
