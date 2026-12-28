//! Read-only dependencies from the same canonical bits used by signal resolution.
use super::{Network, Port};
use crate::Bit;

impl Network {
    /// Borrow committed topology directly, including every local alias of one bit.
    pub(crate) fn logical_net(&self, index: usize) -> super::LogicalNet<'_> {
        let n = &self.nets[index];
        super::LogicalNet {
            ports: &n.ports,
            wires: &n.wires,
            bit_ids: &n.bits,
            mismatch: n.mismatch,
            network: self,
        }
    }
    pub(crate) fn alias_ports(&self, group: usize) -> impl Iterator<Item = (Port, u8)> + '_ {
        self.bit_nets[group].iter().flat_map(move |&net| {
            let n = &self.nets[net];
            n.bits
                .iter()
                .enumerate()
                .filter(move |&(_, &id)| id == group)
                .flat_map(|(i, _)| n.ports.iter().map(move |&p| (p, i as u8)))
        })
    }

    /// Destination bit, source driver port, and source bit, including splitter aliases.
    /// Multiple sources must remain distinct even when they belong to one component.
    pub(crate) fn port_sources(&self, port: Port) -> impl Iterator<Item = (u8, Port, u8)> + '_ {
        self.nets[self.ports[&port]]
            .bits
            .iter()
            .enumerate()
            .flat_map(move |(bit, group)| {
                self.bit_drivers[*group]
                    .iter()
                    .map(move |(driver, source)| (bit as u8, self.drivers[*driver], *source))
            })
    }

    pub(crate) fn port_pulls(&self, port: Port) -> impl Iterator<Item = Bit> + '_ {
        self.nets[self.ports[&port]]
            .bits
            .iter()
            .map(|bit| self.bit_pulls[*bit])
    }
}
