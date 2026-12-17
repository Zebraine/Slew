use super::*;
use logisim_core::{Component, Kind, MemoryRole, Point};
pub(super) fn draw(
    p: &Painter,
    canvas: &Viewport,
    c: &Component,
    color: Rgba8,
    simulation: Option<&SimulationView>,
) {
    let at = |x, y| canvas.screen(c.position + Point::new(x, y));
    let z = canvas.camera.zoom;
    p.rect(
        RectF::from_min_max(at(-140, -40), at(0, 40)),
        3.0 * z,
        p.palette.chrome,
        Stroke::new(1.6, color),
        Placement::Inside,
    );
    let text = |x, y, align, label: String, size| {
        p.text(at(x, y), align, label, Font::monospace(size * z), color);
    };
    text(
        -70,
        -32,
        Align::Center,
        format!("{} {} × {}", c.kind.name(), c.memory_capacity(), c.bits),
        7.0,
    );
    let contents = if c.kind == Kind::Rom {
        Some(&c.memory.contents)
    } else {
        simulation.and_then(|s| s.memories.get(&c.id))
    };
    let address = simulation
        .and_then(|s| s.ports.get(&(c.id, 1)))
        .and_then(|s| u32::from_str_radix(&s.binary, 2).ok())
        .unwrap_or(0);
    let start = (address / 4) * 4;
    for row in 0..4 {
        let a = start + row;
        if a >= c.memory_capacity() {
            break;
        }
        let y = -18 + row as i32 * 11;
        if a == address {
            p.rect_filled(
                RectF::from_min_max(at(-125, y - 5), at(-15, y + 5)),
                1.0,
                p.accent.selected,
            );
        }
        text(
            -120,
            y,
            Align::LeftCenter,
            format!(
                "{:0width$X}",
                a,
                width = c.memory.address_bits.div_ceil(4) as usize
            ),
            7.0,
        );
        let word = contents.map_or(0, |words| words.get(a));
        let word_color = if c.kind == Kind::Ram && contents.is_some() {
            p.signal_text(crate::SignalTone::word(c.bits, word))
        } else {
            color
        };
        p.text(
            at(-20, y),
            Align::RightCenter,
            format!("{:0width$X}", word, width = c.bits.div_ceil(4) as usize),
            Font::monospace(7.0 * z),
            word_color,
        );
    }
    for port in c.memory_terminals() {
        use MemoryRole::*;
        let label = match port.role {
            Data => "D",
            Address => "A",
            Input => "D",
            Select => {
                if c.memory.select_high {
                    "CS"
                } else {
                    "/CS"
                }
            }
            Load => "LD",
            Store => "ST",
            Clear => "CLR",
            Clock => "",
        };
        let x = port.offset.x.clamp(-135, -5);
        let y = port.offset.y.clamp(-35, 34);
        text(x, y, Align::Center, label.into(), 5.0);
        if port.role == Clock {
            p.add(DrawOp::line(
                vec![at(x - 4, 40), at(x, 35), at(x + 4, 40)],
                Stroke::new(1.3, color),
            ));
        }
    }
}
