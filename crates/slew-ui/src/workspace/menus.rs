use super::*;
use slew_app::menus::{context_menu_items, menu_bar_labels};
mod popup;
pub(super) use popup::{Anchors, Popup};

impl GpuiWorkspace {
    pub(super) fn context_menu(
        &mut self,
        pos: Point<Pixels>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let m = self.model.read(cx);
        let mac = cx.platform_info().is_mac();
        let items = i18n::with_language(m.settings.language, || context_menu_items(m, mac));
        self.act(Action::Popup(items), pos, w, cx)
    }
}
impl Ui<'_> {
    pub(super) fn menu_bar(&self) -> Div {
        let s = self.skin;
        let menus = menu_bar_labels();
        let owner = self.owner.clone();
        row()
            .on_any_mouse_down(move |e, w, cx| {
                let _ = owner.update(cx, |v, cx| v.dismiss_bar_outside(e.position, w, cx));
            })
            .flex_shrink_0()
            .h(s.px(s.m.menu))
            .px(s.px(6.))
            .border_b_1()
            .border_color(color(s.p.hairline))
            .children(menus.into_iter().enumerate().map(|(i, k)| {
                let owner = self.owner.clone();
                self.button(
                    k,
                    Button::Ghost,
                    true,
                    Action::Menu(Trigger::Bar(i), Vec::new()),
                )
                .on_mouse_move(move |_, _, cx| {
                    if let Some(v) = owner.upgrade()
                        && v.read(cx).scrubs_to(i)
                    {
                        v.update(cx, |v, cx| v.switch_bar(i, cx));
                    }
                })
                .h(s.px(s.m.menu))
                .px(s.px(if self.width < 440. { 2. } else { 7. }))
            }))
    }
}
