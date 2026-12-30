use super::support::*;
use crate::*;
use flate2::{Compression, write::GzEncoder};
use slew_plugin_fixtures::ModuleDir;
use std::{io::Write, sync::atomic::AtomicBool};

#[test]
fn follows_only_five_hops_then_resolves_against_the_final_directory() {
    let server = Server::new(|path| match path {
        "/1" => redirect("/final/slew-plugins.json"),
        "/final/slew-plugins.json" => response("", &document(entry(b"x"))),
        "/file" => redirect("file:///tmp/secret"),
        "/host" => redirect("http://localhost/"),
        "/credentials" => redirect("https://user@example.org"),
        _ => redirect(&format!("/{}", path[1..].parse::<usize>().unwrap() - 1)),
    });
    let transport = local();
    let fetch = |path| {
        fetch_manifest(
            &server.url(path),
            &transport,
            &AtomicBool::default(),
            |_| {},
        )
    };
    let manifest = fetch("/5").unwrap();
    assert_eq!(manifest.source(), server.url("/final/slew-plugins.json"));
    assert_eq!(
        manifest.entries()[0].url,
        server.url("/final/assets/input.wasm")
    );
    assert!(matches!(fetch("/6"), Err(Error::RedirectLimit)));
    for path in ["/file", "/host", "/credentials"] {
        assert!(matches!(fetch(path), Err(Error::InvalidUrl)));
    }
}

fn gzip(data: &[u8], compression: Compression) -> Vec<u8> {
    let mut encoder = GzEncoder::new(Vec::new(), compression);
    encoder.write_all(data).unwrap();
    encoder.finish().unwrap()
}

#[test]
fn bounds_encoded_and_decoded_streams_even_without_content_length() {
    let server = Server::new(|path| {
        let mut data = document(entry(b"x"));
        match path {
            "/valid" => (),
            "/encoded" => {
                data.resize(MAX_MANIFEST, b' ');
                return response(
                    "Content-Encoding: gzip\r\n",
                    &gzip(&data, Compression::none()),
                );
            }
            "/decoded" => data.resize(MAX_MANIFEST + 1, b' '),
            "/plain" => return response("", &vec![b' '; MAX_MANIFEST + 1]),
            "/unsupported" => return response("Content-Encoding: br\r\n", &data),
            _ => unreachable!(),
        }
        response(
            "Content-Encoding: gzip\r\n",
            &gzip(&data, Compression::fast()),
        )
    });
    let transport = local();
    let fetch = |path| {
        fetch_manifest(
            &server.url(path),
            &transport,
            &AtomicBool::default(),
            |_| {},
        )
    };
    fetch("/valid").unwrap();
    for path in ["/plain", "/encoded", "/decoded"] {
        assert!(
            matches!(fetch(path), Err(Error::TooLarge(MAX_MANIFEST))),
            "{path}"
        );
    }
    assert!(matches!(fetch("/unsupported"), Err(Error::Encoding)));
}

#[test]
fn rejects_oversized_module_stream_before_writing() {
    let server = Server::new(|path| match path {
        "/index" => response("", &document(entry(b"x"))),
        "/assets/input.wasm" => response("", &vec![0; slew_plugin::MAX_MODULE + 1]),
        _ => unreachable!(),
    });
    let store = ModuleDir::create();
    let result = pull_from_repository(
        &server.url("/index"),
        "org.slew.input",
        "1.0.0",
        &store.path("libraries"),
        &local(),
        &AtomicBool::default(),
        |_| {},
    );
    assert!(matches!(
        result,
        Err(Error::TooLarge(slew_plugin::MAX_MODULE))
    ));
    assert!(!store.path("libraries").exists());
}
