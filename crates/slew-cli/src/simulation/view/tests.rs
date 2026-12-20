use crate::{Request, Service, SimulationMode, memory::Category};
use std::path::Path;

#[test]
fn lumen_frames_include_dynamic_shapes_and_both_rasters_in_headless_modes() {
    let mut service = Service::default();
    let path =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/cli/lumenOS/lumen_soc.lrs");
    for mode in [SimulationMode::Stable, SimulationMode::Event] {
        let opened = service
            .call(Request::ProjectOpen { path: path.clone() })
            .unwrap();
        let session = opened["session_id"].as_str().unwrap().to_owned();
        service
            .call(Request::SimulationOpen {
                session: session.clone(),
                circuit: None,
                mode,
            })
            .unwrap();
        let doc = service.sessions.get_mut(&session).unwrap();
        let runtime = doc.simulation.as_mut().unwrap();
        let sim = runtime.sim.view(&[]).unwrap();
        let mut lease = service
            .cache
            .memory
            .try_reserve(0, Category::Runtimes)
            .unwrap();
        let (_, frame) = runtime
            .render_view(&doc.project, &[], None, &mut lease)
            .unwrap();
        assert!(frame.plugin_errors.is_empty());
        let mut sizes = frame
            .plugin_rasters
            .iter()
            .map(|(&id, image)| {
                assert!(sim.plugin_raster(id).is_none());
                (image.width, image.height)
            })
            .collect::<Vec<_>>();
        sizes.sort_unstable();
        assert_eq!(sizes, [(160, 120), (480, 250)]);
        assert!(
            frame.plugin_graphics.iter().any(|(&id, shapes)| {
                !shapes.is_empty() && sim.plugin_graphics(id) == Some(&[])
            })
        );
        let saved = runtime.checkpoint().unwrap();
        runtime.restore(&saved).unwrap();
        let (_, restored) = runtime
            .render_view(&doc.project, &[], None, &mut lease)
            .unwrap();
        assert_eq!(restored.plugin_graphics, frame.plugin_graphics);
        assert_eq!(restored.plugin_rasters, frame.plugin_rasters);
    }
}
