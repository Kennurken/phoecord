//! The tables of names of real builds, offline. Runs only when `PHOECORD_PHOENIX_ANDROID_APK` names
//! one or more local `base.apk` files (separated like `PATH`): Discord's files never go into the
//! repository.

use phoecord_android_bridge::{Names, force_phoenix_in_apk, view_names};
use phoecord_android_ui::Screens;
use std::time::Instant;

#[test]
fn the_names_are_found_in_the_given_android_builds() {
    let Some(paths) = std::env::var_os("PHOECORD_PHOENIX_ANDROID_APK") else {
        eprintln!("PHOECORD_PHOENIX_ANDROID_APK is not set: nothing to check");
        return;
    };
    for path in std::env::split_paths(&paths) {
        let name = path.display();
        let started = Instant::now();
        let names = Names::from_apk(&path).unwrap_or_else(|e| panic!("{name}: {e:#}"));
        eprintln!("{name}: {names:?} in {:?}", started.elapsed());

        let started = Instant::now();
        let views = view_names(&path).unwrap_or_else(|e| panic!("{name}: {e:#}"));
        Screens::default()
            .set_names(&views)
            .unwrap_or_else(|e| panic!("{name}: {e}"));
        let took = started.elapsed();
        eprintln!("{name}: {} names of views in {took:?}", views.len());
    }
}

/// `force_phoenix` (5.1.5): not every build has to, the same as a locator in `phoecord-sigs` may
/// miss on one. Only reports which given builds it was found and patched on.
#[test]
fn phoenix_is_forced_on_the_builds_that_have_the_reader() {
    let Some(paths) = std::env::var_os("PHOECORD_PHOENIX_ANDROID_APK") else {
        eprintln!("PHOECORD_PHOENIX_ANDROID_APK is not set: nothing to check");
        return;
    };
    for path in std::env::split_paths(&paths) {
        let name = path.display();
        let started = Instant::now();
        match force_phoenix_in_apk(&path).unwrap_or_else(|e| panic!("{name}: {e:#}")) {
            Some((entry, _)) => {
                eprintln!(
                    "{name}: found and patched in {entry} in {:?}",
                    started.elapsed()
                );
            }
            None => eprintln!("{name}: missed: no classes*.dex defines PhoenixLaunch.a"),
        }
    }
}
