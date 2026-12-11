//! `phoecord sigs <exe> [--no-addresses]` (task 2.4.22): runs every structural locator on a client
//! exe read from disk, without running it, and prints each as found or missed. The in-process
//! transport's targets (`http_send`, `rust_alloc`, `gateway_frame`, `frame_schedule`, ...) are
//! printed with the RVAs they resolve to; the other locators by name and status. Fails (exit
//! code 1) unless every locator finds its target. Read-only, and needs no signature table: this
//! is how a new Phoenix build is checked before a table exists for it.

use crate::tf;
use anyhow::{Context, Result};
use phoecord_i18n::Localizer;
use phoecord_sigs::{
    check,
    file::{BinaryFile, Machine},
    index::{Index, Isa},
};
use std::path::Path;

/// The names printed with their RVAs or values: the transport's targets, the table names found
/// structurally and the layouts.
fn is_target(name: &str) -> bool {
    phoecord_sigs::targets::NAMES.contains(&name)
        || phoecord_sigs::table::NAMES.contains(&name)
        || phoecord_sigs::table::LAYOUT_NAMES.contains(&name)
}

pub fn run(exe: &Path, addresses: bool, l10n: &Localizer) -> Result<()> {
    let bytes = std::fs::read(exe).with_context(|| {
        tf(
            l10n,
            "cli-check-err-read",
            &[("path", &exe.display().to_string())],
        )
    })?;
    let path = exe.display().to_string();
    let parsed = BinaryFile::parse(&path, &bytes)
        .map_err(|e| anyhow::anyhow!("{e}"))
        .with_context(|| tf(l10n, "cli-sigs-err-parse", &[("path", &path)]))?;
    let image = parsed.image();
    // Windows Phoenix (PE64 with `.pdata`, Win64) or Linux Phoenix (ELF, System V; task 3.4.2).
    let win64 = match (&parsed, parsed.machine()) {
        (BinaryFile::Pe(_), Machine::X86_64) if image.pdata.is_some() => true,
        (BinaryFile::Elf(_), Machine::X86_64) if image.eh_frame_hdr.is_some() => false,
        _ => anyhow::bail!(tf(l10n, "cli-sigs-not-windows", &[("path", &path)])),
    };
    let ix = Index::new(image, Isa::X86_64 { win64 });
    let (found, targets) = check::desktop(image, &ix);
    for line in lines(&found, addresses, l10n) {
        println!("{line}");
    }
    // What a build without a signature table of its own gets (Discord 2.0.x Stable and Canary):
    // the layouts the hooks read and the table names found from code. A missed layout is printed
    // like a missed locator, so the build watch lists it too.
    let layouts = targets
        .layouts
        .report()
        .into_iter()
        .map(|(name, r)| (name.to_owned(), r))
        .collect::<Vec<_>>();
    println!("{}", l10n.t("cli-sigs-layouts"));
    for line in rows(&layouts, addresses, l10n) {
        println!("{line}");
    }
    let table = targets
        .table
        .iter()
        .map(|(name, r)| {
            (
                name.clone(),
                r.as_ref()
                    .map(|rva| format!("{rva:#010x}"))
                    .map_err(Clone::clone),
            )
        })
        .collect::<Vec<_>>();
    println!(
        "{}",
        tf(
            l10n,
            "cli-sigs-table",
            &[
                (
                    "found",
                    &table.iter().filter(|(_, r)| r.is_ok()).count().to_string()
                ),
                ("total", &table.len().to_string()),
            ],
        )
    );
    for line in rows(&table, addresses, l10n) {
        println!("{line}");
    }
    if found.iter().chain(&layouts).any(|(_, r)| r.is_err()) {
        anyhow::bail!(l10n.t("cli-sigs-failed"));
    }
    Ok(())
}

/// One row per locator, then the summary. Without `addresses` a row is its name and status only.
fn lines(found: &[check::Line], addresses: bool, l10n: &Localizer) -> Vec<String> {
    let mut out = vec![l10n.t("cli-sigs-head")];
    out.extend(rows(found, addresses, l10n));
    let ok = found.iter().filter(|(_, r)| r.is_ok()).count();
    out.push(tf(
        l10n,
        "cli-check-summary",
        &[
            ("found", &ok.to_string()),
            ("total", &found.len().to_string()),
        ],
    ));
    out
}

/// One row each: name and status, with the RVAs of the transport's targets, the layouts and the
/// table names (and every miss's reason) when `addresses`.
fn rows(found: &[check::Line], addresses: bool, l10n: &Localizer) -> Vec<String> {
    let width = found
        .iter()
        .map(|(n, _)| n.chars().count())
        .max()
        .unwrap_or(0);
    let mut out = Vec::new();
    for (name, result) in found {
        let detail = match result {
            Ok(rvas) if addresses && is_target(name) => {
                format!("{}  {rvas}", l10n.t("cli-check-found"))
            }
            Ok(_) => l10n.t("cli-check-found"),
            // The reason can name what was read out of the binary.
            Err(why) if addresses => format!("{}: {why}", l10n.t("cli-check-missed")),
            Err(_) => l10n.t("cli-check-missed"),
        };
        out.push(format!("  {name:<width$}  {detail}"));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn found() -> Vec<check::Line> {
        vec![
            ("http_send".into(), Ok("0x0041c510".into())),
            ("views".into(), Ok("162 named at 0x140376340".into())),
            ("gateway_frame".into(), Err("2 candidates at 0x1234".into())),
        ]
    }

    #[test]
    fn targets_carry_rvas_and_others_their_status() {
        let l10n = Localizer::new("en");
        let text = lines(&found(), true, &l10n).join("\n");
        for part in [
            "http_send",
            "0x0041c510",
            "views",
            "2 candidates",
            "Found 2 of 3",
        ] {
            assert!(text.contains(part), "{part} not in {text}");
        }
        assert!(!text.contains("0x140376340"), "{text}");
    }

    #[test]
    fn without_addresses_no_address_is_printed() {
        let l10n = Localizer::new("ru");
        let text = lines(&found(), false, &l10n).join("\n");
        assert!(!text.contains("0x"), "{text}");
        assert!(text.contains("http_send"), "{text}");
    }
}
