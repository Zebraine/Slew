//! Patches for a single stationary live frame. No scene, palette or device
//! state is inferred from ticks. The host guards the view and document key.
use super::*;
use slew_core::Id;
use slew_editor::{
    Editor, ResolvedTheme, SignalTone, SimulationView,
    drawing::{self, ArtworkContrast, Painter, Viewport},
    editor::ProjectObserver,
    scene::{DetailPolicy, LiveInk, RenderPolicy},
    simulation::{SignalIndex, SignalSource},
};

struct Region {
    ink: LiveInk,
    ops: Range<usize>,
}

enum TargetSlot {
    Wire { core: usize, highlighted: bool },
    Fill(usize),
    Swatch(usize),
    // Dashes are raster paths. Transitions into or out of this state
    // must be replayed by the ordinary path recorder.
    Fixed,
}

struct Signal {
    slot: usize,
    style: (SignalTone, bool),
    target: TargetSlot,
}

enum DynamicInk {
    Body(usize),
    Badge { slot: usize, segment: [PointF; 2] },
}

struct Dynamic {
    ink: DynamicInk,
    ops: Vec<DrawOp>,
    dirty: bool,
    shape: usize,
    texture: usize,
    draws: Vec<DrawBatch>,
    clips: Vec<RectF>,
}

impl Dynamic {
    fn new(ink: DynamicInk, ops: &[DrawOp], shape: usize, texture: usize) -> Self {
        Self {
            ink,
            ops: ops.to_vec(),
            shape,
            texture,
            dirty: false,
            draws: Vec::new(),
            clips: Vec::new(),
        }
    }
}

/// One snapshot projection paired with the frame that recorded its regions.
/// Rebuild after any failed patch, or when replacing the frame.
pub struct LivePlan {
    wires: SignalIndex<Id>,
    ports: SignalIndex<(Id, usize)>,
    regions: Vec<Region>,
    wire_ink: Vec<Signal>,
    port_ink: Vec<Signal>,
    dynamic: Vec<Dynamic>,
    scratch: GpuFrame,
    badges: Vec<RectF>,
    changed: Vec<usize>,
    viewport: RectF,
    compact_scale: Option<f32>,
    theme: ResolvedTheme,
}

impl LivePlan {
    pub fn new(
        view: &SimulationView,
        viewport: RectF,
        compact_scale: Option<f32>,
        theme: ResolvedTheme,
    ) -> Option<Self> {
        Some(Self {
            wires: view.wires.projection()?,
            ports: view.ports.projection()?,
            regions: Vec::new(),
            wire_ink: Vec::new(),
            port_ink: Vec::new(),
            dynamic: Vec::new(),
            scratch: GpuFrame::default(),
            badges: Vec::new(),
            changed: Vec::new(),
            compact_scale,
            theme,
            viewport,
        })
    }

    pub fn begin(&mut self, sink: &SceneSink, ink: LiveInk) {
        let start = sink.ops.borrow().len();
        self.regions.push(Region {
            ink,
            ops: start..start,
        });
    }

    pub fn end(&mut self, sink: &SceneSink) {
        self.regions.last_mut().unwrap().ops.end = sink.ops.borrow().len();
    }

    fn sources<'a>(
        &self,
        view: &'a SimulationView,
    ) -> Option<(&'a dyn SignalSource, &'a dyn SignalSource)> {
        Some((
            self.wires.source(&view.wires)?,
            self.ports.source(&view.ports)?,
        ))
    }

    pub fn record(
        &mut self,
        batcher: &mut GpuBatcher,
        sink: &SceneSink,
        view: &SimulationView,
        scene: &[DrawOp],
        stamps: &[Stamp<Rc<Bitmap>>],
        frame: &mut GpuFrame,
    ) -> Result<(), String> {
        let sources = self
            .sources(view)
            .ok_or("Snapshot projection changed during recording")?;
        let (viewport, scale) = (self.viewport, sink.scale());
        let mut recorder =
            batcher.live_recorder(sink, viewport, self.compact_scale.is_some(), frame)?;
        let mut first = 0;
        let mut stamps = stamps.iter().peekable();
        for region in std::mem::take(&mut self.regions) {
            let range = region.ops;
            while let Some(stamp) = stamps.next_if(|s| s.index <= range.start) {
                recorder.stamp(sink, scene, &mut first, stamp)?;
            }
            if first < range.start {
                sink.replay(&mut recorder, &scene[first..range.start], viewport, scale)?;
            }
            let ops = &scene[range.clone()];
            first = range.end;
            let shape = recorder.frame.shapes.len();
            let texture = recorder.frame.textures.len();
            sink.replay(&mut recorder, ops, viewport, scale)?;
            let (slot, source, signals) = match region.ink {
                LiveInk::Wire { id, .. } | LiveInk::Junction(id) => {
                    (self.wires.slot(&id), sources.0, &mut self.wire_ink)
                }
                LiveInk::Port(id, n) => (self.ports.slot(&(id, n)), sources.1, &mut self.port_ink),
                LiveInk::Component { index, value_em } => {
                    if self
                        .compact_scale
                        .zip(value_em)
                        .is_none_or(|(scale, em)| em * scale >= DetailPolicy::MIN_EM)
                    {
                        self.dynamic.push(Dynamic::new(
                            DynamicInk::Body(index),
                            ops,
                            shape,
                            texture,
                        ));
                    }
                    continue;
                }
                LiveInk::Badge { id, segment } => {
                    let slot = self.wires.slot(&id).ok_or("Missing badge projection")?;
                    self.dynamic.push(Dynamic::new(
                        DynamicInk::Badge { slot, segment },
                        ops,
                        shape,
                        texture,
                    ));
                    continue;
                }
            };
            let Some(slot) = slot else { continue };
            let style = source.style(slot);
            let shapes = recorder.frame.shapes.len() - shape;
            let textures = recorder.frame.textures.len() - texture;
            let target = match region.ink {
                LiveInk::Wire { highlighted, .. }
                    if drawing::dash_pattern(style.0).is_none()
                        && (!style.1 || style.0 != SignalTone::High)
                        && textures == 0
                        && shapes == ops.len() =>
                {
                    // Only a single-bit high needs a halo behind its core. A
                    // zero-width transparent stroke has zero pixel coverage.
                    if !highlighted && !style.1 && shapes == 1 {
                        recorder.shape(recorder.frame.shapes[shape]);
                        set_stroke(&mut recorder.frame.shapes[shape], Stroke::default());
                    }
                    TargetSlot::Wire {
                        core: recorder.frame.shapes.len() - 1,
                        highlighted,
                    }
                }
                LiveInk::Wire { .. } => TargetSlot::Fixed,
                _ if shapes == 1 && textures == 0 => TargetSlot::Fill(shape),
                _ if shapes == 0 && textures == 1 => TargetSlot::Swatch(texture),
                _ => TargetSlot::Fixed,
            };
            signals.push(Signal {
                slot,
                style,
                target,
            });
        }
        for stamp in stamps {
            recorder.stamp(sink, scene, &mut first, stamp)?;
        }
        recorder.finish(sink, &scene[first..])?;
        // Keep the local draw order, including clip transitions and runs
        // coalesced at either boundary of the component in the full frame.
        for d in &mut self.dynamic {
            batcher.record_live_into(
                sink,
                frame.viewport,
                &d.ops,
                &[],
                self.compact_scale.is_some(),
                &mut self.scratch,
            )?;
            d.draws.clone_from(&self.scratch.draws);
            d.clips.clone_from(&self.scratch.clips);
        }
        Ok(())
    }

    /// Only dynamic bodies and badge candidates need the editor painter.
    /// The painter must emit to the same sink used for the keyframe.
    pub fn refresh(
        &mut self,
        sink: &SceneSink,
        canvas: &Viewport,
        editor: &Editor<impl ProjectObserver>,
    ) -> bool {
        let view = &editor.simulation.view;
        let Some((wires, _)) = self.sources(view) else {
            return false;
        };
        let detail = self
            .compact_scale
            .map_or(DetailPolicy::Full, |reference_scale| DetailPolicy::Match {
                reference_scale,
            });
        let painter = &Painter::new(sink, canvas.rect, sink.scale(), self.theme).with_policy(
            RenderPolicy {
                detail,
                ..Default::default()
            },
            canvas.camera.zoom,
        );
        let contrast = ArtworkContrast::new(
            &self.theme.palette,
            sink.scale(),
            editor.display.dark_artwork_contrast,
        );
        self.badges.clear();
        for d in &mut self.dynamic {
            match d.ink {
                DynamicInk::Body(index) => {
                    drawing::live_body(painter, canvas, editor, index, contrast)
                }
                DynamicInk::Badge { slot, segment } => {
                    drawing::wire_badge(painter, segment, wires.signal(slot), &mut self.badges)
                }
            }
            let mut ops = sink.ops.borrow_mut();
            d.dirty = d.ops != *ops;
            if d.dirty {
                std::mem::swap(&mut d.ops, &mut *ops);
            }
            ops.clear();
        }
        true
    }

    /// On failure the caller must discard the partially updated batch.
    pub fn patch(
        &mut self,
        batcher: &mut GpuBatcher,
        sink: &SceneSink,
        view: &SimulationView,
        frame: &mut GpuFrame,
    ) -> Result<bool, String> {
        let Some((wires, ports)) = self.sources(view) else {
            return Ok(false);
        };
        self.changed.clear();
        for (items, source) in [(&mut self.wire_ink, wires), (&mut self.port_ink, ports)] {
            for item in items {
                let style = source.style(item.slot);
                if style == item.style {
                    continue;
                }
                let (tone, bus) = style;
                if bus != item.style.1 {
                    return Ok(false);
                }
                item.style = style;
                let color = self.theme.signals.ink(tone);
                match item.target {
                    TargetSlot::Wire { core, highlighted }
                        if drawing::dash_pattern(tone).is_none()
                            && (!bus || tone != SignalTone::High) =>
                    {
                        let (stroke, halo) =
                            drawing::wire_strokes(Some(tone), bus, color, highlighted);
                        set_stroke(&mut frame.shapes[core], stroke);
                        if !highlighted && !bus {
                            set_stroke(&mut frame.shapes[core - 1], halo.unwrap_or_default());
                        }
                    }
                    TargetSlot::Fill(i) => frame.shapes[i].fill = rgba(color),
                    TargetSlot::Swatch(i) if color.a == 255 => {
                        frame.textures[i].bitmap = batcher.swatch(color);
                        self.changed.push(i);
                    }
                    _ => return Ok(false),
                }
            }
        }
        for d in self.dynamic.iter().filter(|d| d.dirty) {
            let piece = &mut self.scratch;
            batcher.record_live_into(
                sink,
                frame.viewport,
                &d.ops,
                &[],
                self.compact_scale.is_some(),
                piece,
            )?;
            if piece.draws != d.draws || piece.clips != d.clips || !piece.grids.is_empty() {
                return Ok(false);
            }
            frame.shapes[d.shape..][..piece.shapes.len()].copy_from_slice(&piece.shapes);
            for (offset, next) in piece.textures.drain(..).enumerate() {
                let index = d.texture + offset;
                let old = &mut frame.textures[index];
                if !Rc::ptr_eq(&next.bitmap, &old.bitmap)
                    || next.dest != old.dest
                    || next.uv != old.uv
                {
                    *old = next;
                    self.changed.push(index);
                }
            }
        }
        // Newly encountered bitmaps must enter the atlas in painter order,
        // just as they would during a complete resolve.
        self.changed.sort_unstable();
        Ok(true)
    }

    pub fn changed_textures(&self) -> &[usize] {
        &self.changed
    }
}

fn set_stroke(shape: &mut ShapeInstance, stroke: Stroke) {
    shape.stroke_color = rgba(stroke.color);
    shape.stroke_width = stroke.width;
}

impl Recorder<'_> {
    pub(super) fn record(
        mut self,
        sink: &SceneSink,
        scene: &[DrawOp],
        stamps: &[Stamp<Rc<Bitmap>>],
    ) -> Result<(), String> {
        let mut first = 0;
        for stamp in stamps {
            self.stamp(sink, scene, &mut first, stamp)?;
        }
        self.finish(sink, &scene[first..])
    }

    fn stamp(
        &mut self,
        sink: &SceneSink,
        scene: &[DrawOp],
        first: &mut usize,
        stamp: &Stamp<Rc<Bitmap>>,
    ) -> Result<(), String> {
        let ops = scene
            .get(*first..stamp.index)
            .ok_or("Invalid body stamp index")?;
        if !ops.is_empty() || self.active.is_none() {
            let (viewport, scale) = (self.frame.viewport, self.frame.scale);
            sink.replay(self, ops, viewport, scale)?;
        }
        self.bitmap_scaled(stamp.rect, &stamp.texture);
        *first = stamp.index;
        Ok(())
    }

    fn finish(mut self, sink: &SceneSink, ops: &[DrawOp]) -> Result<(), String> {
        let (viewport, scale) = (self.frame.viewport, self.frame.scale);
        sink.replay(&mut self, ops, viewport, scale)?;
        if let Some(error) = self.error {
            return Err(error.into());
        }
        Ok(())
    }
}
