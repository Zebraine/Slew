use super::*;
fn module(version: u32, call: &str, bytes: &[u8]) -> Vec<u8> {
    let manifest = Manifest {
        abi: 5,
        id: "raster.test".into(),
        version: "1".into(),
        name: "Raster".into(),
        tools: vec![slew_plugin_api::Tool {
            id: "screen".into(),
            name: "Screen".into(),
            bounds: [[0, 0], [10, 10]],
            ports: vec![],
            graphics: vec![],
            properties: vec![],
            actions: vec![],
        }],
    };
    let json = serde_json::to_vec(&Response::Manifest(manifest)).unwrap();
    let encoded = |b: &[u8]| b.iter().map(|b| format!("\\{b:02x}")).collect::<String>();
    wat::parse_str(format!(
        r#"(module (memory (export "memory") 1)
        (data (i32.const 4096) "{}") (data (i32.const 8192) "{}")
        (func (export "slew_abi5") (result i32) i32.const 5)
        (func (export "slew_buffer") (param i32) (result i32) i32.const 0)
        (func (export "slew_call") (param i32) (result i64) i64.const {})
        (func (export "slew_raster_version") (result i32) i32.const {version})
        (func (export "slew_raster_config") (param i32) (result i32) i32.const 0)
        {call})"#,
        encoded(&json),
        encoded(bytes),
        ((json.len() as u64) << 32) | 4096
    ))
    .unwrap()
}
#[test]
fn full_frame_renders_within_guest_limits_and_reuses_revision() {
    // Grow the one-page fixture and write every RGBA pixel in the guest.
    let mut bytes = vec![];
    raster::write_output(
        &mut bytes,
        &raster::Output::Image(raster::Image {
            revision: 7,
            width: 640,
            height: 480,
            bounds: [[0, 0], [10, 10]],
            pixels: vec![0; raster::MAX_PIXELS * 4],
        }),
    )
    .unwrap();
    assert_eq!(bytes.len(), raster::MAX_RESPONSE);
    bytes.truncate(40);
    let mut unchanged = vec![];
    raster::write_output(&mut unchanged, &raster::Output::Unchanged(7)).unwrap();
    unchanged.extend(bytes);
    let call = format!(
        r#"(func (export "slew_raster_call") (param i32) (result i64)
        (local $p i32)
        (if (i32.load (i32.const 4)) (then (return (i64.const {}))))
        (drop (memory.grow (i32.const 18)))
        (local.set $p (i32.const 8272))
        (loop $pixel
            (i32.store (local.get $p) (i32.const 0xff332211))
            (local.set $p (i32.add (local.get $p) (i32.const 4)))
            (br_if $pixel (i32.lt_u (local.get $p) (i32.const {}))))
        i64.const {})"#,
        (40u64 << 32) | 8192,
        8232 + raster::MAX_RESPONSE,
        ((raster::MAX_RESPONSE as u64) << 32) | 8232
    );
    let plugin = Plugin::load(&module(1, &call, &unchanged)).unwrap();
    let c = plugin.manifest().components().remove(0);
    let mut vm = plugin.instantiate(&c).unwrap();
    let image = vm.raster(&c, &[], None).unwrap().unwrap();
    let (pixels, tail) = image.pixels.as_chunks::<4>();
    assert!(tail.is_empty());
    assert_eq!(pixels.len(), raster::MAX_PIXELS);
    assert!(pixels.iter().all(|p| *p == [17, 34, 51, 255]));
    assert!(Arc::ptr_eq(
        &image,
        &vm.raster(&c, &[], Some(&image)).unwrap().unwrap()
    ));
}

#[test]
fn negotiation_memory_bounds_revision_and_geometry_are_checked() {
    let mut bytes = vec![];
    let mut image = raster::Image {
        revision: 1,
        width: 1,
        height: 1,
        bounds: [[0, 0], [10, 10]],
        pixels: vec![1, 2, 3, 255],
    };
    raster::write_output(&mut bytes, &raster::Output::Image(image.clone())).unwrap();
    let export = |packed: u64| {
        format!(r#"(func (export "slew_raster_call") (param i32) (result i64) i64.const {packed})"#)
    };
    let packed = ((bytes.len() as u64) << 32) | 8192;
    let plugin = Plugin::load(&module(1, &export(packed), &bytes)).unwrap();
    let c = plugin.manifest().components().remove(0);
    let mut vm = plugin.instantiate(&c).unwrap();
    let first = vm.raster(&c, &[], None).unwrap().unwrap();
    assert_eq!(*first, image);
    assert!(Arc::ptr_eq(
        &first,
        &vm.raster(&c, &[], Some(&first)).unwrap().unwrap()
    ));
    let mut old = image.clone();
    old.pixels[0] = 9;
    assert!(vm.raster(&c, &[], Some(&Arc::new(old))).is_err());
    let unknown = Plugin::load(&module(99, "", &[])).unwrap();
    assert!(
        unknown
            .instantiate(&c)
            .unwrap()
            .raster(&c, &[], None)
            .unwrap()
            .is_none()
    );
    assert!(Plugin::load(&module(1, "", &[])).is_err());
    for offset in [
        ((raster::MAX_RESPONSE as u64 + 1) << 32) | 8192,
        ((bytes.len() as u64) << 32) | 65530,
    ] {
        assert!(
            Plugin::load(&module(1, &export(offset), &bytes))
                .unwrap()
                .instantiate(&c)
                .unwrap()
                .raster(&c, &[], None)
                .is_err()
        );
    }
    for call in [
        r#"(func (export "slew_raster_call") (param i32) (result i64) unreachable)"#,
        r#"(func (export "slew_raster_call") (param i32) (result i64) (loop $s br $s) i64.const 0)"#,
    ] {
        assert!(
            Plugin::load(&module(1, call, &bytes))
                .unwrap()
                .instantiate(&c)
                .unwrap()
                .raster(&c, &[], None)
                .is_err()
        );
    }
    image.bounds[1][0] = 11;
    raster::write_output(&mut bytes, &raster::Output::Image(image)).unwrap();
    assert!(
        Plugin::load(&module(1, &export(packed), &bytes))
            .unwrap()
            .instantiate(&c)
            .unwrap()
            .raster(&c, &[], None)
            .is_err()
    );
    raster::write_output(&mut bytes, &raster::Output::Unchanged(1)).unwrap();
    let plugin = Plugin::load(&module(
        1,
        &export(((bytes.len() as u64) << 32) | 8192),
        &bytes,
    ))
    .unwrap();
    let mut vm = plugin.instantiate(&c).unwrap();
    assert!(vm.raster(&c, &[], None).is_err());
    assert!(Arc::ptr_eq(
        &first,
        &vm.raster(&c, &[], Some(&first)).unwrap().unwrap()
    ));
}

#[test]
fn state_outputs_encode_exact_requests_and_reject_invalid_guest_ranges() {
    use slew_plugin_api::{MAX_STATE, audio};
    let mut response = vec![];
    raster::write_output(&mut response, &raster::Output::None).unwrap();
    let raster_response = ((response.len() as u64) << 32) | 8192;
    let mut audio_bytes = vec![];
    audio::write_output(&mut audio_bytes, &audio::Output::None).unwrap();
    let audio_response = ((audio_bytes.len() as u64) << 32) | (8192 + response.len() as u64);
    response.extend(audio_bytes);
    let exports = format!(
        r#"(func (export "slew_raster_call") (param i32) (result i64) i64.const {raster_response})
        (func (export "slew_audio_version") (result i32) i32.const 1)
        (func (export "slew_audio_config") (param i32) (result i32) i32.const 0)
        (func (export "slew_audio_call") (param i32) (result i64) i64.const {audio_response})"#
    );
    let plugin = Plugin::load(&module(1, &exports, &response)).unwrap();
    let c = plugin.manifest().components().remove(0);
    let mut vm = plugin.instantiate(&c).unwrap();
    let state = [0, 127, 128, 255];
    let mut expected = vec![];
    for seq in [0, 0x0123_4567_89ab_cdef, u64::MAX] {
        audio::write_request(&mut expected, seq, &state).unwrap();
        assert_eq!(
            vm.audio_output(&state, seq).unwrap(),
            Some(audio::Output::None)
        );
        assert_eq!(&vm.memory.data(&vm.store)[..expected.len()], expected);
        let previous = Arc::new(raster::Image {
            revision: seq,
            width: 1,
            height: 1,
            bounds: [[0, 0], [1, 1]],
            pixels: vec![0; 4],
        });
        for image in [None, Some(&previous)] {
            raster::write_request(&mut expected, image.map(|v| v.revision), &state).unwrap();
            assert!(vm.raster(&c, &state, image).unwrap().is_none());
            assert_eq!(&vm.memory.data(&vm.store)[..expected.len()], expected);
        }
    }

    // A valid maximum-size state plus either header exceeds this one-page VM.
    let mut large = vec![0; MAX_STATE];
    assert_eq!(
        vm.audio(&large, 0).unwrap_err(),
        "Invalid plugin input range."
    );
    assert_eq!(
        vm.raster(&c, &large, None).unwrap_err(),
        "Invalid plugin input range."
    );
    large.push(0);
    assert_eq!(
        vm.audio(&large, 0).unwrap_err(),
        "Invalid plugin audio frame."
    );
    assert_eq!(
        vm.raster(&c, &large, None).unwrap_err(),
        "Invalid plugin raster frame."
    );
    // Bad input did not touch guest memory or poison the next request.
    assert_eq!(&vm.memory.data(&vm.store)[..expected.len()], expected);
    assert!(vm.audio(&[], 0).unwrap().is_none());
}
