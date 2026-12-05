//! Every desktop locator on real Phoenix executables, offline. Runs only when
//! `PHOECORD_PHOENIX_EXE` names one or more local `Discord.exe` files (separated like `PATH`):
//! client binaries never go into the repository, so without it the test passes without reading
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
