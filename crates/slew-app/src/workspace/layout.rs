use super::WorkspaceLayout;
use slew_editor::Density;
pub fn bounded(mut p: WorkspaceLayout) -> WorkspaceLayout {
    if !p.sidebar_width.is_finite() {
        p.sidebar_width = WorkspaceLayout::default().sidebar_width
    }
    if !p.split.is_finite() {
        p.split = WorkspaceLayout::default().split
    }
    p.sidebar_width = p.sidebar_width.clamp(230., 380.);
    p.split = p.split.clamp(0.25, 0.75);
    p
}
pub fn resize(
    mut p: WorkspaceLayout,
    horizontal: bool,
    delta: slew_editor::Vec2F,
    height: f32,
    metrics: slew_editor::theme::Metrics,
) -> WorkspaceLayout {
    if horizontal {
        let canonical = Density::Comfortable.metrics().sidebar;
        let width = canonical.project(p.sidebar_width, metrics.sidebar) + delta.x;
        p.sidebar_width = metrics.sidebar.project(width, canonical)
    } else {
        p.split += delta.y / height
    }
    bounded(p)
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn split_and_width_project_without_mutating_saved_layout_on_resize() {
        for density in Density::ALL {
            let s = density.metrics();
            let initial = WorkspaceLayout::default();
            for (delta, width, split) in [(-900., 230., 0.25), (900., 380., 0.75)] {
                let d = slew_editor::Vec2F::new(delta, delta);
                assert_eq!(resize(initial, true, d, 480., s).sidebar_width, width);
                assert_eq!(resize(initial, false, d, 480., s).split, split)
            }
            assert_eq!(initial, resize(initial, true, Default::default(), 480., s));
            assert_eq!(
                initial,
                bounded(WorkspaceLayout {
                    sidebar_width: f32::NAN,
                    split: f32::INFINITY,
                    ..initial
                })
            );
        }
    }
}
