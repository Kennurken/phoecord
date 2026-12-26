//! One APK out of a made-up Discord: base, the library's split, a density and a language.

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::fs;
use std::io::{self, Cursor, Read, Seek, SeekFrom, Write};
use std::path::PathBuf;
use std::rc::Rc;

use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipArchive, ZipWriter};

use crate::fixtures::{self, Manifest, Signer, xml};
use crate::needed::tests::tiny_elf;
use crate::one::{
    BESIDE_LABEL, BESIDE_PACKAGE, Checked, Lack, MAX_APKS, Part, Refused, TooLarge, Way, merge,
    sort, unpack, unpack_at_most,
};
use crate::tests::{hex, verify};
use crate::{ADDED_ENTRY, Pair, TARGET_ENTRY, Unfit, arsc, edit, manifest, new_keystore, sdk};

type Memory = Cursor<Vec<u8>>;

struct Discord {
    signer: Signer,
    /// Split names and signed APKs.
    apks: Vec<(&'static str, Vec<u8>)>,
}

fn about(split: Option<&str>) -> Vec<u8> {
    fixtures::manifest(&Manifest {
        package: "com.discord".into(),
        split: split.map(str::to_owned),
        version_code: 359_024,
        version_name: None,
    })
}

fn zipped(entries: &[(&str, &[u8], bool)]) -> Vec<u8> {
    let mut writer = ZipWriter::new(Cursor::new(Vec::new()));
    for (name, bytes, packed) in entries {
        let method = if *packed {
            CompressionMethod::Deflated
        } else {
            CompressionMethod::Stored
        };
        let options = SimpleFileOptions::default().compression_method(method);
        writer.start_file(*name, options).unwrap();
        writer.write_all(bytes).unwrap();
    }
    writer.finish().unwrap().into_inner()
}

impl Discord {
    /// `large` bytes are added to the library and to a file of base, for a look at the memory.
    fn new(large: usize) -> Self {
        Self::with_dex(large, b"code, code, code, code, code")
    }

    /// As [`Discord::new`], `classes.dex` is `dex` instead of placeholder text (5.1.5: a real,
    /// well-formed dex that still does not fit `force_phoenix`'s patch).
    fn with_dex(large: usize, classes_dex: &[u8]) -> Self {
        // Discord's key is as short.
        let signer = Signer::short();
        let (table, density) = arsc::tests::sample();
        let filling: Vec<u8> = (0..large as u32).map(|i| (i * 7 + i / 251) as u8).collect();
        let library = [tiny_elf(&["liblog.so", "libc.so"]), filling.clone()].concat();
        let apks = [
            (
                "base",
                zipped(&[
                    ("AndroidManifest.xml", &xml(&edit::tests::discord()), true),
                    ("classes.dex", classes_dex, true),
                    ("assets/large", &filling, false),
                    ("res/a.png", b"small", false),
                    ("resources.arsc", &table, false),
                    ("META-INF/MANIFEST.MF", b"signed", true),
                    ("META-INF/services/x", b"impl", false),
                ]),
            ),
            (
                "config.arm64_v8a",
                zipped(&[
                    (
                        "AndroidManifest.xml",
                        &about(Some("config.arm64_v8a")),
                        true,
                    ),
                    (TARGET_ENTRY, &library, false),
                    ("lib/arm64-v8a/libother.so", b"other", false),
                ]),
            ),
            (
                "config.xxhdpi",
                zipped(&[
                    ("AndroidManifest.xml", &about(Some("config.xxhdpi")), true),
                    ("resources.arsc", &density, false),
                    ("res/a-xxhdpi.png", b"large", false),
                    ("res/b-xxhdpi.png", b"new", false),
                    ("res/c-xxhdpi.png", b"new", false),
                ]),
            ),
            (
                "config.x86_64",
                zipped(&[
                    ("AndroidManifest.xml", &about(Some("config.x86_64")), true),
                    ("lib/x86_64/libapp.so", b"for others", false),
                ]),
            ),
        ];
        let apks = apks.map(|(name, apk)| (name, signer.signed(&apk)));
        Self {
            signer,
            apks: apks.into(),
        }
    }

    fn certificate(&self) -> String {
        hex(&self.signer.certificate())
    }

    fn checked(&self, names: &[&str]) -> Vec<Checked<Memory>> {
        let apk = |name: &&str| &self.apks.iter().find(|apk| apk.0 == *name).unwrap().1;
        names
            .iter()
            .map(|name| Checked::made_up(Cursor::new(apk(name).clone()), &self.certificate()))
            .collect::<Result<_, _>>()
            .unwrap()
    }
}

const ALL: [&str; 4] = ["config.xxhdpi", "config.x86_64", "base", "config.arm64_v8a"];

fn pair() -> Pair {
    Pair::from_keystore(&new_keystore().unwrap())
        .unwrap()
        .unwrap()
}

/// The one APK, put together from its parts as a page does it.
fn one(discord: &Discord, names: &[&str], way: Way) -> anyhow::Result<Vec<u8>> {
    let mut apks = discord.checked(names);
    let inputs: Vec<&[u8]> = names
        .iter()
        .map(|name| &discord.apks.iter().find(|apk| apk.0 == *name).unwrap().1[..])
        .collect();
    let mut out = Vec::new();
    merge(&mut apks, &tiny_elf(&["libc.so"]), way, &pair(), |part| {
        match part {
            Part::Copy { input, range } => {
                out.extend(&inputs[input][range.start as usize..range.end as usize]);
            }
            Part::Bytes(bytes) => out.extend(bytes),
        }
        Ok(())
    })?;
    Ok(out)
}

/// Every entry with its bytes; reading them checks their sums.
fn contents(apk: &[u8]) -> BTreeMap<String, Vec<u8>> {
    let mut archive = ZipArchive::new(Cursor::new(apk)).unwrap();
    (0..archive.len())
        .map(|index| {
            let mut entry = archive.by_index(index).unwrap();
            let name = entry.name().unwrap().into_owned();
            let align = match entry.compression() {
                CompressionMethod::Stored if name.ends_with(".so") => 16384,
                CompressionMethod::Stored => 4,
                _ => 1,
            };
            assert_eq!(entry.data_start().unwrap() % align, 0, "{name}");
            let mut bytes = Vec::new();
            entry.read_to_end(&mut bytes).unwrap();
            (name, bytes)
        })
        .collect()
}

#[test]
fn one_apk_holds_what_the_splits_held() {
    let discord = Discord::new(2_500_001);
    let apk = one(&discord, &ALL, Way::Instead).unwrap();
    verify(&apk).unwrap();
    let files = contents(&apk);
    let names: Vec<&str> = files.keys().map(String::as_str).collect();
    assert_eq!(
        names,
        [
            "AndroidManifest.xml",
            "META-INF/services/x",
            "assets/large",
            "classes.dex",
            "lib/arm64-v8a/libapp.so",
            "lib/arm64-v8a/libother.so",
            "lib/arm64-v8a/libpcl.so",
            "res/a-xxhdpi.png",
            "res/a.png",
            "res/b-xxhdpi.png",
            "res/c-xxhdpi.png",
            "resources.arsc",
        ]
    );
    assert_eq!(files["classes.dex"], b"code, code, code, code, code");
    assert_eq!(files[ADDED_ENTRY], tiny_elf(&["libc.so"]));
    let library = tiny_elf(&["libpcl.so", "libc.so"]);
    assert_eq!(files[TARGET_ENTRY][..library.len()], library);
    assert_eq!(files[TARGET_ENTRY].len(), library.len() + 2_500_001);
    // Every picture the table speaks of is there.
    let found = arsc::tests::lookup(&files["resources.arsc"], 0);
    assert_eq!(found.len(), 2);
    assert!(found.iter().all(|(_, _, path)| files.contains_key(path)));
    let about = manifest::read(&files["AndroidManifest.xml"]).unwrap();
    assert_eq!(
        (&*about.package, about.version_code),
        ("com.discord", 359_024)
    );
}

/// 5.1.5: a real, well-formed dex, but not one `force_phoenix` fits (no `PhoenixLaunch` class at
/// all here). `merge` must not fail because of it, and must not touch its bytes either.
#[test]
fn a_classes_dex_that_does_not_fit_passes_through_unchanged() {
    let mut empty_dex = vec![0u8; 0x70];
    empty_dex[..8].copy_from_slice(b"dex\n039\0");
    let discord = Discord::with_dex(0, &empty_dex);
    let apk = one(&discord, &ALL, Way::Instead).unwrap();
    verify(&apk).unwrap();
    let files = contents(&apk);
    assert_eq!(files["classes.dex"], empty_dex);
}

#[test]
fn beside_discord_it_is_another_app() {
    let discord = Discord::new(0);
    let apk = one(&discord, &ALL, Way::Beside).unwrap();
    verify(&apk).unwrap();
    let files = contents(&apk);
    let about = manifest::read(&files["AndroidManifest.xml"]).unwrap();
    assert_eq!(about.package, BESIDE_PACKAGE);
    let has = |file: &str, text: &str| {
        let wanted: Vec<u8> = text.encode_utf16().flat_map(u16::to_le_bytes).collect();
        files[file].windows(wanted.len()).any(|part| part == wanted)
    };
    assert!(has("AndroidManifest.xml", BESIDE_LABEL));
    assert!(has("resources.arsc", BESIDE_PACKAGE));
}

#[test]
fn only_discords_own_files_are_taken() {
    let discord = Discord::new(0);
    let base = &discord.apks[0].1;
    // A good signature, but another one than Discord's; a short key, and a long one.
    let refused = Checked::new(Cursor::new(base.clone())).unwrap_err();
    assert_eq!(refused, Refused::Stranger);
    let long = Signer::new().signed(&zipped(&[("AndroidManifest.xml", &about(None), true)]));
    let refused = Checked::new(Cursor::new(long)).unwrap_err();
    assert_eq!(refused, Refused::Stranger);
    let mut changed = base.clone();
    changed[60] ^= 1;
    let refused = Checked::made_up(Cursor::new(changed), &discord.certificate()).unwrap_err();
    assert!(matches!(refused, Refused::Unfit(_)), "{refused}");
    // What comes out of here does not go in again.
    let one = one(&discord, &ALL, Way::Instead).unwrap();
    let refused = Checked::new(Cursor::new(one)).unwrap_err();
    assert_eq!(refused, Refused::Unfit(Unfit::Patched));
}

#[test]
fn it_says_what_is_missing() {
    let discord = Discord::new(0);
    let lack = |names: &[&str]| {
        let checked = discord.checked(names);
        sort(checked.iter().map(Checked::about)).unwrap_err()
    };
    assert_eq!(lack(&[]), Lack::Base);
    assert_eq!(lack(&["config.arm64_v8a", "config.xxhdpi"]), Lack::Base);
    assert_eq!(lack(&["base", "config.xxhdpi"]), Lack::Library);
    assert_eq!(lack(&["base", "config.arm64_v8a"]), Lack::Density);
    // The same file twice is no harm.
    let twice = ["base", "base", "config.arm64_v8a", "config.xxhdpi", "base"];
    verify(&one(&discord, &twice, Way::Beside).unwrap()).unwrap();

    let checked = discord.checked(&ALL);
    let abouts = |change: &dyn Fn(&mut crate::Original)| {
        let mut abouts: Vec<_> = checked.iter().map(|apk| apk.about().clone()).collect();
        change(&mut abouts[0]);
        sort(&abouts).unwrap_err()
    };
    assert_eq!(abouts(&|about| about.version_code += 1), Lack::Versions);
    let unknown = abouts(&|about| about.split = Some("feature".into()));
    assert_eq!(unknown, Lack::Unknown("feature".into()));
}

#[test]
fn a_bundle_gives_its_apks() {
    let apks: [&[u8]; 2] = [b"one one one one one one", b"two"];
    let bundle = zipped(&[
        ("info.json", b"{}", false),
        ("base.apk", apks[0], true),
        ("splits/config.en.APK", apks[1], false),
    ]);
    let mut found = [Vec::new(), Vec::new()];
    let is_bundle = unpack(&mut Cursor::new(&bundle), |number, part| {
        match part {
            Part::Copy { range, .. } => {
                found[number].extend(&bundle[range.start as usize..range.end as usize]);
            }
            Part::Bytes(bytes) => found[number].extend(bytes),
        }
        Ok(())
    });
    assert!(is_bundle.unwrap());
    assert_eq!(found, apks);
    let nothing = |bytes: Vec<u8>| unpack(&mut Cursor::new(bytes), |_, _| unreachable!());
    assert!(!nothing(zipped(&[("a", b"", false)])).unwrap());
    assert!(!nothing(Discord::new(0).apks.remove(0).1).unwrap());
    assert!(nothing(b"no zip".to_vec()).is_err());
}

#[test]
fn a_bundle_with_too_much_in_it_is_refused() {
    let unpacked = |most: u64, bundle: &[u8]| {
        let mut bytes = 0;
        let result = unpack_at_most(most, &mut Cursor::new(bundle), |_, part| {
            bytes += match part {
                Part::Bytes(piece) => piece.len() as u64,
                Part::Copy { range, .. } => range.end - range.start,
            };
            Ok(())
        });
        assert!(bytes <= most, "{bytes}");
        result
    };
    let is_too_large = |result: anyhow::Result<bool>| result.unwrap_err().is::<TooLarge>();

    let names: Vec<String> = (0..=MAX_APKS).map(|n| format!("{n}.apk")).collect();
    let mut entries: Vec<_> = names
        .iter()
        .map(|name| (&**name, &b"x"[..], true))
        .collect();
    assert!(is_too_large(unpacked(1000, &zipped(&entries))));
    entries.pop();
    assert!(unpacked(1000, &zipped(&entries)).unwrap());

    // 20 MB of zeros, packed into a few KB, and the same as they are.
    let zeros = vec![0; 10 << 20];
    for packed in [true, false] {
        let bundle = zipped(&[("a.apk", &zeros, packed), ("b.apk", &zeros, packed)]);
        assert!(is_too_large(unpacked((20 << 20) - 1, &bundle)));
        assert!(unpacked(20 << 20, &bundle).unwrap());
    }
}

/// Counts how much of an APK is read at once.
struct Counted {
    file: fs::File,
    most: Rc<RefCell<usize>>,
}

impl Read for Counted {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        let mut most = self.most.borrow_mut();
        *most = buffer.len().max(*most);
        self.file.read(buffer)
    }
}

impl Seek for Counted {
    fn seek(&mut self, to: SeekFrom) -> io::Result<u64> {
        self.file.seek(to)
    }
}

/// No part of a large file is ever in memory as a whole: not read so, and not handed out so.
#[test]
fn large_files_go_through_in_pieces() {
    let discord = Discord::new(9_000_000);
    let dir = tempfile::tempdir().unwrap();
    let most = Rc::new(RefCell::new(0));
    let mut apks: Vec<_> = discord
        .apks
        .iter()
        .map(|(name, apk)| {
            let path = dir.path().join(name);
            fs::write(&path, apk).unwrap();
            let file = Counted {
                file: fs::File::open(&path).unwrap(),
                most: Rc::clone(&most),
            };
            Checked::made_up(file, &discord.certificate()).unwrap()
        })
        .collect();
    let mut largest = 0;
    merge(&mut apks, &tiny_elf(&[]), Way::Beside, &pair(), |part| {
        if let Part::Bytes(bytes) = part {
            largest = largest.max(bytes.len());
        }
        Ok(())
    })
    .unwrap();
    assert!(
        *most.borrow() <= 2 << 20,
        "{} bytes read at once",
        most.borrow()
    );
    assert!(largest < 100_000, "{largest} bytes in one part");
}

/// The Android SDK's word on the one APK. CI's Android job has the SDK.
/// `cargo test -p phoecord-android-patcher sdk_accepts_the_one -- --ignored`
#[test]
#[ignore = "needs the Android SDK build-tools (35 or newer) and Java"]
fn sdk_accepts_the_one_apk() {
    let tool = |name: &str| {
        let ending = if cfg!(windows) { ".exe" } else { "" };
        sdk::find_tool(&format!("{name}{ending}")).unwrap()
    };
    let discord = Discord::new(3_000_000);
    let dir = tempfile::tempdir().unwrap();
    for (way, package) in [(Way::Instead, "com.discord"), (Way::Beside, BESIDE_PACKAGE)] {
        let apk = dir.path().join("one.apk");
        fs::write(&apk, one(&discord, &ALL, way).unwrap()).unwrap();
        let signer = sdk::ApkSigner::find(&dir.path().join("unused")).unwrap();
        println!("{}", signer.verify(&apk).unwrap());
        let run = |name: &str, args: &[&str]| {
            sdk::run(std::process::Command::new(tool(name)).args(args).arg(&apk)).unwrap()
        };
        run("zipalign", &["-c", "-P", "16", "4"]);
        let badging = run("aapt2", &["dump", "badging"]);
        println!("{badging}");
        assert!(badging.contains(&format!("package: name='{package}' versionCode='359024'")));
        assert!(badging.contains("native-code: 'arm64-v8a'"));
        let resources = run("aapt2", &["dump", "resources"]);
        println!("{resources}");
        for path in ["res/a.png", "res/a-xxhdpi.png", "res/c-xxhdpi.png"] {
            assert!(resources.contains(path), "{path}");
        }
    }
}

/// Writes the made-up APKs for a try of the page in a browser, large ones with
/// `PHOECORD_MADE_UP_SIZE` (bytes in each of two files), and prints their certificate.
#[test]
#[ignore = "writes files to PHOECORD_MADE_UP"]
fn writes_a_made_up_discord() {
    let dir = PathBuf::from(std::env::var_os("PHOECORD_MADE_UP").unwrap());
    let size = std::env::var("PHOECORD_MADE_UP_SIZE").map_or(0, |size| size.parse().unwrap());
    let discord = Discord::new(size);
    for (name, apk) in &discord.apks {
        fs::write(dir.join(format!("{name}.apk")), apk).unwrap();
    }
    fs::write(dir.join("libpcl.so"), tiny_elf(&["libc.so"])).unwrap();
    println!("certificate {}", discord.certificate());
}
