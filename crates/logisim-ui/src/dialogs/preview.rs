use super::*;
use gpui::{Pixels, Point, RenderImage, point, px};
use std::sync::Arc;

#[derive(Default)]
pub(super) struct Viewport {
    scale: Option<f32>,
    drag: Option<Point<Pixels>>,
    pan: Point<Pixels>,
    tiles: Vec<(u32, u32, Arc<RenderImage>)>,
}
impl Viewport {
    pub fn clear(&mut self, w: &mut Window, cx: &mut Context<GpuiWorkspace>) {
        for (_, _, image) in self.tiles.drain(..) {
            cx.drop_image(image, Some(w));
        }
        *self = Self::default()
    }
    pub fn zoom(
        &mut self,
        actual: bool,
        w: &mut Window,
        cx: &mut Context<GpuiWorkspace>,
        host: &Option<HostDialog>,
    ) {
        let Some(HostDialog::PrintPreview(p)) = host else {
            return;
        };
        if self.scale.is_some() == actual {
            return;
        }
        self.clear(w, cx);
        if !actual {
            return;
        }
        // Fit may be sampled. Only create full-resolution, bounded tiles when
        // requested, from the frozen PNG rather than a newer simulation frame.
        if p.width.max(p.height) > 4096 {
            let Ok(map) = tiny_skia::Pixmap::decode_png(&p.png) else {
                return;
            };
            for y in (0..p.height).step_by(2048) {
                for x in (0..p.width).step_by(2048) {
                    let rect = tiny_skia::IntRect::from_xywh(
                        x as i32,
                        y as i32,
                        (p.width - x).min(2048),
                        (p.height - y).min(2048),
                    )
                    .unwrap();
                    if let Some(tile) = map.clone_rect(rect) {
                        self.tiles.push((x, y, crate::raster::texture(&tile)))
                    }
                }
            }
        }
        self.scale = Some(1. / w.scale_factor())
    }
}
impl Ui<'_> {
    pub(super) fn print_preview(&self, p: &Preview) -> Div {
        let s = self.skin;
        let v = &self.ws.panels.preview;
        let actual = v.scale.is_some();
        let width = f32::from(s.px(self.panel_width() - 40.));
        let height = f32::from(s.px((self.panel_height() - 184.).max(60.)));
        let scale = v.scale.unwrap_or_else(|| {
            ((width - 20.).max(1.) / p.width as f32).min((height - 20.).max(1.) / p.height as f32)
        });
        let (w, h) = (p.width as f32 * scale, p.height as f32 * scale);
        let limit = point(
            px(((w - width) * 0.5 + 10.).max(0.)),
            px(((h - height) * 0.5 + 10.).max(0.)),
        );
        let clamp = move |p: Point<Pixels>| {
            point(p.x.clamp(-limit.x, limit.x), p.y.clamp(-limit.y, limit.y))
        };
        let pan = clamp(v.pan);
        let mut sheet = div()
            .absolute()
            .left(px((width - w) * 0.5) + pan.x)
            .top(px((height - h) * 0.5) + pan.y)
            .w(px(w))
            .h(px(h))
            .shadow(vec![
                gpui::BoxShadow::new(px(0.), px(0.), color(s.p.outline).into())
                    .spread_radius(px(1.)),
            ]);
        if v.tiles.is_empty() {
            sheet = sheet.child(gpui::img(p.image.clone()).size_full())
        } else {
            for (x, y, img) in &v.tiles {
                let size = img.size(0);
                sheet = sheet.child(
                    gpui::img(img.clone())
                        .absolute()
                        .left(px(*x as f32 * scale))
                        .top(px(*y as f32 * scale))
                        .w(px(size.width.0 as f32 * scale))
                        .h(px(size.height.0 as f32 * scale)),
                )
            }
        }
        let down = self.owner.clone();
        let movement = down.clone();
        let up = down.clone();
        let outside = down.clone();
        let mat = div()
            .relative()
            .flex_shrink_0()
            .w(px(width))
            .h(px(height))
            .overflow_hidden()
            .bg(color(s.p.sunken))
            .debug_selector(|| {
                if actual {
                    "preview-actual"
                } else {
                    "preview-fit"
                }
                .into()
            })
            .child(sheet)
            .when(actual, |mat| {
                mat.cursor(if v.drag.is_some() {
                    gpui::CursorStyle::ClosedHand
                } else {
                    gpui::CursorStyle::OpenHand
                })
                .on_mouse_down(gpui::MouseButton::Left, move |e, _, cx| {
                    let _ = down.update(cx, |v, cx| {
                        v.panels.preview.drag = Some(e.position - pan);
                        cx.notify()
                    });
                })
                .on_mouse_move(move |e, _, cx| {
                    if e.pressed_button != Some(gpui::MouseButton::Left) {
                        return;
                    }
                    let _ = movement.update(cx, |v, cx| {
                        let state = &mut v.panels.preview;
                        if let Some(start) = state.drag {
                            state.pan = clamp(e.position - start);
                            cx.notify()
                        }
                    });
                })
                .on_mouse_up(gpui::MouseButton::Left, move |_, _, cx| {
                    let _ = up.update(cx, |v, cx| {
                        v.panels.preview.drag = None;
                        cx.notify()
                    });
                })
                .on_mouse_up_out(gpui::MouseButton::Left, move |_, _, cx| {
                    let _ = outside.update(cx, |v, cx| {
                        if v.panels.preview.drag.take().is_some() {
                            cx.notify()
                        }
                    });
                })
            });
        self.stack()
            .child(
                self.line()
                    .children([(false, "Fit"), (true, "100%")].map(|(z, k)| {
                        self.button(
                            tr(k),
                            if z == actual {
                                Button::Selected
                            } else {
                                Button::Secondary
                            },
                            true,
                            Action::Panel(Event::Preview(z)),
                        )
                    }))
                    .child(label(format!("{} × {} px", p.width, p.height)).font_family(mono()))
                    .child(self.note(tr("Current viewport · Default printer"))),
            )
            .child(mat)
    }
}
