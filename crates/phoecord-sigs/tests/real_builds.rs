//! Every desktop locator on real Phoenix executables, offline. Runs only when
//! `PHOECORD_PHOENIX_EXE` names one or more local `Discord.exe` files (separated like `PATH`), and
//! the core targets on Linux builds when `PHOECORD_PHOENIX_ELF` names `bin/discord-phoenix` files:
//! client binaries never go into the repository, so without them the tests pass without reading
//! anything.

#![cfg(all(feature = "file", desktop_locators))]

use phoecord_sigs::{
    check,
    file::BinaryFile,
    index::{Index, Isa},
};

#[test]
fn every_desktop_locator_finds_its_target_on_the_given_builds() {
    let Some(paths) = std::env::var_os("PHOECORD_PHOENIX_EXE") else {
        eprintln!("PHOECORD_PHOENIX_EXE is not set: nothing to check");
        return;
    };
    for path in std::env::split_paths(&paths) {
        let name = path.display().to_string();
        let data = std::fs::read(&path).unwrap_or_else(|e| panic!("{name}: {e}"));
        let parsed = BinaryFile::parse(&name, &data).unwrap_or_else(|e| panic!("{e}"));
        let image = parsed.image();
        let ix = Index::new(image, Isa::X86_64 { win64: true });
        let (lines, targets) = check::desktop(image, &ix);
        let missed: Vec<_> = lines
            .iter()
            .filter_map(|(n, r)| r.as_ref().err().map(|why| format!("{n}: {why}")))
            .collect();
        assert!(missed.is_empty(), "{name}: {missed:#?}");
        assert!(targets.http.is_ok() && targets.frames.is_ok(), "{name}");
    }
}

/// Linux Phoenix (task 3.4.2): the targets a full start rests on ([`Targets::core_found`]) are
/// found; some plugin locators still miss there (`docs/research/phoenix-linux.md`).
#[test]
fn the_core_targets_are_found_on_the_given_linux_builds() {
    let Some(paths) = std::env::var_os("PHOECORD_PHOENIX_ELF") else {
        eprintln!("PHOECORD_PHOENIX_ELF is not set: nothing to check");
        return;
    };
    for path in std::env::split_paths(&paths) {
        let name = path.display().to_string();
        let data = std::fs::read(&path).unwrap_or_else(|e| panic!("{name}: {e}"));
        let parsed = BinaryFile::parse(&name, &data).unwrap_or_else(|e| panic!("{e}"));
        let isa = parsed.desktop_isa();
        assert_eq!(isa, Some(Isa::X86_64 { win64: false }), "{name}");
        let image = parsed.image();
        let ix = Index::new(image, Isa::X86_64 { win64: false });
        let targets = phoecord_sigs::targets::Targets::locate(&ix);
        assert!(targets.core_found(), "{name}: {:#?}", targets.report());
    }
}
