//! Small, scale-specific workbench surfaces. The cache owns Rune handles,
//! never project objects or simulation state.
use crate::State;
use rune::{El, Pixels, el};
use slew_app::workspace::WorkspaceExt;
use slew_core::{Id, Kind};
use slew_editor::{
    Camera, PointF, RectF, ResolvedTheme, Rgba8, Vec2F, appearance,
    drawing::{
        self, Viewport,
        icons::{self, ComponentIcon, Icon},
        thumbnails::{SIZE, Thumbnail},
    },
    scene::{CanvasSink, DrawOp, Stroke},
};
use slew_render::{SceneSink, cpu, raster::Cache};
use std::{cell::Cell, rc::Rc};

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Symbol {
    Icon(Icon),
    Builtin(Kind),
    Plugin(usize, usize),
    Circuit(Id),
    Mark(Mark),
}

// Actions without a shared editor Icon use the same stroke layer.
#[derive(Clone, Copy, Hash, PartialEq, Eq)]
pub enum Mark {
    Undo,
    Redo,
    Run,
    Pause,
    Tick,
    Auto,
    Line,
    Curve,
    Polyline,
    Rect,
    Rounded,
    Ellipse,
    Polygon,
    Fit,
}

impl Symbol {
    pub fn artwork(tool: appearance::Tool) -> Self {
        use appearance::Tool::*;
        Self::Mark(match tool {
            Select => return Self::Icon(Icon::Select),
            Text => return Self::Icon(Icon::Text),
            Line => Mark::Line,
            Curve => Mark::Curve,
            Polyline => Mark::Polyline,
            Rect => Mark::Rect,
            Rounded => Mark::Rounded,
            Ellipse => Mark::Ellipse,
            Polygon => Mark::Polygon,
        })
    }
    fn size(self) -> Vec2F {
        match self {
            Self::Circuit(_) => SIZE,
            Self::Plugin(..) => Vec2F::splat(24.),
            _ => Vec2F::splat(20.),
        }
    }
    pub fn view(self, s: &State, selected: bool) -> El {
        let size = self.size();
        let node = el().key("symbol").size(size.x, size.y);
        match s.symbols.borrow_mut().image(s, self, selected) {
            Some(img) => node.pixels(&img),
            None => node,
        }
    }
}

#[derive(Clone, Hash, PartialEq, Eq)]
enum Source {
    Builtin(&'static str),
    Plugin(String, String, String),
    Circuit(Id, u64),
    Icon(Icon),
    Mark(Mark),
}
#[derive(Clone, Hash, PartialEq, Eq)]
struct Key {
    source: Source,
    ink: Rgba8,
    pixels: (u32, u32),
}

// The shared LRU owns eviction. Account for its charged bytes on cache
// misses and drops, so diagnostics require no per-frame walk or shadow map.
type Usage = Rc<Cell<(usize, usize)>>;

pub struct Cached {
    image: Pixels,
    usage: Usage,
    cost: usize,
}

impl std::ops::Deref for Cached {
    type Target = Pixels;
    fn deref(&self) -> &Pixels {
        &self.image
    }
}

impl Drop for Cached {
    fn drop(&mut self) {
        let (n, bytes) = self.usage.get();
        self.usage.set((n - 1, bytes - self.cost));
    }
}

#[derive(Default)]
pub struct Symbols {
    scope: Option<(u64, ResolvedTheme, u32)>,
    pub rasterizations: usize,
    usage: Usage,
    images: Cache<Key, Cached, 256, { 8 * 1024 * 1024 }>,
}

impl Symbols {
    pub fn usage(&self) -> (usize, usize) {
        self.usage.get()
    }

    pub fn begin(&mut self, s: &State, scale: f32) {
        // Generation, theme and exact display scale namespace every key.
        let scope = (
            s.generation,
            ResolvedTheme::from(&s.m.display_settings()),
            scale.to_bits(),
        );
        if self.scope != Some(scope) {
            self.images.clear();
            self.rasterizations = 0;
            self.scope = Some(scope);
        }
    }
    pub fn image(&mut self, s: &State, symbol: Symbol, selected: bool) -> Option<Rc<Cached>> {
        let (_, theme, scale) = self.scope?;
        let scale = f32::from_bits(scale);
        let source = match symbol {
            Symbol::Builtin(k) => Source::Builtin(k.name()),
            Symbol::Plugin(i, j) => {
                let m = &s.m.libraries.get(i)?.manifest;
                Source::Plugin(m.id.clone(), m.version.clone(), m.tools.get(j)?.id.clone())
            }
            Symbol::Circuit(id) => Source::Circuit(id, s.m.editor.session.revision()),
            Symbol::Icon(i) => Source::Icon(i),
            Symbol::Mark(m) => Source::Mark(m),
        };
        let rect = RectF::from_min_size(PointF::ZERO, symbol.size());
        let ink = if selected {
            theme.accent.on_primary
        } else {
            theme.palette.ink
        };
        let key = Key {
            source,
            ink,
            pixels: cpu::dimensions(rect, scale),
        };
        if let Some(img) = self.images.get(&key) {
            return Some(img);
        }
        // Only the final pixels belong in the symbol LRU. Release incidental glyphs
        // and plugin raster scratch as soon as this cache miss is resolved.
        let sink = &SceneSink::with_fonts(scale, s.fonts.clone());
        let p = sink.painter(rect, &s.m.display_settings());
        match symbol {
            Symbol::Builtin(k) => ComponentIcon::Builtin(k).paint(&p, rect.shrink(2.), ink),
            Symbol::Icon(i) => icons::paint(&p, rect.shrink(2.), i, ink),
            Symbol::Circuit(id) => {
                let c = s.m.project().circuit(id)?;
                let thumb = Thumbnail::new(&c.circuit);
                for op in thumb.lines(theme.palette) {
                    sink.emit(op)
                }
                if thumb.missing {
                    icons::paint(
                        &p,
                        RectF::from_min_size(PointF::new(38., 2.), Vec2F::splat(16.)),
                        Icon::Chip,
                        theme.palette.warning,
                    );
                }
            }
            Symbol::Plugin(i, j) => {
                let plugin = s.m.libraries[i].manifest.components().into_iter().nth(j)?;
                let [[x, y], [right, bottom]] = plugin.tool.bounds;
                let span = Vec2F::new((right - x) as f32, (bottom - y) as f32);
                let zoom = (rect.width() - 4.) / span.x.max(span.y).max(1.);
                let offset =
                    rect.center().to_vec() - (Vec2F::new(x as f32, y as f32) + span * 0.5) * zoom;
                let view = Viewport {
                    rect,
                    camera: Camera { zoom, offset },
                };
                let component =
                    slew_core::Component::from_plugin(plugin, slew_core::Point::new(0, 0));
                drawing::component(&p, &view, &component, false, false, None, None);
            }
            Symbol::Mark(mark) => mark.paint(sink, ink),
        }
        let ops = sink.take();
        let result = cpu::render(sink, rect, &ops);
        let map = result.ok()?;
        // Rune expects straight sRGBA. CPU replay uses premultiplied pixels.
        let rgba = map
            .pixels()
            .iter()
            .flat_map(|px| {
                let c = px.demultiply();
                [c.red(), c.green(), c.blue(), c.alpha()]
            })
            .collect();
        let image = Pixels::from_rgba(map.width(), map.height(), rgba);
        self.rasterizations += 1;
        let cost = map.data().len() * 2;
        let (n, bytes) = self.usage();
        self.usage.set((n + 1, bytes + cost));
        let cached = Cached {
            image,
            usage: self.usage.clone(),
            cost,
        };
        Some(self.images.insert(key, cached, cost))
    }
}

impl Mark {
    fn paint(self, sink: &SceneSink, ink: Rgba8) {
        use Mark::*;
        let stroke = Stroke::new(1.65, ink);
        let path = |points: &[(f32, f32)]| {
            sink.emit(DrawOp::line(
                points.iter().map(|&(x, y)| PointF::new(x, y)).collect(),
                stroke,
            ))
        };
        let rect = RectF::from_min_size(PointF::new(3., 4.), Vec2F::new(14., 12.));
        match self {
            Undo | Redo => {
                let x = |v| if self == Redo { 20. - v } else { v };
                path(&[(x(7.), 3.), (x(2.), 8.), (x(7.), 13.)]);
                path(&[
                    (x(3.), 8.),
                    (x(12.), 8.),
                    (x(15.), 9.),
                    (x(17.), 12.),
                    (x(17.), 16.),
                ]);
            }
            Run => sink.emit(DrawOp::convex_polygon(
                vec![
                    PointF::new(5., 3.),
                    PointF::new(17., 10.),
                    PointF::new(5., 17.),
                ],
                ink,
                Stroke::default(),
            )),
            Pause => {
                for x in [6., 14.] {
                    sink.emit(DrawOp::Line {
                        points: [PointF::new(x, 3.), PointF::new(x, 17.)],
                        stroke: Stroke::new(3., ink),
                    })
                }
            }
            Tick | Auto => {
                path(&[
                    (1., 14.),
                    (5., 14.),
                    (5., 5.),
                    (12., 5.),
                    (12., 14.),
                    (18., 14.),
                ]);
                if self == Tick {
                    path(&[(17., 3.), (17., 17.)])
                } else {
                    path(&[(18., 14.), (18., 5.)])
                }
            }
            Line => path(&[(3., 17.), (17., 3.)]),
            Curve => path(&[
                (2., 16.),
                (5., 15.),
                (7., 13.),
                (10., 7.),
                (12., 5.),
                (15., 4.),
                (18., 4.),
            ]),
            Polyline => path(&[(2., 14.), (7., 5.), (13., 15.), (18., 6.)]),
            Rect | Rounded => sink.emit(DrawOp::Rect {
                rect,
                radius: if self == Rect { 0. } else { 4. },
                fill: Rgba8::default(),
                stroke,
            }),
            Ellipse => sink.emit(DrawOp::closed_line(
                (0..32)
                    .map(|i| {
                        let a = i as f32 * std::f32::consts::TAU / 32.;
                        PointF::new(10. + 7.5 * a.cos(), 10. + 5.5 * a.sin())
                    })
                    .collect(),
                stroke,
            )),
            Polygon => path(&[
                (2., 8.),
                (10., 2.),
                (18., 8.),
                (15., 17.),
                (5., 17.),
                (2., 8.),
            ]),
            Fit => {
                for (x, dx) in [(3., 5.), (17., -5.)] {
                    for (y, dy) in [(3., 5.), (17., -5.)] {
                        path(&[(x + dx, y), (x, y), (x, y + dy)])
                    }
                }
            }
        }
    }
}
