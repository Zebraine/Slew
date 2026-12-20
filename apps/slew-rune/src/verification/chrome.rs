use super::*;

impl TestWindow {
    fn bounds(&self, key: &str) -> [f32; 4] {
        self.rt
            .presented(key)
            .unwrap_or_else(|| panic!("missing {key}"))
            .0
    }
    fn resize(&mut self, width: f32, height: f32) {
        self.rt.set_viewport((width, height), 1.);
        self.frame(None);
        self.frame(None);
    }
    fn drag_by(&mut self, key: &str, dx: f32, dy: f32) {
        let (x, y) = self.rt.find(key).unwrap();
        self.rt.pointer_move(x, y);
        self.rt.pointer_down(x, y);
        self.rt.pointer_move(x + dx * 0.5, y + dy * 0.5);
        self.frame(None);
        self.rt.pointer_move(x + dx, y + dy);
        self.frame(None);
        self.rt.pointer_up(x + dx, y + dy);
        self.frame(None);
    }
}

#[test]
fn split_workspace_survives_resize_and_resets() {
    let mut w = TestWindow::new(0);
    w.resize(860., 700.);
    let [left, top, width, height] = w.bounds("project");
    let [ix, iy, iw, ih] = w.bounds("inspector");
    let [cx, cy, cw, ch] = w.bounds("canvas");
    assert!(left == ix && width == iw && iy >= top + height);
    assert!(cx >= left + width && top == cy && cw >= 450. && (cy + ch - iy - ih).abs() < 1.);
    for (d, x, y) in [(-500., 230., 0.25), (500., 380., 0.75)] {
        w.drag_by("columnSplitter", d, 0.);
        w.drag_by("rowSplitter", 0., d);
        let layout = w.rt.state.m.layout;
        assert_eq!((layout.sidebar_width, layout.split), (x, y));
        w.resize(660., 500.);
        assert!(w.bounds("canvas")[2] > 320.);
        assert!(w.bounds("toolbar")[3] > 60.);
        w.resize(860., 700.);
        assert_eq!(layout, w.rt.state.m.layout);
        assert_eq!(w.bounds("project")[2], x);
    }
    let saved = w.rt.state.m.layout;
    w.click("settings");
    w.click("resetLayout");
    assert_eq!(w.rt.state.m.layout, Default::default());
    w.click("undoLayout");
    assert_eq!(w.rt.state.m.layout, saved);
    w.click("dismiss");
    w.close()
}
