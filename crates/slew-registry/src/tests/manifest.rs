use super::support::*;
use crate::*;
use serde_json::{Value, json};

#[test]
fn expands_and_normalizes_references_without_granting_local_access() {
    for (reference, url) in [
        (
            "owner/repo",
            "https://github.com/owner/repo/releases/latest/download/slew-plugins.json",
        ),
        (
            "Owner_1/a.b@v1-rc",
            "https://github.com/Owner_1/a.b/releases/download/v1-rc/slew-plugins.json",
        ),
        ("https://EXAMPLE.ORG:443/path/slew-plugins.json", BASE),
    ] {
        assert_eq!(parse_reference(reference, REMOTE).unwrap().as_str(), url);
    }
    for value in [
        "",
        "a/",
        "/b",
        "a/b/",
        "ü/b",
        ".br/a@",
        "../r",
        "a/.",
        "./a",
        "a/r@..",
        "a/r@tag/branch",
        "a/b@v@2",
        "http://example.org",
        "https:///no-host",
        "https://a:b@host",
        "https://@host",
        "https://host/a#",
        "https://ho\\st",
        "https://host/\n",
        "https://host/\0",
        "https://127.0.0.1/",
        "https://localhost./",
        "https://[::1]",
        "https://[::ffff:7f00:1]",
        "http://127.1/",
        "http://2130706433/",
        "http://localhost/",
        "http://127.0.0.1@host/",
        "file://host/path",
        "file:relative",
        "file:////host/net",
        "file:///a/%2e%2e/b",
        &format!("{}/a", "o".repeat(101)),
        &format!("a/{}", "r".repeat(101)),
        &format!("a/b@{}", "t".repeat(129)),
        &format!("https://host/{}", "a".repeat(2036)),
        &format!("https://host/{}", "λ".repeat(400)),
    ] {
        assert!(parse_reference(value, LOCAL).is_err(), "{value:?}");
    }
    for value in ["http://127.0.0.1:8080/a", "file:///C:/fixtures/repo.json"] {
        assert!(parse_reference(value, REMOTE).is_err());
        parse_reference(value, LOCAL).unwrap();
    }
}

#[test]
fn remote_assets_and_redirects_cannot_change_to_local_sources() {
    let remote = parse_reference(BASE, LOCAL).unwrap();
    for target in [
        "file:///tmp/x",
        "http://127.0.0.1/x",
        "https://127.0.0.1/x",
        "https://10.0.0.4/x",
        "//host/file",
        "../x",
        "a/%2e./b",
        "./x",
        "%2E",
        "dir/%2fetc",
        "%5C",
        "https://@host/x",
        "https://u@host/x",
        "https://host/#",
        "https://host\\x",
        "x\n",
        "https:/host",
        &"a".repeat(2048),
    ] {
        assert!(urls::redirect(&remote, target).is_err(), "{target}");
        assert!(urls::asset(&remote, target).is_err(), "{target}");
    }
    assert!(urls::asset(&remote, "/root.wasm").is_err());
    assert_eq!(
        urls::asset(&remote, "https://assets.example.org/abc?key=a%2Fb")
            .unwrap()
            .host_str(),
        Some("assets.example.org")
    );
}

#[test]
fn rejects_duplicate_keys_positional_arrays_unknown_fields_and_nulls() {
    let item = entry(b"x");
    let text = String::from_utf8(document(item.clone())).unwrap();
    for bad in [
        text.replace("\"schema\":1", r#""schema":1,"\u0073chema":1"#),
        text.replace("\"abi\":5", "\"abi\":5,\"abi\":5"),
        text.replace("\"zh-CN\":", "\"zh-CN\":\"A\",\"zh-CN\":"),
        text.replace("\"schema\":1", "\"schema\":1,\"foo\":3"),
        text.replace("\"schema\":1", "\"schema\":1.0"),
        text.replace("\"schema\":1", "\"schema\":2"),
        format!("[1,[{item}]]"),
        r#"{"schema":1,"entries":[[]]}"#.to_owned(),
    ] {
        assert!(
            parse_manifest(bad.as_bytes(), BASE, REMOTE).is_err(),
            "{bad}"
        );
    }
    for key in item.as_object().unwrap().keys() {
        let mut value = item.clone();
        value[key] = Value::Null;
        assert!(
            parse_manifest(&document(value.clone()), BASE, REMOTE).is_err(),
            "{key}"
        );
        value.as_object_mut().unwrap().remove(key);
        assert_eq!(
            parse_manifest(&document(value), BASE, REMOTE).is_ok(),
            matches!(&**key, "min_slew_version" | "locales"),
            "{key}"
        );
    }
}

#[test]
fn validates_all_display_identity_filename_and_size_bounds() {
    for (key, values) in [
        ("unexpected", json!([1])),
        ("name", json!(["\t", "  ", "a\nb", "λ".repeat(513)])),
        ("id", json!(["", "ö", "org/test", "x".repeat(129)])),
        ("version", json!(["", "1+1", "..@"])),
        ("abi", json!([5.0, -1, "5"])),
        (
            "filename",
            json!([
                "CON.wasm",
                "nul.wasm",
                "prn.wasm",
                "AUX.wasm",
                "com1.a.wasm",
                "LPT9.wasm",
                "test.WASM",
                "../a.wasm",
                ".wasm",
                "-x.wasm",
                "a/b.wasm",
                format!("{}.wasm", "a".repeat(124))
            ]),
        ),
        ("size", json!([0, 4194305, 1.5, "1"])),
        (
            "sha256",
            json!(["0".repeat(63), "A".repeat(64), "g".repeat(64)]),
        ),
        (
            "min_slew_version",
            json!([
                "1.0",
                "1.2.3.4",
                "0.+8.0",
                "0.4294967296.0",
                format!("0.0.{}", "0".repeat(29))
            ]),
        ),
        (
            "locales",
            json!([{"":"A"},{"en_US":"A"},{"x":" "},{"ab":"x\n"},[],{("a".repeat(33)):"A"},(0..17).map(|n|(n.to_string(),"a")).collect::<std::collections::BTreeMap<_,_>>() ]),
        ),
    ] {
        for value in values.as_array().unwrap() {
            let mut item = entry(b"x");
            item[key] = value.clone();
            assert!(
                parse_manifest(&document(item), BASE, REMOTE).is_err(),
                "{key}={value}"
            );
        }
    }
    let mut data = document(entry(b"x"));
    data.resize(MAX_MANIFEST, b' ');
    parse_manifest(&data, BASE, REMOTE).unwrap();
    data.push(b' ');
    assert!(matches!(
        parse_manifest(&data, BASE, REMOTE),
        Err(Error::TooLarge(MAX_MANIFEST))
    ));
}

#[test]
fn enforces_count_identity_and_case_insensitive_filename_uniqueness() {
    let parse = |items: &[Value]| {
        parse_manifest(
            json!({"schema":1,"entries":items}).to_string().as_bytes(),
            BASE,
            REMOTE,
        )
    };
    let mut items = Vec::new();
    assert!(parse(&items).is_err());
    for i in 0..257 {
        let mut item = entry(b"x");
        item["id"] = json!(format!("a{i}"));
        item["filename"] = json!(format!("a{i}.wasm"));
        items.push(item);
    }
    assert!(parse(&items).is_err());
    items.pop();
    assert_eq!(parse(&items).unwrap().entries().len(), 256);
    items[1]["filename"] = json!("A0.wasm");
    assert!(parse(&items).is_err());
    items[1]["filename"] = json!("other.wasm");
    items[1]["id"] = json!("a0");
    assert!(parse(&items).is_err());
}

#[test]
fn lists_localized_names_and_incompatibility_without_installing() {
    let mut item = entry(b"x");
    item["abi"] = json!(6);
    let source = parse_manifest(&document(item.clone()), BASE, REMOTE).unwrap();
    let selected = &source.entries()[0];
    assert_eq!(selected.localized_name("zh-CN"), "输入");
    assert_eq!(selected.localized_name("fr"), "Input");
    assert!(matches!(
        selected.compatibility(),
        Err(Error::RequiresAbi(6))
    ));
    item["abi"] = json!(5);
    item["min_slew_version"] = json!("0.10.0");
    let source = parse_manifest(&document(item), BASE, REMOTE).unwrap();
    assert!(matches!(
        source.entries()[0].compatibility(),
        Err(Error::RequiresSlew(_))
    ));
}
