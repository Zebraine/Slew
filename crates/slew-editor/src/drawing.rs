//! Circuit scene generation. Frontends supply a viewport, palette and text metrics.
mod arithmetic;
mod artwork;
mod bus;
mod cache;
mod connectivity;
mod frame;
pub mod icons;
mod io;
mod latches;
mod memory;
mod overlays;
mod painter;
mod parity;
mod pla;
mod plexers;
mod plugins;
mod sequential;
mod static_text;
pub use static_text::{StaticText, static_labels};
mod terminal;
pub mod thumbnails;
mod transistors;

use crate::{
    Font, PointF, RectF, Rgba8, SimulationView, Vec2F,
    bounds::{bounds, half_height, local, pin_width, probe_width, text_origin, text_width},
    i18n::tr,
    scene::*,
    tf,
};
pub use cache::CircuitCache;
pub use overlays::{
    CanvasCursor, HoverFeedback, appearance, appearance_ink, background, feedback, overlays,
    overlays_indexed,
};
use painter::Label;
pub use painter::{ArtworkContrast, Painter, Viewport};
pub use plugins::image_op;
use slew_core::{Circuit, Component, Extension, Facing, Gate, Id, Kind, Point, Radix};
use std::collections::BTreeSet;

fn vec2(x: f32, y: f32) -> Vec2F {
    Vec2F::new(x, y)
}

pub fn dash_pattern(tone: crate::SignalTone) -> Option<DashPattern> {
    match tone {
        crate::SignalTone::Error => Some(DashPattern::Error),
        crate::SignalTone::WidthMismatch => Some(DashPattern::WidthMismatch),
        _ => None,
    }
}
/// Paint frame underlays, wires and their values, junctions and component bodies in document order.
/// Live labels, ports and selection marks follow each body. Call [background()]
/// before this pass and [overlays()] afterwards for the interactive editor.
/// Use a separate [CircuitCache] for each measurement backend.
pub fn circuit(
    p: &Painter,
    canvas: &Viewport,
    circuit: &Circuit,
    selection: &BTreeSet<Id>,
    simulation: &SimulationView,
    cache: &mut CircuitCache,
    display: crate::settings::EditorDisplay,
) {
    let empty = BTreeSet::new();
    let selection = if p.policy.include_selection {
        selection
    } else {
        &empty
    };
    cache.synchronize(circuit, selection);
    paint_circuit(p, canvas, circuit, selection, simulation, cache, display);
}

/// Paint the editor working copy without comparing document contents per frame.
pub fn editor_circuit(
    p: &Painter,
    canvas: &Viewport,
    editor: &crate::Editor<impl crate::editor::ProjectObserver>,
    cache: &mut CircuitCache,
) {
    let session = &editor.session;
    let empty = BTreeSet::new();
    let selection = if p.policy.include_selection {
        &session.selection
    } else {
        &empty
    };
    cache.synchronize_revision(
        &session.circuit,
        session.context.active,
        session.circuit_revision(),
        selection,
    );
    paint_circuit(
        p,
        canvas,
        &session.circuit,
        selection,
        &editor.simulation.view,
        cache,
        editor.display,
    );
    if !cache.visible_frames.is_empty() {
        let mut badges = editor.frame_badges.borrow_mut();
        let view = (canvas.camera.zoom, p.pixels_per_point, p.compact);
        if badges.revision != session.circuit_revision() || badges.view != view {
            badges.revision = session.circuit_revision();
            badges.view = view;
            badges.bounds.clear();
        }
        for &i in &cache.visible_frames {
            let c = &session.circuit.components[i];
            if !c.label.is_empty() {
                badges.bounds.entry(c.id).or_insert_with(|| {
                    frame::badge(p, canvas, c, Rgba8::WHITE).map_or(RectF::EMPTY, |(r, _)| {
                        RectF::from_min_max(
                            canvas.world(r.min).to_point(),
                            canvas.world(r.max).to_point(),
                        )
                    })
                });
            }
        }
    }
}

fn paint_circuit(
    p: &Painter,
    canvas: &Viewport,
    circuit: &Circuit,
    selection: &BTreeSet<Id>,
    simulation: &SimulationView,
    cache: &mut CircuitCache,
    display: crate::settings::EditorDisplay,
) {
    p.sink.begin_geometry(cache.working_generation());
    let captured = p.policy.state == StateProjection::Captured;
    let accent = p.accent.base;
    let paint = p.palette;
    let contrast = ArtworkContrast::new(&paint, p.pixels_per_point, display.dark_artwork_contrast);
    cache.prepare_view(p, contrast.is_some());
    let clip = p.clip_rect().expand(24.0 + 2.0 / p.pixels_per_point);
    let world = RectF::from_min_max(
        canvas.world(clip.min).to_point(),
        canvas.world(clip.max).to_point(),
    );
    cache.query(world, circuit);
    let palette = p.signals;
    let ink = ComponentInk {
        simulation: Some(simulation),
        contrast,
        show_live_values: display.show_live_values,
    };
    for i in 0..cache.visible_frames.len() {
        let index = cache.visible_frames[i];
        cache.component(index, p, canvas, &circuit.components[index], ink);
    }
    let badges = &mut cache.badges;
    badges.clear();
    for &index in &cache.visible_wires {
        let w = &circuit.wires[index];
        let selected = selection.contains(&w.id);
        let segment = [canvas.screen(w.a), canvas.screen(w.b)];
        if !RectF::from_points(segment[0], segment[1])
            .expand(4.0)
            .intersects(p.clip_rect())
        {
            continue;
        }
        let highlighted = selected || (display.highlight_net && cache.selected_net.contains(&w.id));
        if highlighted {
            p.line_segment(
                segment,
                Stroke::new(
                    if selected { 7.0 } else { 5.0 },
                    accent.opacity(if selected { 0.25 } else { 0.12 }),
                ),
            );
        }
        let style = simulation.wires.style(&w.id);
        let tone = style.filter(|_| captured).map(|s| s.0);
        let bus = style.is_some_and(|s| s.1);
        p.sink.begin_live(LiveInk::Wire {
            id: w.id,
            highlighted,
        });
        let ink = tone.map_or(paint.ink, |t| palette.ink(t));
        let (stroke, halo) = wire_strokes(tone, bus, ink, highlighted);
        if let Some(halo) = halo {
            p.line_segment(segment, halo);
        }
        if let Some(dash) = tone.and_then(dash_pattern) {
            let clip = p.clip_rect().expand(6.0);
            let visible = segment.map(|point| clip.clamp(point));
            p.line_segment(
                visible,
                Stroke {
                    dash: Some(dash),
                    ..stroke
                },
            );
        } else {
            p.line_segment(segment, stroke);
        }
        p.sink.end_live();
        if captured
            && display.show_live_values
            && display.show_wire_values
            && bus
            && (highlighted
                || (canvas.camera.zoom >= 0.8 && segment[0].distance(segment[1]) >= 96.0))
            && let Some(value) = simulation.wires.get(&w.id)
        {
            p.sink.begin_live(LiveInk::Badge { id: w.id, segment });
            wire_badge(p, segment, value, badges);
            p.sink.end_live();
        }
        if selected {
            for endpoint in [w.a, w.b] {
                p.rect_filled(
                    RectF::from_center_size(canvas.screen(endpoint), vec2(6.0, 6.0)),
                    1.,
                    accent,
                );
            }
        }
    }
    if display.show_connection_markers {
        let marker_clip = p.clip_rect().expand(3.0);
        for &index in &cache.visible_markers {
            let (point, wire) = cache.markers[index];
            let screen = canvas.screen(point);
            if !marker_clip.contains(screen) {
                continue;
            }
            let color = wire
                .filter(|_| captured)
                .and_then(|id| simulation.wires.style(&id))
                .map_or(paint.ink, |s| palette.ink(s.0));
            if let Some(id) = wire {
                p.sink.begin_live(LiveInk::Junction(id));
            }
            p.connection(screen, 3.0, color);
            if wire.is_some() {
                p.sink.end_live();
            }
        }
    }
    for i in 0..cache.visible_bodies.len() {
        let index = cache.visible_bodies[i];
        let c = &circuit.components[index];
        cache.component(index, p, canvas, c, ink);
    }
}
/// The core and optional underlay use the same style during retained replay.
pub fn wire_strokes(
    tone: Option<crate::SignalTone>,
    bus: bool,
    ink: Rgba8,
    highlighted: bool,
) -> (Stroke, Option<Stroke>) {
    let high = tone == Some(crate::SignalTone::High);
    // Keep a full-coverage core inside the light halo at 1x DPI.
    let width = if bus {
        3.
    } else if high {
        2.
    } else {
        1.8
    };
    (
        Stroke::new(width, ink),
        (high && !highlighted).then(|| Stroke::new(width + 2.5, ink.opacity(0.13))),
    )
}

/// Draw candidates in wire order, sharing the occupied rectangles across the pass.
pub fn wire_badge(
    p: &Painter,
    segment: [PointF; 2],
    value: &crate::SignalView,
    badges: &mut Vec<RectF>,
) {
    let paint = p.palette;
    let palette = p.signals;
    let midpoint = segment[0].lerp(segment[1], 0.5);
    let value_color = match paint.mode {
        crate::ThemeMode::Light => palette.text_ink(value.tone),
        crate::ThemeMode::Dark => paint.ink,
    };
    let label = TextOp::new(
        midpoint,
        Align::Center,
        value.text.clone(),
        Font::monospace(12.),
        value_color,
    );
    let size = p.measure(&label).size;
    let badge = RectF::from_center_size(midpoint, size + vec2(8.0, 4.0));
    if segment[0].distance(segment[1]) >= badge.width() + 12.0
        && p.clip_rect().contains_rect(badge)
        && !badges
            .iter()
            .any(|r: &RectF| r.intersects(badge.expand(4.0)))
    {
        p.rect(
            badge,
            4.,
            paint.surface,
            Stroke::new(1.0, paint.border_strong),
            Placement::Inside,
        );
        p.add(DrawOp::Text(label));
        badges.push(badge);
    }
}

pub fn component(
    p: &Painter,
    canvas: &Viewport,
    c: &Component,
    selected: bool,
    ghost: bool,
    simulation: Option<&SimulationView>,
    contrast: Option<ArtworkContrast>,
) {
    component_with_ports(
        p,
        canvas,
        (c, &c.ports(), None),
        ComponentStyle::Canvas { selected, ghost },
        ComponentInk {
            simulation,
            contrast,
            show_live_values: true,
        },
    );
}

/// Draw a monochrome catalogue miniature with small, screen-space port markers.
pub fn component_icon(p: &Painter, canvas: &Viewport, c: &Component, ink: Rgba8) {
    component_with_ports(
        p,
        canvas,
        (c, &c.ports(), None),
        ComponentStyle::Icon(ink),
        ComponentInk {
            simulation: None,
            contrast: None,
            show_live_values: true,
        },
    );
}

enum ComponentStyle {
    Canvas { selected: bool, ghost: bool },
    Icon(Rgba8),
}

#[derive(Clone, Copy)]
struct ComponentInk<'a> {
    simulation: Option<&'a SimulationView>,
    contrast: Option<ArtworkContrast>,
    show_live_values: bool,
}

fn component_with_ports(
    p: &Painter,
    canvas: &Viewport,
    (c, ports, index): (&Component, &[Point], Option<usize>),
    style: ComponentStyle,
    mut ink: ComponentInk<'_>,
) {
    if p.policy.state == StateProjection::Neutral {
        ink.simulation = None;
        ink.show_live_values = false;
    }
    let (selected, ghost, icon_ink, port_radius) = match style {
        ComponentStyle::Canvas { selected, ghost } => {
            (selected && p.policy.include_selection, ghost, None, 2.6)
        }
        ComponentStyle::Icon(ink) => (false, false, Some(ink), 1.0),
    };
    ink.contrast = ink
        .contrast
        .filter(|_| !selected && !ghost && icon_ink.is_none());
    let paint = p.palette;
    let accent = p.accent.base;
    let color = if let Some(ink) = icon_ink {
        ink
    } else if ghost {
        accent.opacity(0.45)
    } else if c.kind == Kind::Frame {
        let [r, g, b] = c.color;
        Rgba8::new(r, g, b, c.color_alpha)
    } else {
        paint.component_ink(c.color, c.color_alpha)
    };
    let position = canvas.screen(c.position);
    let retain = icon_ink.is_none()
        && !ghost
        && !selected
        && cache::static_extent(c)
        && !(c.kind.is_annotation() && p.compact.is_some());
    if retain && let Some(r) = p.sink.reuse_body(c.id, position) {
        if let Some(bounds) = p.measuring.get() {
            p.measuring.set(Some(bounds.union(r)));
        }
    } else {
        let live = index.filter(|_| !cache::static_extent(c));
        if let Some(index) = live {
            let value_em = matches!(c.kind, Kind::Probe | Kind::Pin).then_some(value_em(canvas));
            p.sink.begin_live(LiveInk::Component { index, value_em });
        }
        if let Some(ink) = icon_ink
            && c.kind == Kind::Plugin
        {
            plugins::draw_icon(p, canvas, c, ink);
        } else {
            body(p, canvas, c, ghost, ink, color);
        }
        if live.is_some() {
            p.sink.end_live();
        }
        if retain {
            p.sink.finish_body(c.id, position);
        }
    }
    let port_ink = icon_ink.unwrap_or(match paint.mode {
        crate::ThemeMode::Light => accent,
        crate::ThemeMode::Dark => paint.ink,
    });
    let live_contacts = index.is_some();
    for (index, &port) in ports.iter().enumerate() {
        if live_contacts {
            p.sink.begin_live(LiveInk::Port(c.id, index));
        }
        let signal = ink.simulation.and_then(|s| s.ports.style(&(c.id, index)));
        p.connection(
            canvas.screen(port),
            port_radius,
            if ghost {
                color
            } else {
                signal.map_or(port_ink, |s| p.signal(s.0))
            },
        );
        if live_contacts {
            p.sink.end_live();
        }
    }
    if selected && c.kind == Kind::Frame {
        p.rect_stroke(
            frame::rect(canvas, c).expand(2.),
            0.,
            Stroke::new(1.5, accent),
            Placement::Outside,
        );
    } else if selected {
        let b = bounds(c);
        let r = RectF::from_min_max(
            canvas.screen_vec(b.min.to_vec()),
            canvas.screen_vec(b.max.to_vec()),
        )
        .expand(5.0);
        p.rect_stroke(
            r,
            2.,
            Stroke::new(1.0, accent.opacity(0.65)),
            Placement::Outside,
        );
        for at in [
            r.left_top(),
            r.right_top(),
            r.left_bottom(),
            r.right_bottom(),
        ] {
            p.rect_filled(RectF::from_center_size(at, vec2(5.0, 5.0)), 1., accent);
        }
    }
}

/// Repaint just the runtime-dependent body at a recorded document index.
/// Selection outlines and port contacts occupy separate retained slots.
pub fn live_body(
    p: &Painter,
    canvas: &Viewport,
    editor: &crate::Editor<impl crate::editor::ProjectObserver>,
    index: usize,
    contrast: Option<ArtworkContrast>,
) {
    let c = &editor.session.circuit.components[index];
    body(
        p,
        canvas,
        c,
        false,
        ComponentInk {
            simulation: Some(&editor.simulation.view),
            contrast: contrast.filter(|_| !editor.session.selection.contains(&c.id)),
            show_live_values: editor.display.show_live_values,
        },
        p.palette.component_ink(c.color, c.color_alpha),
    );
}

fn value_em(canvas: &Viewport) -> f32 {
    12. * canvas.camera.zoom
}

fn body(
    p: &Painter,
    canvas: &Viewport,
    c: &Component,
    ghost: bool,
    ink: ComponentInk<'_>,
    color: Rgba8,
) {
    body_graphics(p, canvas, c, ghost, ink, color);
    if c.kind != Kind::Frame {
        component_labels(c, canvas, color, p.compact, |_, op| p.add(DrawOp::Text(op)));
    }
}

fn body_graphics(
    p: &Painter,
    canvas: &Viewport,
    c: &Component,
    ghost: bool,
    ComponentInk {
        simulation,
        contrast,
        show_live_values,
    }: ComponentInk<'_>,
    color: Rgba8,
) {
    let paint = p.palette;
    // Hit bounds include empty space and ports; only actual closed bodies get a fill.
    let fill = if ghost {
        Rgba8::TRANSPARENT
    } else {
        paint.surface
    };
    let stroke = Stroke::new(1.7, color);
    let scale_x = if matches!(c.kind, Kind::Gate(_)) {
        c.gate_depth() as f32 / 60.0
    } else {
        1.0
    };
    let at = |x, y| canvas.screen_vec(local(c, vec2(x * scale_x, y)));
    let path = |points: Vec<Vec2F>, closed| {
        let points: Vec<_> = points.into_iter().map(|v| at(v.x, v.y)).collect();
        if closed {
            artwork::fill_polygon(p, &points, fill);
        }
        p.add(if closed {
            DrawOp::closed_line(points, stroke)
        } else {
            DrawOp::line(points, stroke)
        });
    };
    let body_text = |at: PointF, text: String, color: Rgba8| {
        p.add(DrawOp::Text(TextOp {
            rotation: Rotation::vertical(c.facing),
            ..TextOp::new(
                at,
                Align::Center,
                text,
                Font::monospace(value_em(canvas)),
                color,
            )
        }));
    };
    match c.kind {
        Kind::Plugin => plugins::draw(p, canvas, c, simulation, ghost, contrast),
        Kind::Transistor | Kind::TransmissionGate => transistors::draw(p, canvas, c, color, fill),
        Kind::ControlledBuffer | Kind::ControlledInverter | Kind::PullResistor => {
            bus::draw(p, canvas, c, color, fill)
        }
        Kind::Button
        | Kind::Switch
        | Kind::DipSwitch
        | Kind::Slider
        | Kind::Joystick
        | Kind::Keyboard
        | Kind::Tty
        | Kind::Led
        | Kind::SevenSegment
        | Kind::RgbLed
        | Kind::DotMatrix
        | Kind::HexDisplay => io::draw(p, canvas, c, color, simulation),
        Kind::Rom | Kind::Ram => memory::draw(p, canvas, c, color, simulation),
        Kind::PlaRom => pla::draw(p, canvas, c, color),
        Kind::Plexer(_) => plexers::draw(p, canvas, c, color),
        Kind::Arithmetic(_) => arithmetic::draw(p, canvas, c, color),
        Kind::Latch(_) => latches::draw(p, canvas, c, color, simulation),
        Kind::Clock
        | Kind::FlipFlop(_)
        | Kind::Register
        | Kind::Counter
        | Kind::ShiftRegister
        | Kind::Random => sequential::draw(p, canvas, c, color, simulation),
        Kind::Subcircuit(_) => {
            if let Some(appearance) = &c.interface.appearance {
                for shape in &appearance.shapes {
                    artwork::paint(
                        p,
                        canvas,
                        shape,
                        |v| {
                            local(
                                c,
                                artwork::rotate(
                                    appearance.facing.inverse(),
                                    v - artwork::vector(appearance.anchor),
                                ),
                            )
                        },
                        Rotation::facing(c.facing)
                            .then(Rotation::facing(appearance.facing.inverse())),
                        contrast,
                    );
                }
            } else {
                let a = c.interface.min;
                let rect = bounds(c);
                let screen = RectF::from_min_max(
                    canvas.screen_vec(rect.min.to_vec()),
                    canvas.screen_vec(rect.max.to_vec()),
                );
                p.rect(screen, 4.0, paint.chrome, stroke, Placement::Inside);
                path(
                    vec![
                        vec2(a.x as f32 + 4.0, a.y as f32 + 3.0),
                        vec2(a.x as f32 + 4.0, a.y as f32 + 7.0),
                        vec2(a.x as f32 + 8.0, a.y as f32 + 7.0),
                    ],
                    false,
                );
            }
            let label = &c.interface.label;
            if !label.text.is_empty() {
                let center =
                    (artwork::vector(c.interface.min) + artwork::vector(c.interface.max)) * 0.5;
                Label {
                    text: &label.text,
                    font: &label.font,
                    color: Rgba8::from_rgb(label.color[0], label.color[1], label.color[2]),
                    zoom: canvas.camera.zoom,
                    rotation: Rotation::facing(c.facing).then(Rotation::facing(label.up.next())),
                }
                .paint(p, canvas.screen_vec(local(c, center)), Align::Center);
            }
        }
        Kind::Parity(_) => parity::draw(p, canvas, c, color, fill),
        Kind::Gate(gate) => {
            let h = half_height(c);
            match gate {
                Gate::Not | Gate::Buffer => path(
                    vec![vec2(-50.0, -h), vec2(-10.0, 0.0), vec2(-50.0, h)],
                    true,
                ),
                Gate::And | Gate::Nand => {
                    let mut points = vec![vec2(-50.0, -h)];
                    for step in 0..=24 {
                        let angle = -std::f32::consts::FRAC_PI_2
                            + step as f32 * std::f32::consts::PI / 24.0;
                        points.push(vec2(-30.0 + 20.0 * angle.cos(), h * angle.sin()));
                    }
                    points.push(vec2(-50.0, h));
                    path(points, true);
                }
                Gate::Or | Gate::Nor | Gate::Xor | Gate::Xnor => {
                    let mut points = vec![];
                    for step in 0..=20 {
                        let t = step as f32 / 20.0;
                        points.push(vec2(-52.0 + 42.0 * t, -h * (1.0 - t * t)));
                    }
                    for step in 1..=20 {
                        let t = step as f32 / 20.0;
                        points.push(vec2(-10.0 - 42.0 * t, h * (2.0 * t - t * t)));
                    }
                    for step in 1..20 {
                        let t = step as f32 / 20.0;
                        points.push(vec2(
                            -52.0 + 10.0 * (std::f32::consts::PI * t).sin(),
                            h * (1.0 - 2.0 * t),
                        ));
                    }
                    path(points, true);
                    if matches!(gate, Gate::Xor | Gate::Xnor) {
                        path(
                            (0..=20)
                                .map(|i| {
                                    let t = i as f32 / 20.0;
                                    vec2(
                                        -58.0 + 10.0 * (std::f32::consts::PI * t).sin(),
                                        h * (1.0 - 2.0 * t),
                                    )
                                })
                                .collect(),
                            false,
                        );
                    }
                }
            }
            for (index, port) in c.local_ports().into_iter().skip(1).enumerate() {
                let input_x = if matches!(gate, Gate::Or | Gate::Nor | Gate::Xor | Gate::Xnor) {
                    -52.0 + 10.0 * (std::f32::consts::FRAC_PI_2 * port.y as f32 / h).cos()
                } else {
                    -50.0
                };
                p.line_segment(
                    [
                        at(port.x as f32 / scale_x, port.y as f32),
                        at(input_x, port.y as f32),
                    ],
                    stroke,
                );
                if c.gate_negated(index as u8) {
                    p.circle(
                        at((port.x + 5) as f32 / scale_x, port.y as f32),
                        4.5 * canvas.camera.zoom,
                        paint.surface,
                        stroke,
                    );
                }
            }
            if gate.inverted() {
                p.circle(
                    at(-5.0, 0.0),
                    5.0 * scale_x * canvas.camera.zoom,
                    fill,
                    stroke,
                );
            } else {
                p.line_segment([at(-10.0, 0.0), at(0.0, 0.0)], stroke);
            }
        }
        Kind::Constant => {
            let width = pin_width(c);
            path(
                vec![
                    vec2(-width, -11.0),
                    vec2(-5.0, -11.0),
                    vec2(-5.0, 11.0),
                    vec2(-width, 11.0),
                ],
                true,
            );
            p.line_segment([at(-5.0, 0.0), at(0.0, 0.0)], stroke);
            body_text(
                at(-(width + 5.0) / 2.0, 0.0),
                format!("{:X}", c.constant),
                color,
            );
        }
        Kind::Power => {
            p.line_segment([at(0.0, 0.0), at(18.0, 0.0)], stroke);
            path(
                vec![vec2(10.0, -8.0), vec2(18.0, 0.0), vec2(10.0, 8.0)],
                false,
            );
        }
        Kind::Ground => {
            p.line_segment([at(0.0, 0.0), at(9.0, 0.0)], stroke);
            for (x, half) in [(9.0, 9.0), (14.0, 6.0), (19.0, 3.0)] {
                p.line_segment([at(x, -half), at(x, half)], stroke);
            }
        }
        Kind::Probe => {
            let width = probe_width(c);
            path(
                vec![
                    vec2(-width, -20.0),
                    vec2(-6.0, -20.0),
                    vec2(-6.0, 20.0),
                    vec2(-width, 20.0),
                ],
                true,
            );
            p.line_segment([at(-6.0, 0.0), at(0.0, 0.0)], stroke);
            let signal = simulation.and_then(|s| s.ports.get(&(c.id, 0)));
            let text = signal.map_or_else(
                || "—".into(),
                |s| {
                    if c.radix == Radix::Binary && s.binary.len() > 16 {
                        let split = s.binary.len() - 16;
                        format!("{}\n{}", &s.binary[..split], &s.binary[split..])
                    } else {
                        s.text.clone()
                    }
                },
            );
            if p.policy.state == StateProjection::Captured {
                body_text(
                    at(-width / 2.0 - 3.0, 0.0),
                    text,
                    signal.map_or(color, |s| p.signal_text(s.tone)),
                );
            }
        }
        Kind::Splitter => {
            let ports = c.local_ports();
            let first = ports[1].y as f32;
            let last = ports[ports.len() - 1].y as f32;
            p.line_segment([at(0.0, 0.0), at(10.0, 0.0)], stroke);
            // Reversed branch numbering can reverse first/last without changing the stem.
            p.line_segment(
                [
                    at(10.0, first.min(last).min(0.0)),
                    at(10.0, first.max(last).max(0.0)),
                ],
                Stroke::new(3.5, color),
            );
            for port in &ports[1..] {
                p.line_segment([at(10.0, port.y as f32), at(20.0, port.y as f32)], stroke);
            }
            for caption in static_text::splitter_labels(canvas, c, color, &ports) {
                p.add(DrawOp::Text(caption.op));
            }
        }
        Kind::BitExtender => {
            path(
                vec![
                    vec2(-40.0, -20.0),
                    vec2(0.0, -20.0),
                    vec2(0.0, 20.0),
                    vec2(-40.0, 20.0),
                ],
                true,
            );
            p.text(
                at(-20.0, -7.0),
                Align::Center,
                format!("{}→{}", c.input_bits, c.bits),
                Font::monospace(10.0 * canvas.camera.zoom),
                color,
            );
            p.text(
                at(-20.0, 8.0),
                Align::Center,
                tr(c.extension.name()),
                Font::proportional(10.0 * canvas.camera.zoom),
                color,
            );
            if c.extension == Extension::Input {
                p.line_segment([at(-20.0, -20.0), at(-20.0, -15.0)], stroke);
            }
        }
        Kind::Pin => {
            let width = pin_width(c);
            path(
                vec![
                    vec2(-width, -15.0),
                    vec2(-8.0, -15.0),
                    vec2(0.0, 0.0),
                    vec2(-8.0, 15.0),
                    vec2(-width, 15.0),
                ],
                true,
            );
            if show_live_values {
                let signal = simulation.and_then(|s| s.ports.get(&(c.id, 0)));
                let text = simulation
                    .and_then(|s| s.inputs.get(&c.id))
                    .map(|v| v.text())
                    .or_else(|| signal.map(|s| s.text.clone()))
                    .unwrap_or_else(|| if c.output { "OUT".into() } else { "IN".into() });
                let color = signal.map_or(color, |s| p.signal_text(s.tone));
                body_text(at(-width * 0.5 - 3.0, 0.0), text, color);
            }
        }
        Kind::Tunnel => {
            let width = text_width(c) + 22.0;
            let height = (f32::from(c.font.size) * 0.7 + 5.0).max(16.0);
            path(
                vec![
                    vec2(-width, -height),
                    vec2(-9.0, -height),
                    vec2(0.0, 0.0),
                    vec2(-9.0, height),
                    vec2(-width, height),
                ],
                true,
            );
        }
        Kind::Callout => path(
            vec![Vec2F::ZERO, vec2(c.callout.dx as f32, c.callout.dy as f32)],
            false,
        ),
        Kind::BitSlice
        | Kind::ReductionGate
        | Kind::ResetPulse
        | Kind::LedBar
        | Kind::Breakpoint => {
            let rect = bounds(c);
            p.rect(
                RectF::from_min_max(
                    canvas.screen_vec(rect.min.to_vec()),
                    canvas.screen_vec(rect.max.to_vec()),
                ),
                2.,
                fill,
                stroke,
                Placement::Inside,
            );
        }
        Kind::Frame => frame::draw(p, canvas, c, color),
        Kind::Text => {}
    }
}

/// Full-detail document text in world units, using the canvas anchors, font
/// styles and rotations. Skip the localized placeholder for an unnamed tunnel.
pub fn document_labels(c: &Component) -> Vec<(&'static str, TextOp)> {
    let mut ops = Vec::new();
    let canvas = static_text::viewport();
    let [r, g, b] = c.color;
    let color = Rgba8::new(r, g, b, c.color_alpha);
    if c.kind == Kind::PlaRom {
        ops.push(("pla_internal", pla::label(&canvas, c, color)));
    }
    component_labels(c, &canvas, color, None, |kind, op| {
        if !(c.kind == Kind::Tunnel && c.label.is_empty() && kind == "internal") {
            ops.push((kind, op));
        }
    });
    ops
}

fn component_labels(
    c: &Component,
    canvas: &Viewport,
    color: Rgba8,
    compact: Option<f32>,
    mut emit: impl FnMut(&'static str, TextOp),
) {
    if c.kind == Kind::Frame {
        if !c.label.is_empty() {
            emit("label", frame::title(canvas, c, color));
        }
        return;
    }
    let text = Label {
        text: &c.label,
        font: &c.font,
        color,
        zoom: canvas.camera.zoom,
        rotation: Rotation::Zero,
    };
    match c.kind {
        Kind::Tunnel => {
            let center = local(c, vec2(-(text_width(c) + 22.) * 0.5 - 3., 0.));
            let label = Label {
                text: if c.label.is_empty() {
                    tr("(unnamed)")
                } else {
                    &c.label
                },
                rotation: Rotation::vertical(c.facing),
                ..text
            };
            emit(
                "internal",
                label.op(canvas.screen_vec(center), Align::Center),
            );
        }
        Kind::Text => {
            // Preserve the authored alignment when enlarging compact annotations.
            let (anchor, zoom) = if let Some(scale) = compact
                && c.font.size >= 16
            {
                let zoom = text.zoom.max(7. / (scale * f32::from(c.font.size)));
                let (x, y) = c.text_offset();
                (canvas.screen(c.position) + vec2(x, y) * zoom, zoom)
            } else {
                (canvas.screen_vec(text_origin(c).to_vec()), text.zoom)
            };
            emit("text", Label { zoom, ..text }.op(anchor, Align::LeftTop));
        }
        _ => {}
    }
    if !matches!(c.kind, Kind::Text | Kind::Tunnel | Kind::PlaRom) && !c.label.is_empty() {
        let r = bounds(c);
        let (anchor, align) = if c.kind == Kind::Button && c.label_center {
            (r.center().to_vec(), Align::Center)
        } else if matches!(
            c.kind,
            Kind::Probe
                | Kind::Pin
                | Kind::Subcircuit(_)
                | Kind::Clock
                | Kind::Button
                | Kind::Switch
                | Kind::DipSwitch
                | Kind::Slider
                | Kind::Led
                | Kind::RgbLed
        ) {
            match c.label_facing {
                Facing::North => (vec2(r.center().x, r.top() - 8.0), Align::CenterBottom),
                Facing::South => (vec2(r.center().x, r.bottom() + 8.0), Align::CenterTop),
                Facing::East => (vec2(r.right() + 8.0, r.center().y), Align::LeftCenter),
                Facing::West => (vec2(r.left() - 8.0, r.center().y), Align::RightCenter),
            }
        } else {
            (vec2(r.center().x, r.top() - 8.0), Align::CenterBottom)
        };
        let kind = if c.kind == Kind::Button && c.label_center {
            "internal"
        } else {
            "label"
        };
        emit(kind, text.op(canvas.screen_vec(anchor), align));
    }
    if let Some((side, x, y)) = c.width_caption() {
        emit(
            "width_caption",
            TextOp::new(
                canvas.screen_vec(vec2(x as f32, y as f32)),
                match side {
                    Facing::South => Align::CenterTop,
                    Facing::North => Align::CenterBottom,
                    Facing::West => Align::RightCenter,
                    Facing::East => Align::LeftCenter,
                },
                tf!("{} bit", c.bits),
                Font::proportional(10.0 * canvas.camera.zoom),
                color,
            ),
        );
    }
}

#[cfg(test)]
mod tests;
