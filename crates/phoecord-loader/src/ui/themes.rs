//! The themes page inside PhoeCord's own settings tab (task 2.3.22): list, preview, switch,
//! import (2.3.1, 2.3.2).
//!
//! `docs/phase-2/README.md`'s scoping note (confirmed, 2026-11-27) stands: this page is
//! PhoeCord's own, drawn by the same native settings page `ui::settings` already builds
//! (task 2.3.3) — it needs no Phoenix function of its own, only data. Like `ui::settings`
//! and `ui::packages`, everything here is plain data; the native page only draws it.
//!
//! * [`page`]: every `*.toml` in a themes directory, each with a short colour preview and
//!   whether it is the active one — the one whose contents are what the active file (the file
//!   [`crate::theme::ThemeWatcher`] polls) holds now, so the mark survives a restart with
//!   nothing else stored. A file that fails to parse is left off the list rather than shown
//!   broken — `themes/default.toml` and friends are tested elsewhere ([`crate::theme`]) to
//!   never be one of those. The active file itself is never listed, even when it sits in the
//!   themes directory.
//! * [`select`]: makes a theme active by writing its exact contents to the active file —
//!   "picked and applied" is then the watcher's own 2-second reload, same as editing
//!   `theme.toml` by hand (2.3.1's own done-when). The theme hook is put on at every start, with
//!   or without that file (`entry.rs`, [`crate::theme::Theme::at_start`]), so the first pick on
//!   a fresh install applies without a restart too. The live run on Phoenix is in 2.5.1.
//! * [`import`]: a Vencord CSS theme ([`crate::theme::import`]) saved as a new file in the
//!   themes directory, so it then shows up in [`page`]. Mirrors `phoecord theme import`
//!   (`phoecord-cli`), as a tab action instead of a command.

use crate::theme::{Hsla, Theme, import};
use std::fmt;
use std::io::Write as _;
use std::path::{Path, PathBuf};

/// How many of a theme's colours [`page`] previews.
pub const PREVIEW_COUNT: usize = 6;

/// One theme file, ready to draw.
#[derive(Clone, Debug, PartialEq)]
pub struct Entry {
    /// The file stem (`"default"` for `default.toml`); what [`select`] keys by.
    pub id: String,
    /// The theme's own `name`.
    pub name: String,
    /// Up to [`PREVIEW_COUNT`] of the theme's colours, in field-name order.
    pub preview: Vec<(String, Hsla)>,
    /// Whether the active file holds exactly this theme's contents.
    pub active: bool,
}

/// Everything the themes page shows, in file-name order.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Page {
    pub entries: Vec<Entry>,
}

/// Whether `a` and `b` name the same file (by canonical path when both exist, else as given).
fn same_file(a: &Path, b: &Path) -> bool {
    match (std::fs::canonicalize(a), std::fs::canonicalize(b)) {
        (Ok(a), Ok(b)) => a == b,
        _ => a == b,
    }
}

/// Every `*.toml` in `dir` that parses as a [`Theme`], as [`Entry`]s. The first entry whose
/// contents are byte for byte what `active_path` holds is marked active (none when that file
/// matches no theme, e.g. after a hand edit; the `default` theme when the file is missing). `active_path` itself is left out of the
/// list. Files that are not readable or do not parse are left out, not shown broken — same
/// reasoning as a bad `config.toml` setting elsewhere: do not draw something that cannot be
/// trusted.
pub fn page(dir: &Path, active_path: &Path) -> Page {
    let Ok(read_dir) = std::fs::read_dir(dir) else {
        return Page::default();
    };
    let mut paths: Vec<PathBuf> = read_dir
        .filter_map(|e| e.ok())
        .map(|e| e.path())
        .filter(|p| p.extension().and_then(|e| e.to_str()) == Some("toml"))
        .filter(|p| !same_file(p, active_path))
        .collect();
    paths.sort();

    let active_text = std::fs::read(active_path).ok();
    let nothing_applied = active_text.is_none();
    let mut marked = false;
    let mut entries = Vec::new();
    for path in paths {
        let Some(id) = path.file_stem().and_then(|s| s.to_str()) else {
            continue;
        };
        let Ok(text) = std::fs::read(&path) else {
            continue;
        };
        let Ok((theme, _problems)) = Theme::load(&path) else {
            continue;
        };
        let active = !marked
            && (active_text.as_deref() == Some(text.as_slice())
                || (nothing_applied && id == DEFAULT_ID));
        marked |= active;
        entries.push(Entry {
            active,
            id: id.to_string(),
            name: theme.name,
            preview: theme.colors.into_iter().take(PREVIEW_COUNT).collect(),
        });
    }
    Page { entries }
}

/// The theme that stands for "no theme applied": without an active file the client looks as
/// this one says.
const DEFAULT_ID: &str = "default";

/// Why a theme could not be picked or imported.
#[derive(Debug)]
pub enum ThemeError {
    /// `id` names no file in the themes directory (or is not a bare file stem at all).
    NotFound(String),
    Io(std::io::Error),
    /// [`import::import`] read not one colour PhoeCord knows.
    NothingImported,
}

impl fmt::Display for ThemeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ThemeError::NotFound(id) => write!(f, "no theme named {id}"),
            ThemeError::Io(e) => write!(f, "cannot read or write the theme: {e}"),
            ThemeError::NothingImported => write!(f, "nothing in that file carries over"),
        }
    }
}

impl std::error::Error for ThemeError {}

impl From<std::io::Error> for ThemeError {
    fn from(e: std::io::Error) -> Self {
        ThemeError::Io(e)
    }
}

/// Whether `id` is a bare file stem: not empty, no path separator, not `.` or `..`.
fn is_bare_id(id: &str) -> bool {
    !id.is_empty() && id != "." && id != ".." && !id.contains(['/', '\\', ':', '\0'])
}

/// Makes the theme `id` (a file in `dir`) active, by copying its exact contents onto
/// `active_path` — the file [`crate::theme::ThemeWatcher`] polls. Picking a different theme
/// later just overwrites `active_path` again; [`page`] reads which one is active back from
/// that file's contents. An `id` that is not a bare file stem (`../config`, `a/b`) is
/// [`ThemeError::NotFound`], so nothing outside `dir` is ever read.
pub fn select(dir: &Path, id: &str, active_path: &Path) -> Result<(), ThemeError> {
    if !is_bare_id(id) {
        return Err(ThemeError::NotFound(id.to_string()));
    }
    let path = dir.join(format!("{id}.toml"));
    if !path.is_file() {
        return Err(ThemeError::NotFound(id.to_string()));
    }
    let text = std::fs::read(&path)?;
    std::fs::write(active_path, text)?;
    Ok(())
}

/// File stems Windows keeps for devices, with or without an extension.
const WINDOWS_RESERVED: &[&str] = &[
    "con", "prn", "aux", "nul", "com1", "com2", "com3", "com4", "com5", "com6", "com7", "com8",
    "com9", "lpt1", "lpt2", "lpt3", "lpt4", "lpt5", "lpt6", "lpt7", "lpt8", "lpt9",
];

/// A file-stem-safe id for an imported theme's name: lower case, letters and digits of any
/// script (so a Russian name stays readable), `_` and `-` kept, everything else turned into
/// `-`; never empty (falls back to `"theme"`) and never a Windows device name (`"con"` becomes
/// `"con-theme"`).
fn slug(name: &str) -> String {
    let s: String = name
        .to_lowercase()
        .chars()
        .map(|c| {
            if c.is_alphanumeric() || c == '_' || c == '-' {
                c
            } else {
                '-'
            }
        })
        .collect();
    let s = s.trim_matches('-');
    if s.is_empty() {
        "theme".to_string()
    } else if WINDOWS_RESERVED.contains(&s) {
        format!("{s}-theme")
    } else {
        s.to_string()
    }
}

/// Reads `css` as a Vencord theme ([`import::import`]) and saves it as a new file in `dir`,
/// named after `name` ([`slug`]); an id already in use gets `-2`, `-3`, … appended so an import
/// never overwrites an existing theme (the file is created with `create_new`, so not even one
/// written between the check and the write). Returns the saved id and what did not carry over
/// (unsupported variables, then ones with a value PhoeCord could not read as a colour).
pub fn import(
    dir: &Path,
    css: &str,
    name: &str,
) -> Result<(String, Vec<String>, Vec<String>), ThemeError> {
    let imported = import::import(css);
    if imported.colors.is_empty() {
        return Err(ThemeError::NothingImported);
    }
    let id = save_new(dir, name, &imported.to_toml(name))?;
    Ok((id, imported.unsupported, imported.bad))
}

/// `text` as a new theme file in `dir`, named after `name` ([`slug`]). An id already in use gets
/// `-2`, `-3`, …: an existing theme is never overwritten. Returns the id.
pub(crate) fn save_new(dir: &Path, name: &str, text: &str) -> Result<String, ThemeError> {
    std::fs::create_dir_all(dir)?;
    let base = slug(name);
    let mut id = base.clone();
    let mut n = 2;
    while !create(&dir.join(format!("{id}.toml")), text)? {
        id = format!("{base}-{n}");
        n += 1;
    }
    Ok(id)
}

/// The id [`save`] gives a theme named `name`: its [`slug`], with `-2`, `-3`, … when that is a
/// shipped theme's id.
pub fn id_for(name: &str) -> String {
    let base = slug(name);
    let mut id = base.clone();
    let mut n = 2;
    while SHIPPED.iter().any(|(s, _)| *s == id) {
        id = format!("{base}-{n}");
        n += 1;
    }
    id
}

/// `text` as the theme [`id_for`]`(name)` in `dir`, replacing that file when it is there: the
/// setup's themes tab saves the same theme again after each edit (3.1.3). A shipped theme is
/// never replaced. Returns the id.
pub fn save(dir: &Path, name: &str, text: &str) -> Result<String, ThemeError> {
    std::fs::create_dir_all(dir)?;
    let id = id_for(name);
    std::fs::write(dir.join(format!("{id}.toml")), text)?;
    Ok(id)
}

/// Writes `text` to a new file at `path`; `false`, and nothing written, when it exists.
fn create(path: &Path, text: &str) -> std::io::Result<bool> {
    match std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(path)
    {
        Ok(mut file) => file.write_all(text.as_bytes()).map(|()| true),
        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => Ok(false),
        Err(e) => Err(e),
    }
}

/// The themes PhoeCord ships (`themes/*.toml`), as `(id, contents)`. The loader carries them
/// because the release has no `themes/` folder (ruling, 2026-12-01).
pub const SHIPPED: &[(&str, &str)] = &[
    ("default", include_str!("../../../../themes/default.toml")),
    (
        "high-contrast",
        include_str!("../../../../themes/high-contrast.toml"),
    ),
    ("light", include_str!("../../../../themes/light.toml")),
];

/// Writes every [`SHIPPED`] theme that `dir` has no file for, and returns their ids. A file that
/// is there, edited or not, is left alone.
pub fn load_missing(dir: &Path) -> Result<Vec<String>, ThemeError> {
    std::fs::create_dir_all(dir)?;
    let mut written = Vec::new();
    for (id, text) in SHIPPED {
        if create(&dir.join(format!("{id}.toml")), text)? {
            written.push((*id).to_string());
        }
    }
    Ok(written)
}

/// [`load_missing`] when the themes folder itself is not there, so a shipped theme the user
/// deleted stays deleted.
pub fn seed(dir: &Path) -> Result<Vec<String>, ThemeError> {
    if dir.exists() {
        return Ok(Vec::new());
    }
    load_missing(dir)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn write_theme(dir: &Path, filename: &str, toml: &str) {
        std::fs::write(dir.join(filename), toml).unwrap();
    }

    fn temp_dir(tag: &str) -> PathBuf {
        let dir =
            std::env::temp_dir().join(format!("phoecord-themes-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    const DEFAULT: &str =
        "name = \"Discord (default)\"\n[colors]\nbackground-base-low = \"#313338\"\n";
    const LIGHT: &str = "name = \"Discord Light\"\n[colors]\nbackground-base-low = \"#ffffff\"\n";

    #[test]
    fn page_lists_every_valid_theme_sorted_by_file_name_and_marks_the_active_one() {
        let dir = temp_dir("list");
        let active_path = temp_dir("list-active").join("theme.toml");
        write_theme(&dir, "default.toml", DEFAULT);
        write_theme(&dir, "light.toml", LIGHT);
        write_theme(&dir, "broken.toml", "not toml [[[");
        write_theme(&dir, "readme.txt", "not a theme at all");
        std::fs::write(&active_path, LIGHT).unwrap();

        let page = page(&dir, &active_path);
        let ids: Vec<&str> = page.entries.iter().map(|e| e.id.as_str()).collect();
        assert_eq!(
            ids,
            vec!["default", "light"],
            "broken.toml and readme.txt are left out"
        );

        let light = page.entries.iter().find(|e| e.id == "light").unwrap();
        assert!(light.active);
        assert_eq!(light.name, "Discord Light");
        assert_eq!(light.preview.len(), 1);

        let default = page.entries.iter().find(|e| e.id == "default").unwrap();
        assert!(!default.active);

        let _ = std::fs::remove_dir_all(&dir);
        let _ = std::fs::remove_dir_all(active_path.parent().unwrap());
    }

    #[test]
    fn page_marks_the_default_when_there_is_no_active_file_and_none_when_it_was_hand_edited() {
        let dir = temp_dir("none-active");
        write_theme(&dir, "default.toml", DEFAULT);
        write_theme(&dir, "light.toml", LIGHT);
        let active_path = dir.join("theme.toml");

        // No active file: nothing is applied, which is the client's own look, the default's.
        let marked: Vec<String> = page(&dir, &active_path)
            .entries
            .into_iter()
            .filter(|e| e.active)
            .map(|e| e.id)
            .collect();
        assert_eq!(marked, ["default"]);

        std::fs::write(
            &active_path,
            "name = \"Mine\"\n[colors]\nbackground-base-low = \"#010101\"\n",
        )
        .unwrap();
        assert!(page(&dir, &active_path).entries.iter().all(|e| !e.active));

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_active_file_inside_the_themes_directory_is_not_listed() {
        let dir = temp_dir("active-inside");
        write_theme(&dir, "default.toml", DEFAULT);
        let active_path = dir.join("theme.toml");
        select(&dir, "default", &active_path).unwrap();

        let page = page(&dir, &active_path);
        let ids: Vec<&str> = page.entries.iter().map(|e| e.id.as_str()).collect();
        assert_eq!(ids, vec!["default"]);
        assert!(page.entries[0].active);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn page_on_a_missing_directory_is_an_empty_page_not_an_error() {
        let base = temp_dir("missing");
        let dir = base.join("does-not-exist");
        assert_eq!(page(&dir, &base.join("theme.toml")), Page::default());
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn select_copies_the_chosen_theme_onto_the_active_path() {
        let dir = temp_dir("select");
        let text = "name = \"Midnight\"\n[colors]\nbackground-base-low = \"#000000\"\n";
        write_theme(&dir, "midnight.toml", text);
        let active_path = dir.join("theme.toml");

        select(&dir, "midnight", &active_path).unwrap();
        assert_eq!(std::fs::read_to_string(&active_path).unwrap(), text);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn selecting_an_unknown_id_is_reported_not_silently_skipped() {
        let dir = temp_dir("select-missing");
        let active_path = dir.join("theme.toml");
        assert!(matches!(
            select(&dir, "no-such-theme", &active_path),
            Err(ThemeError::NotFound(id)) if id == "no-such-theme"
        ));
        assert!(!active_path.exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn select_never_reads_outside_the_themes_directory() {
        let base = temp_dir("select-escape");
        let dir = base.join("themes");
        std::fs::create_dir_all(&dir).unwrap();
        write_theme(&base, "config.toml", DEFAULT);
        let active_path = base.join("theme.toml");

        for id in ["../config", "..", "", "a/b", "a\\b"] {
            assert!(
                matches!(select(&dir, id, &active_path), Err(ThemeError::NotFound(_))),
                "{id:?} is refused"
            );
        }
        assert!(!active_path.exists());
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn slug_keeps_non_latin_names_and_avoids_windows_device_names() {
        assert_eq!(slug("My Theme"), "my-theme");
        assert_eq!(slug("Тёмная тема"), "тёмная-тема");
        assert_eq!(slug("CON"), "con-theme");
        assert_eq!(slug("  !!  "), "theme");
    }

    #[test]
    fn import_saves_a_new_theme_file_and_reports_what_did_not_carry_over() {
        let dir = temp_dir("import");
        let css = ":root {\n  --background-primary: #202225;\n  --some-other-color: #abcdef;\n}\n";
        let (id, unsupported, bad) = import(&dir, css, "My Theme").unwrap();
        assert_eq!(id, "my-theme");
        assert!(bad.is_empty());
        assert_eq!(unsupported, vec!["--some-other-color".to_string()]);

        let saved = std::fs::read_to_string(dir.join("my-theme.toml")).unwrap();
        assert!(saved.contains("My Theme"));
        assert!(saved.contains("#202225"));

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn importing_twice_under_the_same_name_keeps_both_files() {
        let dir = temp_dir("import-twice");
        let css = ":root { --background-primary: #111111; }\n";
        let (first, _, _) = import(&dir, css, "Dup").unwrap();
        let (second, _, _) = import(&dir, css, "Dup").unwrap();
        assert_eq!(first, "dup");
        assert_eq!(second, "dup-2");
        assert!(dir.join("dup.toml").exists());
        assert!(dir.join("dup-2.toml").exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn load_missing_writes_only_what_is_not_there() {
        let base = temp_dir("shipped");
        let dir = base.join("themes");
        assert_eq!(
            load_missing(&dir).unwrap(),
            ["default", "high-contrast", "light"]
        );
        let listed = page(&dir, &base.join("theme.toml"));
        assert_eq!(
            listed.entries.len(),
            SHIPPED.len(),
            "every shipped one parses"
        );
        std::fs::write(dir.join("light.toml"), "name = \"mine\"\n").unwrap();
        std::fs::remove_file(dir.join("default.toml")).unwrap();
        assert_eq!(load_missing(&dir).unwrap(), ["default"]);
        assert_eq!(
            std::fs::read_to_string(dir.join("light.toml")).unwrap(),
            "name = \"mine\"\n",
            "an edited theme is kept"
        );
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn save_replaces_its_own_file_but_never_a_shipped_theme() {
        let dir = temp_dir("save");
        assert_eq!(save(&dir, "My Theme", "a").unwrap(), "my-theme");
        assert_eq!(save(&dir, "My Theme", "b").unwrap(), "my-theme");
        assert_eq!(
            std::fs::read_to_string(dir.join("my-theme.toml")).unwrap(),
            "b"
        );
        assert_eq!(id_for("Light"), "light-2");
        assert_eq!(save(&dir, "Light", "c").unwrap(), "light-2");
        assert!(!dir.join("light.toml").exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn seed_writes_only_when_the_folder_is_missing() {
        let base = temp_dir("seed");
        let dir = base.join("themes");
        assert_eq!(seed(&dir).unwrap().len(), SHIPPED.len());
        std::fs::remove_file(dir.join("light.toml")).unwrap();
        assert!(seed(&dir).unwrap().is_empty());
        assert!(!dir.join("light.toml").exists());
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn importing_nothing_usable_is_an_error_and_writes_no_file() {
        let dir = temp_dir("import-empty");
        let css = ":root { --not-mapped: 5px; }\n";
        assert!(matches!(
            import(&dir, css, "Empty"),
            Err(ThemeError::NothingImported)
        ));
        assert!(!dir.join("empty.toml").exists());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
