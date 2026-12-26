//! A made-up Discord that fits, for the tests here and in `phoecord-android-install`.

use phoecord_android_bridge::{fixtures, needs};
use phoecord_android_ui::Screens;

/// Where the host library is in the APK with the libraries.
pub const HOST_ENTRY: &str = "lib/arm64-v8a/liblibdiscord_wasm_host.so";

/// A `classes.dex` with everything the loader looks for in one, but not the names in `without`:
/// of a method, of a class with its package, or of either table.
pub fn classes_dex(without: &[&str]) -> Vec<u8> {
    let there = |name: &str| !without.contains(&name);
    let lines = [
        "-",
        "Networking",
        "Networking.request",
        "@http",
        "@ws",
        "id",
        "method",
        "url",
        "headers",
        "status",
        "event",
    ];
    let lines: Vec<&str> = lines.into_iter().filter(|name| there(name)).collect();
    let table = lines.join("\n");

    // Its first two names are how it is found.
    let mut strings = vec![&*table, "absolute", "accessibilityActions"];
    for name in Screens::wanted_names() {
        if there(name) && name != "absolute" {
            strings.push(name);
        }
    }
    // `const-string v1`, `filled-new-array {v1}`, `return-void`.
    let names = [0x011a, 0, 0x1024, 0, 1, 0x000e];
    let mut views: Vec<u16> = (1..strings.len() as u16)
        .flat_map(|string| [0x021a, string])
        .collect();
    views.push(0x000e);

    let text = |text: &'static std::ffi::CStr| text.to_str().unwrap();
    let methods = |all: &[needs::Method]| -> Vec<(&str, &str)> {
        let all = all
            .iter()
            .map(|(name, signature)| (text(name), text(signature)));
        all.filter(|(name, _)| there(name)).collect()
    };
    let host = methods(&[needs::INVOKE, needs::TURN_FAILED, needs::APPLY_OPS]);
    let runtime = methods(&[needs::DISPATCH, needs::DESTROY]);
    let classes: Vec<fixtures::Class<'_>> = [
        (text(needs::GUEST_HOST), &host[..]),
        (text(needs::WASM_RUNTIME), &runtime[..]),
    ]
    .into_iter()
    .filter(|(name, _)| there(name))
    .collect();
    fixtures::dex(&strings, &[&names, &views], &classes)
}

/// The host library, as far as it is looked at.
pub fn host_library() -> Vec<u8> {
    let names = [needs::DISPATCH_EXPORT, needs::DESTROY_EXPORT];
    let names = names.map(|name| name.to_bytes_with_nul().to_vec());
    [b"\x7fELF\0".to_vec(), names.concat()].concat()
}

/// The smallest library the patcher takes: a header, one segment with everything, and a dynamic
/// section that needs `liblog.so`.
pub fn library() -> Vec<u8> {
    let names = b"\0liblog.so\0";
    let (names_at, dynamic_at) = (64 + 2 * 56, 64 + 2 * 56 + names.len() as u64);
    // DT_STRTAB, DT_NEEDED, DT_NULL
    let dynamic: Vec<u8> = [5, names_at, 1, 1, 0, 0]
        .iter()
        .flat_map(|word: &u64| word.to_le_bytes())
        .collect();
    let total = dynamic_at + dynamic.len() as u64;

    let mut out = Vec::new();
    out.extend(b"\x7fELF\x02\x01\x01");
    out.resize(16, 0);
    for half in [3u16, 183] {
        out.extend(half.to_le_bytes());
    }
    out.extend(1u32.to_le_bytes());
    for word in [0u64, 64, 0] {
        out.extend(word.to_le_bytes());
    }
    out.extend(0u32.to_le_bytes());
    for half in [64u16, 56, 2, 0, 0, 0] {
        out.extend(half.to_le_bytes());
    }
    for (kind, at, size) in [(1u32, 0, total), (2, dynamic_at, dynamic.len() as u64)] {
        out.extend(kind.to_le_bytes());
        out.extend(4u32.to_le_bytes());
        for word in [at, at, at, size, size, 8] {
            out.extend(word.to_le_bytes());
        }
    }
    out.extend(names);
    out.extend(dynamic);
    out
}
