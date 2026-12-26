//! The check on a made-up Discord, with one thing after another taken out of it.

use std::fs;

use phoecord_android_patcher::fixtures::{Manifest, apk};
use tempfile::TempDir;

use super::fixtures::{HOST_ENTRY, classes_dex, host_library, library};
use super::*;

const LIBAPP: &str = "lib/arm64-v8a/libapp.so";

fn check_of(dex: &[u8], libraries: &[(&str, &[u8])]) -> Check {
    let dir: TempDir = tempfile::tempdir().unwrap();
    let write = |name: &str, split: Option<&str>, entries: &[(&str, &[u8])]| {
        let about = Manifest {
            package: "com.discord".into(),
            split: split.map(Into::into),
            version_code: 359_024,
            version_name: None,
        };
        let path = dir.path().join(name);
        fs::write(&path, apk(&about, entries)).unwrap();
        path
    };
    let base = write("base.apk", None, &[("classes.dex", dex)]);
    let split = write("arm.apk", Some("config.arm64_v8a"), libraries);
    check(&base, &[base.clone(), split])
}

fn without(names: &[&str]) -> Check {
    let (library, host) = (library(), host_library());
    check_of(
        &classes_dex(names),
        &[(LIBAPP, &library), (HOST_ENTRY, &host)],
    )
}

fn missing(check: &Check) -> String {
    check.missing().collect::<Vec<_>>().join("; ")
}

#[test]
fn a_build_with_everything_fits() {
    let check = without(&[]);
    assert_eq!(missing(&check), "");
    assert!(check.fits() && check.has_page(), "{check:?}");
}

#[test]
fn what_the_bridge_needs_has_to_be_there() {
    for (gone, want) in [
        ("@ws", "the table of names has no @ws"),
        ("Networking.request", "has the table of names"),
        ("invoke", "GuestHost has no invoke([B)[B"),
        ("turnFailed", "GuestHost has no turnFailed()V"),
        ("nativeDispatch", "WasmRuntime has no nativeDispatch(J[B)Z"),
        ("nativeDestroy", "WasmRuntime has no nativeDestroy(J)V"),
        (
            "com.discord.nativeapp.leyline.bridge.WasmRuntime",
            "no class com.discord.nativeapp.leyline.bridge.WasmRuntime",
        ),
    ] {
        let check = without(&[gone]);
        assert!(!check.fits() && !check.has_page(), "{gone}");
        assert!(missing(&check).contains(want), "{gone}: {check:?}");
        assert_eq!(check.missing().count(), 1, "{gone}: {check:?}");
    }
}

#[test]
fn without_the_pages_part_it_still_fits() {
    for gone in ["applyOps", "width", "accessibilityActions"] {
        // The last is not one of ours, but the table is found by it.
        let check = match gone {
            "accessibilityActions" => {
                let mut dex = classes_dex(&[]);
                let at = memchr::memmem::find(&dex, gone.as_bytes()).unwrap();
                dex[at] = b'x';
                let (library, host) = (library(), host_library());
                check_of(&dex, &[(LIBAPP, &library), (HOST_ENTRY, &host)])
            }
            _ => without(&[gone]),
        };
        assert!(check.fits(), "{gone}: {check:?}");
        assert!(!check.has_page(), "{gone}");
    }
}

#[test]
fn the_libraries_are_looked_at_too() {
    let (dex, library, host) = (classes_dex(&[]), library(), host_library());
    let wrong = |libraries: &[(&str, &[u8])]| {
        let check = check_of(&dex, libraries);
        assert!(!check.fits(), "{check:?}");
        missing(&check)
    };
    assert_eq!(
        wrong(&[(LIBAPP, &library)]),
        "no liblibdiscord_wasm_host.so"
    );
    // The name goes on, so it is another export.
    let mut other = host.clone();
    *other.last_mut().unwrap() = b'2';
    assert_eq!(
        wrong(&[(LIBAPP, &library), (HOST_ENTRY, &other)]),
        "liblibdiscord_wasm_host.so has no \
         Java_com_discord_nativeapp_leyline_bridge_WasmRuntime_nativeDestroy"
    );
    let mut other = library.clone();
    let at = memchr::memmem::find(&other, b"liblog").unwrap();
    other[at + 3] = b'x';
    let why = wrong(&[(LIBAPP, &other), (HOST_ENTRY, &host)]);
    assert!(why.contains("liblog.so"), "{why}");
}

#[test]
fn only_a_listed_version_was_tried() {
    let list = "# 1.0 in a comment\n359.24\n 360.1  # seen\n\n";
    assert!(is_in(list, "359.24 - Stable"));
    assert!(is_in(list, "359.24"));
    assert!(is_in(list, "360.1 - Stable"));
    for other in [
        "359.2 - Stable",
        "359.24 - Beta",
        "1.0 - Stable",
        "",
        " - Stable",
    ] {
        assert!(!is_in(list, other), "{other}");
    }
    assert!(was_tried("359.24 - Stable"));
}
