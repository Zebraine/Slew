#![forbid(unsafe_code)]
//! Native redraw admission for the single Linux workbench. Rune's ambient
//! cap lifts on input, and by the time a widget runs a drawable is committed.
//! Forward input immediately and hold only RedrawRequested, before acquisition.
use crate::State;
use rune_host::{
    platform::{self, wayland},
    window::{WakeEvent, Windows, event_loop},
};
use rune_window::{
    event::{DeviceEvent, DeviceId, StartCause, WindowEvent},
    event_loop::{ActiveEventLoop, ApplicationHandler, ControlFlow, EventLoop},
    platform::wayland::EventLoopExtWayland,
    raw_window_handle::{HasDisplayHandle, RawDisplayHandle},
    window::WindowId,
};
use slew_editor::{MaxFrameRate, pacing::Cadence};
use std::{
    cell::Cell,
    rc::Rc,
    time::{Duration, Instant},
};

#[derive(Clone, Copy)]
struct Canvas {
    bounds: [f32; 4],
    pan: bool,
    next: Instant,
}

#[derive(Default, Clone)]
pub struct Motion(Rc<Cell<Option<Canvas>>>);

impl Motion {
    pub fn presented(&self, s: &State, slot: Option<[f32; 4]>, now: Instant) {
        self.0.set(slot.and_then(|bounds| {
            let rate = s.m.settings.max_frame_rate;
            if s.blocked()
                || s.popup.is_some()
                || s.placement.is_some()
                || !s.visible
                || (rate == MaxFrameRate::Vsync && s.interval.is_none() && s.active)
            {
                return None;
            }
            let pan = s.pointer.captured() && s.pointer.sample(s.view.camera, s.view.rect).panning;
            if s.pointer.captured() && !pan {
                return None;
            }
            let mut cadence = Cadence::new(rate, s.interval);
            if !s.active {
                cadence = Cadence::new(
                    MaxFrameRate::Vsync,
                    Some(cadence.period().max(Duration::from_nanos(33_333_334))),
                );
            }
            let origin = s.m.presentation_origin.unwrap_or(now);
            // The publisher may deliver a little before the slot boundary.
            let next = cadence.next(origin, now + Duration::from_micros(350));
            Some(Canvas { bounds, pan, next })
        }));
    }

    pub(crate) fn deadline(&self, position: Option<(f32, f32)>) -> Option<Instant> {
        let Canvas {
            bounds: [x, y, w, h],
            pan,
            next,
        } = self.0.get()?;
        (pan || position.is_some_and(|(a, b)| (x..x + w).contains(&a) && (y..y + h).contains(&b)))
            .then_some(next)
    }
}

struct Desktop {
    rune: Windows,
    motion: Motion,
    pointer: Option<(f32, f32)>,
    deadline: Option<Instant>,
    deferred: Option<WindowId>,
}

impl ApplicationHandler<WakeEvent> for Desktop {
    fn window_event(&mut self, el: &ActiveEventLoop, id: WindowId, event: WindowEvent) {
        match &event {
            WindowEvent::CursorMoved { position, .. } => {
                self.pointer = Some((position.x as f32, position.y as f32));
                self.deadline = self.motion.deadline(self.pointer);
            }
            WindowEvent::MouseWheel { .. } => self.deadline = self.motion.deadline(self.pointer),
            WindowEvent::CursorLeft { .. } => {
                self.pointer = None;
                self.deadline = None;
            }
            WindowEvent::RedrawRequested => {
                if self.deadline.is_some_and(|due| due > Instant::now()) {
                    self.deferred = Some(id);
                    return;
                }
                self.deferred = None;
                self.deadline = None;
            }
            // Never hold a release, a new press, window changes or key input.
            _ => self.deadline = None,
        }
        self.rune.window_event(el, id, event);
    }

    fn about_to_wait(&mut self, el: &ActiveEventLoop) {
        if let Some(id) = self.deferred
            && !el.exiting()
            && self.deadline.is_none_or(|due| due <= Instant::now())
        {
            self.window_event(el, id, WindowEvent::RedrawRequested);
        }
        self.rune.about_to_wait(el);
        if self.deferred.is_some()
            && let Some(due) = self.deadline
        {
            match el.control_flow() {
                ControlFlow::Poll => (),
                ControlFlow::WaitUntil(other) if other <= due => (),
                _ => el.set_control_flow(ControlFlow::WaitUntil(due)),
            }
        }
    }

    fn new_events(&mut self, el: &ActiveEventLoop, cause: StartCause) {
        self.rune.new_events(el, cause);
    }
    fn resumed(&mut self, el: &ActiveEventLoop) {
        self.rune.resumed(el);
    }
    fn user_event(&mut self, el: &ActiveEventLoop, event: WakeEvent) {
        self.rune.user_event(el, event);
    }
    fn device_event(&mut self, el: &ActiveEventLoop, id: DeviceId, event: DeviceEvent) {
        self.rune.device_event(el, id, event);
    }
    fn exiting(&mut self, el: &ActiveEventLoop) {
        self.rune.exiting(el);
    }
}

// Keep Rune's host responsible for native input, accessibility, focus,
// presentation, timers and shutdown. This construction is revision-specific
// until Rune exposes a public redraw deadline for interactive frames.
pub fn run(
    build: impl FnOnce(&[rune::Display], bool) -> rune::App<State> + 'static,
    motion: Motion,
) -> Result<(), String> {
    // Leave Rune's own tooling arguments and headless launches to its runner.
    if std::env::args_os()
        .skip(1)
        .any(|arg| arg != "--verify" && arg.as_encoded_bytes().starts_with(b"--"))
    {
        return build(&[], false).try_run();
    }
    let events = EventLoop::with_user_event()
        .build()
        .map_err(event_loop::event_loop_error)?;
    let wayland = events.is_wayland();
    platform::text_scale::set_linux_display(wayland);
    rune_host::render::set_linux_display_handle(Some(events.owned_display_handle()));
    rune_host::render::prewarm_gpu_for(rune::CpuFirst::Auto);
    let mut desktop = Desktop {
        motion,
        pointer: None,
        deferred: None,
        deadline: None,
        rune: Windows {
            factory: Some(Box::new(move |displays| {
                vec![crate::window::spec(build(displays, !wayland)).into()]
            })),
            args: Default::default(),
            proxy: events.create_proxy(),
            hosts: Vec::new(),
            gpu: Default::default(),
            retired_gpus: Default::default(),
            any_shown: false,
            startup_error: None,
            display_error: None,
            wayland_wake: Default::default(),
            on_display_close: Vec::new(),
            display_watch: Default::default(),
            active_space_watch: Default::default(),
            power_watch: Default::default(),
            clipboard_watch: Default::default(),
            memory_pressure: Default::default(),
            network_watch: Default::default(),
            input_source_watch: Default::default(),
            clock_watch: Default::default(),
            session_lock: Default::default(),
            focus_order: Default::default(),
            free_overlay_slots: Vec::new(),
            quit_cleanup: rune_host::quit::cleanup::CleanupDriver::for_process(),
            deferred_flash_quit: Default::default(),
            #[cfg(debug_assertions)]
            dev_state: None,
            #[cfg(all(debug_assertions, feature = "verify"))]
            inspect: None,
        },
    };
    let display = events.display_handle().ok().and_then(|h| match h.as_raw() {
        RawDisplayHandle::Wayland(w) => Some(w.display.as_ptr().addr()),
        _ => None,
    });
    if let Some(id) = display {
        wayland::teardown::mark_display_live(id);
        wayland::popup::wire::register_display_thread(id);
    }
    let guard = event_loop::DisplayCloseGuard::new(display, wayland::teardown::mark_display_dead);
    let result = events.run_app(&mut desktop);
    drop(guard);
    desktop.rune.session_lock.forget_wayland();
    wayland::teardown::shutdown_globals();
    rune_host::overlay::runtime_hooks::shell_presenters::drag_out_shutdown_x11();
    rune_host::overlay::runtime_hooks::shell_presenters::clipboard_shutdown();
    let warm = rune_host::render::shutdown_prewarm();
    let status = event_loop::finish_run(
        result,
        desktop.rune.display_error.as_deref(),
        desktop.rune.startup_error.take(),
        None,
    );
    if let event_loop::ExitAction::EndProcess { code, message } = event_loop::exit_action(
        warm,
        false,
        status.as_ref().err().map(String::as_str),
        false,
    ) {
        eprintln!("{message}");
        rune_host::quit::end_process_with_code(code);
    }
    // A failed Wayland display can leave live hosts with invalid surfaces.
    // As in Rune's runner, avoid invoking their destructors on a dead display.
    if display.is_some() && status.is_err() && !desktop.rune.hosts.is_empty() {
        std::mem::forget(desktop);
    } else {
        drop(desktop);
    }
    rune_host::render::set_linux_display_handle(None);
    status
}
