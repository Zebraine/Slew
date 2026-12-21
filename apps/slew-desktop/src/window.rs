//! Native geometry is stored in logical points, independent of workbench zoom.
use rune::{Display, WindowHandle, WindowPlacement};
use rune_window::dpi::LogicalSize;
use slew_app::{MIN_WINDOW_SIZE, WindowState, dialogs::PreferenceRequest};
use std::{cell::RefCell, rc::Rc};

pub fn spec(app: rune::App<crate::State>) -> rune::WindowSpec<crate::State> {
    rune::WindowSpec::from_app(app.primary_window_key().to_owned(), app)
}

#[derive(Default)]
pub struct Host {
    pub handle: Rc<RefCell<Option<WindowHandle>>>,
    pub current: WindowState,
    positioned: bool,
    previous: Option<WindowState>,
    title: String,
    title_changed: bool,
}

#[derive(Clone, Copy)]
struct Bounds {
    x: f32,
    y: f32,
    width: f32,
    height: f32,
}

impl Bounds {
    fn of(display: &Display) -> Self {
        let points = |n: f64| (n / display.scale) as f32;
        Self {
            x: points(display.position.0.into()),
            y: points(display.position.1.into()),
            width: points(display.size.0.into()),
            height: points(display.size.1.into()),
        }
    }

    fn contains(self, x: f32, y: f32) -> bool {
        (self.x..self.x + self.width).contains(&x) && (self.y..self.y + self.height).contains(&y)
    }
}

fn bounded(mut state: WindowState, monitor: Option<Bounds>, positioned: bool) -> WindowState {
    state.width = state.width.max(MIN_WINDOW_SIZE.0);
    state.height = state.height.max(MIN_WINDOW_SIZE.1);
    if let Some(b) = monitor {
        state.width = state.width.min(b.width);
        state.height = state.height.min(b.height);
        let dx = b.width - state.width;
        let dy = b.height - state.height;
        if !state
            .x
            .zip(state.y)
            .is_some_and(|(x, y)| (b.x..=b.x + dx).contains(&x) && (b.y..=b.y + dy).contains(&y))
        {
            state.x = Some(b.x + dx / 2.);
            state.y = Some(b.y + dy / 2.);
        }
    }
    if !positioned {
        state.x = None;
        state.y = None;
    }
    state
}

impl Host {
    pub fn new(saved: WindowState, displays: &[Display], positioned: bool) -> Self {
        let target = saved
            .x
            .zip(saved.y)
            .filter(|_| positioned)
            .and_then(|(x, y)| displays.iter().find(|d| Bounds::of(d).contains(x, y)))
            .or_else(|| displays.iter().find(|d| d.primary))
            .or_else(|| displays.first());
        Self {
            current: bounded(saved, target.map(Bounds::of), positioned),
            positioned,
            ..Default::default()
        }
    }

    pub fn size(&self) -> (f32, f32) {
        (self.current.width, self.current.height)
    }

    pub fn minimum(&self) -> (f32, f32) {
        (
            MIN_WINDOW_SIZE.0.min(self.current.width),
            MIN_WINDOW_SIZE.1.min(self.current.height),
        )
    }

    pub fn set_title(&mut self, title: String) {
        if self.title != title {
            self.title = title;
            self.title_changed = true;
        }
    }

    pub fn flush_title(&mut self, tx: &mut rune::Tx) {
        if std::mem::take(&mut self.title_changed) {
            // Rune also retains the title for client decorations and window recreation.
            tx.set_title(self.title.clone());
        }
    }

    pub fn minimize(&self) {
        if let Some(window) = self
            .handle
            .borrow()
            .as_ref()
            .and_then(WindowHandle::native_window)
        {
            window.set_minimized(true);
        }
    }

    pub fn toggle_maximized(&self) {
        if let Some(window) = self
            .handle
            .borrow()
            .as_ref()
            .and_then(WindowHandle::native_window)
        {
            window.set_maximized(!window.is_maximized());
        }
    }

    fn observe(&mut self, p: WindowPlacement) {
        if p.full_screen || p.minimized {
            return;
        }
        if p.maximized {
            self.current.maximized = true;
            return;
        }
        let (width, height) = p.logical_content_size();
        if width > 0. && height > 0. {
            let (x, y) = p.logical_position();
            self.current = WindowState {
                width: width.round(),
                height: height.round(),
                x: self.positioned.then_some(x.round() as f32),
                y: self.positioned.then_some(y.round() as f32),
                maximized: false,
            };
        }
    }

    fn sample(&self) -> Option<WindowPlacement> {
        let handle = self.handle.borrow();
        let handle = handle.as_ref()?;
        if self.positioned {
            return handle.placement();
        }
        // Wayland deliberately omits WindowPlacement because the compositor
        // owns the origin. Sample only size and flags on the UI thread.
        let window = handle.native_window()?;
        let size = window.inner_size();
        Some(WindowPlacement {
            content_size: (size.width, size.height),
            scale: window.scale_factor(),
            maximized: window.is_maximized(),
            minimized: window.is_minimized().unwrap_or(false),
            full_screen: window.fullscreen().is_some(),
            ..Default::default()
        })
    }

    pub fn update(&mut self, visible: bool, requests: &[PreferenceRequest]) -> WindowState {
        if visible && let Some(placement) = self.sample() {
            self.observe(placement);
        }
        for request in requests {
            let target = match request {
                PreferenceRequest::ResetLayout => {
                    self.previous.get_or_insert(self.current);
                    WindowState::default()
                }
                PreferenceRequest::UndoLayout => {
                    let Some(previous) = self.previous.take() else {
                        continue;
                    };
                    previous
                }
                _ => continue,
            };
            let handle = self.handle.borrow();
            let display = handle.as_ref().and_then(WindowHandle::display);
            self.current = bounded(target, display.as_ref().map(Bounds::of), self.positioned);
            if let Some(window) = handle.as_ref().and_then(WindowHandle::native_window) {
                // Restore the normal rectangle before maximizing again.
                if window.is_maximized() {
                    window.set_maximized(false);
                }
                let (width, height) = self.size();
                let _ = window.request_inner_size(LogicalSize::new(width, height));
                if let Some((x, y)) = self.current.x.zip(self.current.y) {
                    window.set_outer_position(rune_window::dpi::LogicalPosition::new(x, y));
                }
                if self.current.maximized {
                    window.set_maximized(true);
                }
            }
        }
        self.current
    }
}

#[cfg(test)]
mod tests;
