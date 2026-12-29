//! Shared desktop modal chrome. Each pane owns its own scroll state.
#![forbid(unsafe_code)]
use super::*;

#[derive(Clone, Copy)]
pub(super) enum SizeClass {
    Compact,
    Standard,
    Wide,
    Libraries,
}

pub(super) struct Layout {
    pub width: f32,
    height: f32,
    padding: f32,
    pub inner_width: f32,
    tight: bool,
}

impl SizeClass {
    pub fn layout(self, t: Theme, [w, h]: [f32; 2]) -> Layout {
        let (cap_w, cap_h) = match self {
            Self::Compact => (520., 420.),
            Self::Standard => (810., 660.),
            Self::Wide => (1120., 760.),
            Self::Libraries => (960., 700.),
        };
        let scale = t.scale.max(1.);
        let width = (w - 32.).clamp(0., cap_w * scale);
        let height = (h - 40.).clamp(0., cap_h * scale);
        let tight = w < 760. * scale || h < 560. * scale;
        let padding = if tight { 12. } else { 20. };
        Layout {
            width,
            height,
            padding,
            inner_width: (width - 2. * padding).max(0.),
            tight,
        }
    }
}

pub(super) struct DialogSpec {
    pub key: &'static str,
    pub size: SizeClass,
    pub title: String,
    pub dismiss: DismissIntent,
    /// Preferred logical width and the tools to move below the rule if necessary.
    pub header_tools: Option<(f32, El)>,
    pub body: Body,
    pub footer: Option<Footer>,
}

pub(super) struct DismissIntent {
    pub on_press: fn(&mut State),
    pub help: String,
}

pub(super) enum Body {
    Scroll(El),
    Panes(El),
}

pub(super) struct Footer {
    pub leading: Option<El>,
    pub secondary: Vec<Control>,
    pub primary: Option<Control>,
}

pub(super) enum Tone {
    Secondary,
    Primary,
}

pub(super) struct Control {
    pub id: String,
    pub label: String,
    pub action: Action,
    pub enabled: bool,
    pub tone: Tone,
}

impl Control {
    pub fn render(self, t: Theme) -> El {
        let view = button(t, &self.label, matches!(self.tone, Tone::Primary)).key(self.id);
        if self.enabled {
            view.on_press(move |s: &mut State| s.act(self.action.clone(), [0.; 2]))
        } else {
            view.unavailable(t, true)
        }
    }
}

impl Footer {
    /// Body controls register as they are built. Resolve the footer last,
    /// after all fields, even if its descriptor was prepared first.
    pub fn prepare(&mut self, s: &State) {
        for control in self.secondary.iter_mut().chain(&mut self.primary) {
            if let Action::Panel(event) = &control.action {
                control.enabled &= s.panels.enabled(event);
                if control.enabled && s.panels.trap_buttons() {
                    s.panels.ring.register(&control.id, event);
                }
            }
        }
    }

    fn render(self, t: Theme) -> El {
        let controls = self
            .secondary
            .into_iter()
            .chain(self.primary)
            .map(|c| c.render(t));
        let actions = action_row(t, controls).key("footerActions");
        let mut footer = row()
            .key("footer")
            .gap(8.)
            .center_y()
            .flex_wrap()
            .justify_end();
        if let Some(leading) = self.leading {
            footer = footer.child(leading.max_w_full());
        }
        footer.child(el().grow(1.)).child(actions)
    }
}

/// Center directly in the scrim's overlay, keeping the stable overlay/dialog path.
pub(super) fn shell(overlay: El, t: Theme, viewport: [f32; 2], spec: DialogSpec) -> El {
    let layout = spec.size.layout(t, viewport);
    let side = t.row.max(32.);
    let gap: f32 = if layout.tight { 8. } else { 16. };
    let title_style = t.font(type_::TITLE);
    let mut header = row()
        .key(format!("{}Header", spec.key))
        .min_h(side)
        .center_y()
        .gap(10.)
        .child(
            text(&spec.title)
                .key("title")
                .font(title_style)
                .color(t.text)
                .shrink()
                .wrap(),
        )
        .child(el().grow(1.));
    let mut below = None;
    if let Some((width, tools)) = spec.header_tools {
        let title_width = rune::text::measure(&spec.title, &[], title_style, None)
            .0
            .ceil();
        if title_width + 30. + width + side <= layout.inner_width {
            header = header.child(tools.w(width));
        } else {
            below = Some(tools.w(width.min(layout.inner_width)).self_end());
        }
    }
    header = header.child(
        button(t, "×", false)
            .key("dismiss")
            .label(tr("Close"))
            .help(spec.dismiss.help)
            .px(0.)
            .size(side, side)
            .min_w(side)
            .min_h(side)
            .on_press(spec.dismiss.on_press),
    );

    let mut dialog = col()
        .key("dialog")
        .role("dialog")
        .label(spec.title)
        .w(layout.width)
        .fill(t.card)
        .radius(13.)
        .border(1., t.card_border)
        .shadow(10., 28., t.shadow)
        .padding(layout.padding)
        .hit()
        .on_press(|_: &mut State| {})
        .child(header)
        .child(
            el().key("headerRule")
                .mt(gap.min(12.))
                .h(1.)
                .fill(t.separator),
        );
    if let Some(tools) = below {
        dialog = dialog.child(tools.mt(gap));
    }
    let body = match spec.body {
        Body::Scroll(content) => col()
            .key(spec.key)
            .scroll(ScrollSpec::default())
            .child(content),
        Body::Panes(panes) => panes,
    }
    .min_w(0.)
    .min_h(0.)
    .mt(gap);
    // Compact prompts shrink to their contents. In a bounded stack only the
    // middle can give up height to the header and the wrapping footer.
    dialog = if matches!(spec.size, SizeClass::Compact) {
        dialog.max_h(layout.height).child(body.shrink())
    } else {
        dialog.h(layout.height).child(body.grow(1.))
    };
    if let Some(footer) = spec.footer {
        dialog = dialog.child(footer.render(t).mt(gap));
    }
    overlay.center().child(dialog)
}

pub(super) const CARD_PADDING: f32 = 13.;

pub(super) fn card(t: Theme, key: &str, content: El) -> El {
    content
        .key(key)
        .min_w(0.)
        .gap(7.)
        .padding(CARD_PADDING)
        .radius(8.)
        .border(1., t.card_border)
        .fill(t.bg)
}

/// Rune measures the caption and padding before wrapping. End justification
/// leaves the spare width on the left of *each* line, including partial lines.
pub(super) fn action_row(t: Theme, actions: impl IntoIterator<Item = El>) -> El {
    row()
        .min_w(0.)
        .max_w_full()
        .gap(8.)
        .center_y()
        .flex_wrap()
        .justify_end()
        .children(
            actions
                .into_iter()
                .map(|a| a.min_h(t.row.max(28.)).max_w_full()),
        )
}

/// Only selection rows intentionally use the entire available hit width.
pub(super) fn list_choice(t: Theme, name: &str, selected: bool) -> El {
    control(t, name, selected).w_full().min_w(0.).child(
        label(t, name)
            .key("caption")
            .truncate()
            .color(if selected { t.knob } else { t.text }),
    )
}

pub(super) fn tile_choice(t: Theme, name: &str, selected: bool, columns: usize) -> El {
    control(t, name, selected)
        .grow(1.)
        .min_w(0.)
        .max_w_frac(1. / columns.max(1) as f32)
}

#[cfg(test)]
mod tests;
