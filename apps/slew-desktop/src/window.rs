//! GPUI bounds are already in logical pixels, independent of workbench scale.
use gpui::{
    App, Bounds, Pixels, Point, Size, Window, WindowBounds, WindowOptions, point, px, size,
};
use slew_app::{MIN_WINDOW_SIZE, WindowState};

pub(crate) const APP_ID: &str = "slew";

fn minimum() -> Size<Pixels> {
    size(px(MIN_WINDOW_SIZE.0), px(MIN_WINDOW_SIZE.1))
}
fn visible_position(cx: &App) -> bool {
    #[cfg(target_os = "linux")]
    return cx.compositor_name() != "Wayland";
    #[cfg(not(target_os = "linux"))]
    {
        let _ = cx;
        true
    }
}
pub(crate) trait WindowGeometry: Sized {
    fn size(self) -> Size<Pixels>;
    fn position(self) -> Option<Point<Pixels>>;
    fn bounded(self, monitor: Option<Bounds<Pixels>>) -> Self;
    fn options(self, cx: &App) -> WindowOptions;
    fn observe(&mut self, bounds: WindowBounds, positioned: bool);
}
impl WindowGeometry for WindowState {
    fn size(self) -> Size<Pixels> {
        size(px(self.width), px(self.height))
    }
    fn position(self) -> Option<Point<Pixels>> {
        Some(point(px(self.x?), px(self.y?)))
    }
    fn bounded(mut self, monitor: Option<Bounds<Pixels>>) -> Self {
        self.width = self.width.max(minimum().width.into());
        self.height = self.height.max(minimum().height.into());
        if let Some(b) = monitor {
            self.width = self.width.min(b.size.width.into());
            self.height = self.height.min(b.size.height.into());
            let room = b.size - self.size();
            let max = b.origin + point(room.width, room.height);
            let p = self
                .position()
                .filter(|p| p.x >= b.origin.x && p.y >= b.origin.y && p.x <= max.x && p.y <= max.y)
                .unwrap_or_else(|| b.origin + point(room.width / 2., room.height / 2.));
            self.x = Some(p.x.into());
            self.y = Some(p.y.into());
        }
        self
    }
    fn options(self, cx: &App) -> WindowOptions {
        let display = self
            .position()
            .and_then(|pos| {
                cx.displays()
                    .into_iter()
                    .find(|d| d.bounds().contains(&pos))
            })
            .or_else(|| cx.primary_display());
        let target = self.bounded(display.as_ref().map(|d| d.bounds()));
        let normal = Bounds::new(target.position().unwrap_or_default(), target.size());
        WindowOptions {
            app_id: Some(APP_ID.into()),
            window_bounds: Some(if self.maximized {
                WindowBounds::Maximized(normal)
            } else {
                WindowBounds::Windowed(normal)
            }),
            window_min_size: Some(size(
                minimum().width.min(normal.size.width),
                minimum().height.min(normal.size.height),
            )),
            display_id: display.map(|d| d.id()),
            ..Default::default()
        }
    }
    fn observe(&mut self, bounds: WindowBounds, positioned: bool) {
        match bounds {
            WindowBounds::Fullscreen(_) => {}
            WindowBounds::Maximized(_) => self.maximized = true,
            WindowBounds::Windowed(b) if b.size.width > px(0.) && b.size.height > px(0.) => {
                self.maximized = false;
                self.width = f32::from(b.size.width).round();
                self.height = f32::from(b.size.height).round();
                self.x = positioned.then(|| f32::from(b.origin.x).round());
                self.y = positioned.then(|| f32::from(b.origin.y).round());
            }
            _ => {}
        }
    }
}
pub(crate) fn update(state: &mut WindowState, reset: bool, w: &mut Window, cx: &App) {
    if reset {
        *state = WindowState::default().bounded(w.display(cx).map(|d| d.bounds()));
        if w.is_maximized() {
            w.zoom_window()
        }
        w.resize(state.size());
    } else if w.is_visible() {
        state.observe(w.inner_window_bounds(), visible_position(cx));
    }
}
#[cfg(test)]
mod tests;
