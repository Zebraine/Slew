//! Run with cargo run --release -p slew-render-wgpu --example parity_bench.
#![forbid(unsafe_code)]

#[path = "../src/support.rs"]
mod support;

use slew_render::{
    cpu,
    gpu_batch::{DrawBatch, GpuBatcher},
    text::RasterMode,
};
use slew_render_wgpu::OffscreenContext;
use std::{
    collections::HashSet,
    hint::black_box,
    rc::Rc,
    time::{Duration, Instant},
};
use support::{Case, Result, Scene};

const WARMUPS: usize = 5;
const SAMPLES: usize = 41;

fn median(mut times: Vec<Duration>) -> f64 {
    times.sort_unstable();
    times[times.len() / 2].as_secs_f64() * 1000.
}

fn benchmark(gpu: &mut OffscreenContext, scene: Scene, case: Case, zoom: f32) -> Result<()> {
    let Scene {
        sink,
        viewport,
        ops,
    } = scene;
    let mut batcher = GpuBatcher::new();
    let mut cpu_ms = Vec::with_capacity(SAMPLES);
    let mut gpu_ms = Vec::with_capacity(SAMPLES);
    let mut read_ms = Vec::with_capacity(SAMPLES);
    for i in 0..WARMUPS + SAMPLES {
        let start = Instant::now();
        black_box(cpu::render(&sink, viewport, &ops)?);
        let cpu = start.elapsed();

        let start = Instant::now();
        let frame = batcher.record(&sink, viewport, &ops, RasterMode::Exact)?;
        gpu.render_and_wait(&frame)?;
        let render = start.elapsed();

        let start = Instant::now();
        black_box(gpu.read_rgba()?);
        let read = start.elapsed();
        if i >= WARMUPS {
            cpu_ms.push(cpu);
            gpu_ms.push(render);
            read_ms.push(read);
        }
        if i == WARMUPS + SAMPLES - 1 {
            assert_eq!((frame.width, frame.height), (1280, 720));
            let draws = frame
                .draws
                .iter()
                .filter(|d| !matches!(d, DrawBatch::Clip(_)))
                .count();
            let batches = frame
                .draws
                .iter()
                .filter(|d| matches!(d, DrawBatch::Shapes(_)))
                .count();
            let unique = frame
                .textures
                .iter()
                .map(|q| Rc::as_ptr(&q.bitmap))
                .collect::<HashSet<_>>()
                .len();
            let stats = gpu.last_frame_stats();
            let cache = gpu.cache_stats();
            print!(
                "{} {zoom:.2}x before {draws} draws {} shapes {}/{} batches texture_draws {} texture_quads {} bind_group_switches {} atlas_pages {} atlas_entries {} dedicated_textures {} unique {unique} reused {}",
                case.name(),
                stats.draws,
                frame.shapes.len(),
                batches,
                stats.texture_draws,
                stats.texture_quads,
                stats.bind_group_switches,
                cache.atlas_pages,
                cache.atlas_entries,
                cache.dedicated_textures,
                frame.textures.len() - unique
            );
        }
    }
    println!(
        " CPU {:.3} ms GPU {:.3} ms readback {:.3} ms",
        median(cpu_ms),
        median(gpu_ms),
        median(read_ms)
    );
    Ok(())
}

fn main() -> Result<()> {
    let mut gpu = OffscreenContext::try_new()?;
    let info = &gpu.adapter_info;
    println!(
        "{} {:?} {} {}",
        info.name, info.backend, info.driver, info.driver_info
    );
    println!("1280x720 median of {SAMPLES} frames after {WARMUPS} warmups");
    println!(
        "Before counts non-clip batches. Draws exclude empty scissors. Switches include the first texture binding. Cache totals span scenes."
    );
    for case in support::CASES {
        let fixture = case.load()?;
        support::parity(&mut gpu, &fixture)?;
        if matches!(case, Case::Pipeline | Case::Lumen) {
            for zoom in [0.25, 0.5, 1., 2.] {
                benchmark(&mut gpu, fixture.scene(Some(zoom)), case, zoom)?;
            }
        }
    }
    Ok(())
}
