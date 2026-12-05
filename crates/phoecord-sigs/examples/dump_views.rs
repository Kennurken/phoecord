//! Scratch tool, not for commit: dump every named view (name, render RVA) on a real exe, to
//! find RE anchors for 2.4.16 (Avatar, role pills). Usage: `cargo run --release -p phoecord-sigs
//! --example dump_views -- <path to Discord.exe> [name filter]`.
#![cfg(all(feature = "file", desktop_locators))]

use phoecord_sigs::{
    file::BinaryFile,
    index::{Index, Isa},
    locate::views,
};

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let path = &args[1];
    let filter = args.get(2).map(String::as_str);
    let data = std::fs::read(path).unwrap();
    let parsed = BinaryFile::parse(path, &data).unwrap();
    let image = parsed.image();
    let ix = Index::new(image, Isa::X86_64 { win64: true });
    let base = image.pdata.map(|p| p.image_base).unwrap_or(0);
    match views::views(&ix) {
        Ok(v) => {
            println!(
                "cached={:#x} calls={} placeholder={:#x} update={:#x} entries={} checked={} \
                 unnamed={}",
                v.cached - base,
                v.calls,
                v.placeholder - base,
                v.update - base,
                v.entries.len(),
                v.checked,
                v.unnamed.len()
            );
            for e in &v.entries {
                if filter.is_none_or(|f| e.name.to_lowercase().contains(&f.to_lowercase())) {
                    println!("  {:#010x} entity={} {}", e.render - base, e.entity, e.name);
                }
            }
            if filter.is_none() {
                for u in &v.unnamed {
                    println!("  unnamed {:#010x}", u - base);
                }
            }
        },
        Err(e) => println!("views: miss: {e}"),
    }
}
