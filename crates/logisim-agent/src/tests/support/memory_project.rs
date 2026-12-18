use logisim_core::{Component, Kind, MemoryInterface, Point, Project};

pub fn native(mut p: Project) -> Vec<u8> {
    logisim_file::native::IdentityAssignments::default()
        .complete(&mut p)
        .unwrap();
    logisim_file::serialize_native(&p).unwrap()
}

pub fn memory_project() -> Vec<u8> {
    let mut p = Project::default();
    let child = p.add("Bank".into()).unwrap();
    let cell = &mut p.circuit_mut(child).unwrap().circuit;
    let mut ram = Component::new(Kind::Ram, Point::new(200, 100));
    ram.label = "Data".into();
    ram.bits = 8;
    ram.memory.interface = MemoryInterface::Separate;
    let mut address = Component::new(Kind::Constant, ram.ports()[1]);
    address.bits = ram.memory.address_bits;
    address.constant = 0;
    let mut probe = Component::new(Kind::Probe, ram.ports()[0]);
    probe.label = "Output".into();
    cell.add_component(ram);
    cell.add_component(address);
    cell.add_component(probe);
    let mut rom = Component::new(Kind::Rom, Point::new(400, 100));
    rom.label = "Code".into();
    rom.bits = 8;
    rom.memory.contents.set(2, 0x81);
    cell.add_component(rom);
    let mut clock = Component::new(Kind::Clock, Point::new(0, 0));
    clock.label = "Clk".into();
    cell.add_component(clock);
    for (label, x) in [("Left", 100), ("Right", 300)] {
        let mut instance = p.instance(child, Point::new(x, 300)).unwrap();
        instance.label = label.into();
        p.main_circuit_mut().circuit.add_component(instance);
    }
    native(p)
}
