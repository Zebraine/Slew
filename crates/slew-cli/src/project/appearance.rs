//! Symbol geometry and the optional rectangular package shared with set_appearance.
use super::{interface_port, point};
use serde_json::{Value, json};
use slew_core::{
    Appearance, Facing, Geometry, Interface, InterfacePort, Point, PortRole, TextAnchor,
};

pub(super) fn describe(interface: &Interface, circuit: &mut Value) {
    let bounds = [point(interface.min), point(interface.max)];
    let size = interface.max - interface.min;
    circuit["interface_bounds"] = json!(bounds);
    circuit["interface_size"] = json!(point(size));

    let art = interface.appearance.as_ref();
    let facing = art.map_or(Facing::East, |a| a.facing);
    let anchor = art.map_or(Point::ZERO, |a| a.anchor);
    // Offsets are east-normalized. Positions and exit sides use drawing coordinates.
    let drawing = art.map_or((Point::ZERO, size), Appearance::bounds);
    let mut symbol = json!({
        "custom": art.is_some(), "bounds": bounds, "size": point(size),
        "anchor": point(anchor), "facing": facing.name(), "facing_key":facing,
        "shape_count": art.map_or(0, |a| a.shapes.len()),
    });
    symbol["ports"] = interface
        .ports
        .iter()
        .map(|port| {
            let position = match art {
                Some(a) => a
                    .ports
                    .get(&port.pin)
                    .copied()
                    .unwrap_or_else(|| anchor + facing.transform(port.offset)),
                None => port.offset - interface.min,
            };
            let role = if port.output {
                PortRole::Output
            } else {
                PortRole::Input
            };
            let mut data = interface_port(port);
            data["position"] = json!(point(position));
            data["side"] = json!(role.nearest_side(position, drawing, facing));
            data
        })
        .collect();
    if let Some(art) = art {
        describe_package(art, &interface.ports, drawing, &mut symbol);
    }
    circuit["appearance"] = symbol;
}

pub(super) fn text_baseline(y: i32, pixels: i32, height: i32) -> i32 {
    // Imported rectangles can be shorter than a single line of text.
    (y + pixels / 2 - 1).max(pixels).min(height - 3)
}

fn describe_package(
    art: &Appearance,
    ports: &[InterfacePort],
    (min, size): (Point, Point),
    symbol: &mut Value,
) {
    // Only an outer rectangle starting at the drawing origin defines a reusable box.
    if min != Point::ZERO {
        return;
    }
    let Some(rect) = art.shapes.iter().find(|shape| {
        matches!(shape.geometry, Geometry::Rect { .. }) && shape.geometry.bounds() == (min, size)
    }) else {
        return;
    };
    symbol["width"] = size.x.into();
    symbol["height"] = size.y.into();
    if let Some(fill) = rect.paint.fill {
        symbol["fill"] = json!(fill);
    }
    if let Some(stroke) = rect.paint.stroke {
        symbol["stroke"] = json!(stroke);
    }

    let mut labels = Vec::new();
    let mut other_artwork = false;
    for shape in &art.shapes {
        if shape.id == rect.id {
            continue;
        }
        match &shape.geometry {
            Geometry::Text {
                at,
                text,
                font,
                anchor: TextAnchor::Middle,
            } if font.bold
                && at.x == size.x / 2
                && at.y == text_baseline(size.y / 2, font.size.into(), size.y) =>
            {
                symbol["title"] = json!(text);
            }
            Geometry::Text { text, font, .. } if !font.bold => labels.push(text.as_str()),
            _ => other_artwork = true,
        }
    }
    if other_artwork {
        return;
    }
    // Empty Pin names produce no text, so they cannot reveal the label setting.
    let mut names: Vec<_> = ports
        .iter()
        .map(|p| p.label.as_str())
        .filter(|s| !s.is_empty())
        .collect();
    if !names.is_empty() {
        labels.sort_unstable();
        names.sort_unstable();
        if labels.is_empty() || labels == names {
            symbol["pin_labels"] = (!labels.is_empty()).into();
        }
    }
}
