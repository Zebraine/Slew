//! Instance-local signal cache. Topology edits and reset construct a fresh cache.
use super::{Network, Port, merge};
use crate::{Bit, Problem, Value, work::WorkSet};
use std::collections::BTreeMap;
#[cfg(test)]
mod tests;

/// The local bit order comes from the driver's own net. driver_bits is
/// deduplicated and sorted by canonical group, so cannot index a packed mask.
#[derive(Clone, Copy)]
pub(crate) enum Route {
    Direct { net: usize, width: u8 },
    Shared(usize),
}
impl Network {
    pub fn route(&self, driver: usize) -> Route {
        let index = self.ports[&self.drivers[driver]];
        let net = &self.nets[index];
        if !net.mismatch
            && !net.bits.is_empty()
            && net.pulls.is_empty()
            && net.drivers == [driver]
            && net.bits.iter().enumerate().all(|(i, &bit)| {
                self.bit_drivers[bit] == [(driver, i as u8)]
                    && self.bit_nets[bit] == [index]
                    && self.bit_pulls[bit] == Bit::Unknown
            })
        {
            Route::Direct {
                net: index,
                width: net.width,
            }
        } else {
            Route::Shared(index)
        }
    }
}

#[derive(Clone, Default)]
pub(crate) struct Resolution {
    drivers: Vec<Option<Value>>,
    bits: Vec<Bit>,
    dirty_bits: WorkSet,
    dirty_nets: WorkSet,
}
impl Resolution {
    pub fn new(network: &Network, drives: &BTreeMap<Port, Value>) -> Self {
        let drivers: Vec<_> = network
            .drivers
            .iter()
            .map(|p| drives.get(p).copied())
            .collect();
        let bits = (0..network.bit_drivers.len())
            .map(|bit| resolve_bit(network, &drivers, bit))
            .collect();
        Self {
            drivers,
            bits,
            dirty_bits: WorkSet::new(network.bit_drivers.len()),
            dirty_nets: WorkSet::new(network.nets.len()),
        }
    }
    // Fresh snapshot resolutions have empty dirty queues.
    pub(crate) fn buffer_bytes(&self) -> usize {
        self.drivers.capacity() * size_of::<Option<Value>>()
            + self.bits.capacity() * size_of::<Bit>()
            + self.dirty_bits.buffer_bytes()
            + self.dirty_nets.buffer_bytes()
    }
    pub fn drive(&self, driver: usize) -> Option<Value> {
        self.drivers[driver]
    }
    pub fn values(&self, network: &Network) -> Vec<Value> {
        (0..network.nets.len())
            .map(|n| self.net_value(network, n))
            .collect()
    }
    fn net_value(&self, network: &Network, net: usize) -> Value {
        let net = &network.nets[net];
        if net.mismatch {
            Value::filled(net.width, Bit::Unknown)
        } else {
            Value::from_bits(net.bits.iter().map(|bit| self.bits[*bit]))
        }
    }
    /// Apply the entire driver batch before resolving any bit, including shared buses.
    /// `None` removes a driver; an all-X value releases it while retaining its width.
    pub fn update(
        &mut self,
        network: &Network,
        updates: impl IntoIterator<Item = (Port, Option<Value>)>,
        values: &mut [Value],
        changed: &mut WorkSet,
    ) {
        changed.clear();
        self.dirty_bits.clear();
        self.dirty_nets.clear();
        for (port, value) in updates {
            let Some(&driver) = network.driver_indices.get(&port) else {
                continue;
            };
            if self.drivers[driver] == value {
                continue;
            }
            self.drivers[driver] = value;
            for bit in &network.driver_bits[driver] {
                self.dirty_bits.insert(*bit);
            }
        }
        self.resolve_dirty(network, values, changed);
    }

    /// The sparse queue supplies at most one final write per driver. Direct
    /// buses have no shared bits, so their word is authoritative until the
    /// canonical bit cache is rebuilt. All shared writes precede resolution.
    pub fn update_indexed(
        &mut self,
        network: &Network,
        updates: impl Iterator<Item = (usize, Route, Value)>,
        values: &mut [Value],
        changed: &mut WorkSet,
    ) {
        use crate::packed::Packed;
        changed.clear();
        self.dirty_bits.clear();
        self.dirty_nets.clear();
        // Consume the mapped writes directly, without materializing an
        // optional (driver, route, bus) tuple for each iterator step.
        updates.for_each(|(driver, route, value)| {
            let net = match route {
                Route::Direct { net: n, width } => {
                    self.drivers[driver] = Some(value);
                    let value = if value.width() == width {
                        value
                    } else {
                        Value::from_bits((0..width).map(|i| value.bit(i)))
                    };
                    if values[n] != value {
                        values[n] = value;
                        changed.insert(n);
                    }
                    return;
                }
                Route::Shared(n) => &network.nets[n],
            };
            let old = self.drivers[driver].replace(value);
            if net.mismatch {
                return;
            }
            if let Some(old) = old
                && old.width() == net.width
                && value.width() == net.width
            {
                let mut mask = Packed::from(old).difference(value.into());
                while mask != 0 {
                    self.dirty_bits
                        .insert(net.bits[mask.trailing_zeros() as usize]);
                    mask &= mask - 1;
                }
            } else {
                for &bit in &net.bits {
                    self.dirty_bits.insert(bit);
                }
            }
        });
        self.resolve_dirty(network, values, changed);
    }

    fn resolve_dirty(&mut self, network: &Network, values: &mut [Value], changed: &mut WorkSet) {
        for &bit in &self.dirty_bits.items {
            let value = resolve_bit(network, &self.drivers, bit);
            if self.bits[bit] != value {
                self.bits[bit] = value;
                for net in &network.bit_nets[bit] {
                    self.dirty_nets.insert(*net);
                }
            }
        }
        for &net in &self.dirty_nets.items {
            let value = self.net_value(network, net);
            if values[net] != value {
                values[net] = value;
                changed.insert(net);
            }
        }
    }
}
fn resolve_bit(network: &Network, values: &[Option<Value>], bit: usize) -> Bit {
    network.resolve_bit_with(bit, |driver, index| {
        values[driver].map_or(Bit::Unknown, |v| v.bit(index))
    })
}

impl Network {
    fn resolve_bit_with(&self, bit: usize, read: impl Fn(usize, u8) -> Bit) -> Bit {
        let driven = self.bit_drivers[bit]
            .iter()
            .map(|&(driver, index)| read(driver, index))
            .fold(Bit::Unknown, merge);
        if driven == Bit::Unknown {
            self.bit_pulls[bit]
        } else {
            driven
        }
    }

    pub(crate) fn mark_driver_nets(&self, driver: usize, dirty: &mut WorkSet) {
        for &bit in &self.driver_bits[driver] {
            for &net in &self.bit_nets[bit] {
                dirty.insert_if_present(net);
            }
        }
    }

    pub(crate) fn projected_value(&self, net: usize, read: impl Fn(usize, u8) -> Bit) -> Value {
        Value::from_bits(
            self.nets[net]
                .bits
                .iter()
                .map(|&bit| self.resolve_bit_with(bit, &read)),
        )
    }

    /// A parent needs one problem per affected net, without the child's
    /// target lists or a persistent copy of every resolved bus.
    pub fn projected_problems(
        &self,
        read: impl Fn(usize, u8) -> Bit,
    ) -> impl Iterator<Item = Problem> {
        self.nets.iter().filter_map(move |net| {
            if net.mismatch {
                Some(Problem::WidthMismatch)
            } else {
                net.bits
                    .iter()
                    .any(|&bit| self.resolve_bit_with(bit, &read) == Bit::Error)
                    .then_some(Problem::ErrorSignal)
            }
        })
    }

    pub(super) fn index_dependencies(&mut self) {
        self.driver_indices = self
            .drivers
            .iter()
            .copied()
            .enumerate()
            .map(|(i, p)| (p, i))
            .collect();
        self.driver_bits = vec![vec![]; self.drivers.len()];
        self.bit_nets = vec![vec![]; self.bit_drivers.len()];
        for (bit, drivers) in self.bit_drivers.iter().enumerate() {
            for (driver, _) in drivers {
                self.driver_bits[*driver].push(bit);
            }
        }
        for bits in &mut self.driver_bits {
            bits.dedup();
        }
        for (index, net) in self.nets.iter().enumerate().filter(|(_, n)| !n.mismatch) {
            for bit in &net.bits {
                self.bit_nets[*bit].push(index);
            }
        }
        for nets in &mut self.bit_nets {
            nets.dedup();
        }
    }
}
