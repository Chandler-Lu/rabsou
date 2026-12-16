// SPDX-License-Identifier: AGPL-3.0-only
use super::*;
use Decision::*;
use Mode::*;

#[test]
fn all_twelve_global_folder_pairs_for_remote_local_and_trusted_origins() {
    let remote = parse("http://192.168.1.10:8800/ocr").unwrap();
    let trusted = [remote.origin().ascii_serialization()];
    let local = parse("http://127.15.30.1/ocr").unwrap();
    for (global, expected) in [
        (Auto, [Allow, Allow, AskUser, Deny]),
        (Manual, [AskUser, AskUser, AskUser, Deny]),
        (Off, [Deny, Deny, Deny, Deny]),
    ] {
        for (root, decision) in [None, Some(Auto), Some(Manual), Some(Off)]
            .into_iter()
            .zip(expected)
        {
            assert_eq!(decide(&remote, global, root, &[]), decision);
            assert_eq!(decide(&local, global, root, &[]), Allow);
            assert_eq!(decide(&remote, global, root, &trusted), Allow);
        }
    }
}

#[test]
fn address_and_port_are_exact_and_credentials_are_rejected() {
    let trusted = ["https://ocr.example".into()];
    for url in [
        "http://localhost:12",
        "http://[::1]",
        "https://127.255.255.255",
        "https://OCR.EXAMPLE:443/page",
    ] {
        assert_eq!(decide(&parse(url).unwrap(), Off, None, &trusted), Allow);
    }
    for url in [
        "https://ocr.example:8080",
        "http://ocr.example",
        "http://localhost.example",
        "https://ocr.example.test",
        "http://10.0.0.1",
        "http://[::ffff:127.0.0.1]",
        "http://0.0.0.0",
    ] {
        assert_eq!(decide(&parse(url).unwrap(), Off, None, &trusted), Deny);
    }
    for url in [
        "file:///tmp",
        "https://user@example.org",
        "http://localhost@ocr.example",
        "http://ocr.example/?secret",
        "https://example.org/#x",
        "data:,x",
    ] {
        assert!(parse(url).is_err());
    }
    let mut p = Policy {
        trusted: vec!["https://example.org/page".into()],
        ..Default::default()
    };
    assert!(p.normalize().is_err());
}

#[test]
fn absent_endpoint_disables_sending_and_reused_root_ids_cannot_change_policy() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path();
    store::create(path, []).unwrap();
    let id = store::catalog::register(path, "volume", "/", "one", 1).unwrap();
    let mut old = load(path).unwrap();
    assert_eq!(old.policy.global, Off);
    assert_eq!(Policy::default().global, Manual);
    old.policy.endpoint = "https://example.org".into();
    old.policy.global = Auto;
    old.roots[0].mode = Some(Auto);
    store::catalog::remove(path, id).unwrap();
    assert_eq!(
        store::catalog::register(path, "volume", "/", "two", 2).unwrap(),
        id
    );
    assert!(save(path, old).is_err());
    let fresh = load(path).unwrap();
    assert!(fresh.policy.endpoint.is_empty());
    assert_eq!(fresh.roots[0].mode, None);
}
