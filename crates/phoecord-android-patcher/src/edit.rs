//! `base.apk`'s binary `AndroidManifest.xml` changed so that the one APK installs: without what
//! asks for splits and, for a Discord beside the normal one, under a package name of its own.
//!
//! Third-party code (EUPL-1.2): see LICENSES/.
//!
//! Two apps on one phone cannot share a package name, the authority of a content provider or a
//! permission they declare, so all of these get the new name. The names of classes stay: the code
//! is Discord's.

use std::collections::HashSet;

use anyhow::{Context, bail, ensure};

use crate::apk::PACKAGE;
use crate::bytes::{Bytes, len32, put};
use crate::pool::{Pool, STRINGS};

const XML: u16 = 0x0003;
const RESOURCES: u16 = 0x0180;
const START: u16 = 0x0102;
const END: u16 = 0x0103;
/// "No string".
const NONE: u32 = u32::MAX;

// Kinds of value.
const REFERENCE: u8 = 0x01;
const TEXT: u8 = 0x03;
const BOOLEAN: u8 = 0x12;

// Android knows its own attributes by these numbers, whatever their names in the file are.
const LABEL: u32 = 0x0101_0001;
const NAME: u32 = 0x0101_0003;
const MANAGE_SPACE_ACTIVITY: u32 = 0x0101_0004;
const PERMISSION: u32 = 0x0101_0006;
const READ_PERMISSION: u32 = 0x0101_0007;
const WRITE_PERMISSION: u32 = 0x0101_0008;
const TASK_AFFINITY: u32 = 0x0101_0012;
const AUTHORITIES: u32 = 0x0101_0018;
const VALUE: u32 = 0x0101_0024;
const TARGET_ACTIVITY: u32 = 0x0101_0202;
const BACKUP_AGENT: u32 = 0x0101_027F;
const PARENT_ACTIVITY: u32 = 0x0101_03A7;
const COMPONENT_FACTORY: u32 = 0x0101_057A;
const IS_SPLIT_REQUIRED: u32 = 0x0101_0591;
const REQUIRED_SPLIT_TYPES: u32 = 0x0101_064E;
const SPLIT_TYPES: u32 = 0x0101_064F;

/// Google's library for splits closes the app when this says that some are missing.
const SPLITS_REQUIRED: &str = "com.android.vending.splits.required";

/// Another app than Discord's own.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Rename<'a> {
    pub package: &'a str,
    /// What the phone shows under the icon.
    pub label: &'a str,
}

/// What an element's attribute says.
#[derive(Clone)]
struct Attribute<'a> {
    /// Its number, or 0 for one that is not Android's own.
    id: u32,
    name: String,
    text: Option<String>,
    kind: u8,
    data: u32,
    /// All of it, 20 bytes.
    raw: &'a [u8],
}

struct Element<'a> {
    tag: String,
    /// All of it up to the first attribute, and what follows the last.
    head: &'a [u8],
    tail: &'a [u8],
    attributes: Vec<Attribute<'a>>,
}

impl<'a> Element<'a> {
    fn parse(chunk: &'a [u8], strings: &Pool<'_>, known: &[u32]) -> anyhow::Result<Self> {
        let bytes = Bytes(chunk);
        let text = |index: u32| strings.string(index as usize);
        let first = 16 + usize::from(bytes.u16(24)?);
        let size = usize::from(bytes.u16(26)?);
        let count = usize::from(bytes.u16(28)?);
        ensure!(size == 20 && first >= 36, "attributes of another size");
        let mut attributes = Vec::with_capacity(count);
        for index in 0..count {
            let at = first + size * index;
            let (name, kind) = (bytes.u32(at + 4)?, bytes.u8(at + 15)?);
            let data = bytes.u32(at + 16)?;
            attributes.push(Attribute {
                id: known.get(name as usize).copied().unwrap_or(0),
                name: text(name)?,
                text: (kind == TEXT).then(|| text(data)).transpose()?,
                kind,
                data,
                raw: bytes.slice(at..at + size)?,
            });
        }
        Ok(Self {
            tag: text(bytes.u32(20)?)?,
            head: bytes.slice(0..first)?,
            tail: chunk.get(first + size * count..).context("cut short")?,
            attributes,
        })
    }

    fn text(&self, id: u32) -> Option<&str> {
        self.attributes
            .iter()
            .find(|attribute| attribute.id == id)?
            .text
            .as_deref()
    }

    /// Whether its `android:name` is one of the app's classes.
    fn is_component(&self) -> bool {
        matches!(
            &*self.tag,
            "application" | "activity" | "activity-alias" | "service" | "receiver" | "provider"
        )
    }

    /// The element with the attributes that `change` keeps, each as it says.
    fn write(
        &self,
        out: &mut Vec<u8>,
        mut change: impl FnMut(&Attribute<'_>) -> anyhow::Result<Change>,
    ) -> anyhow::Result<()> {
        let start = out.len();
        out.extend(self.head);
        // Where each attribute is now, counted from 1.
        let mut places = Vec::with_capacity(self.attributes.len());
        let mut kept = 0u16;
        for attribute in &self.attributes {
            let mut raw = attribute.raw.to_vec();
            match change(attribute)? {
                Change::Keep => {}
                Change::Drop => {
                    places.push(0);
                    continue;
                }
                Change::Text(index) => {
                    put(&mut raw, 8, index)?;
                    raw[12..16].copy_from_slice(&[8, 0, 0, TEXT]);
                    put(&mut raw, 16, index)?;
                }
                Change::False => {
                    put(&mut raw, 8, NONE)?;
                    raw[12..16].copy_from_slice(&[8, 0, 0, BOOLEAN]);
                    put(&mut raw, 16, 0)?;
                }
            }
            kept += 1;
            places.push(kept);
            out.extend(raw);
        }
        out.extend(self.tail);
        let size = len32(out.len() - start)?;
        let element = &mut out[start..];
        put(element, 4, size)?;
        element[28..30].copy_from_slice(&kept.to_le_bytes());
        // Which attribute is the id, the class and the style, counted from 1; 0 for none.
        for field in [30, 32, 34] {
            let old = usize::from(Bytes(element).u16(field)?);
            let new = match old.checked_sub(1) {
                Some(index) => *places.get(index).context("cut short")?,
                None => 0,
            };
            element[field..field + 2].copy_from_slice(&new.to_le_bytes());
        }
        Ok(())
    }
}

enum Change {
    Keep,
    Drop,
    /// The string with this number.
    Text(u32),
    False,
}

/// What of the manifest is known before anything is written.
struct Names<'a> {
    rename: Rename<'a>,
    /// The permissions the app itself declares.
    permissions: HashSet<String>,
    /// The resource that holds the app's name.
    label: Option<u32>,
}

impl Names<'_> {
    /// A name that starts with the package's, with the new one; none for any other.
    fn own(&self, name: &str) -> Option<String> {
        let rest = name.strip_prefix(PACKAGE)?;
        (rest.is_empty() || rest.starts_with('.')).then(|| format!("{}{rest}", self.rename.package))
    }

    /// A name that no other app may have.
    fn unique(&self, name: &str) -> String {
        self.own(name)
            .unwrap_or_else(|| format!("{}.{name}", self.rename.package))
    }

    /// The new text of an attribute, if it gets one. `asked` is inside `<queries>`, which speaks of
    /// other apps.
    fn text(
        &self,
        element: &Element<'_>,
        attribute: &Attribute<'_>,
        asked: bool,
    ) -> Option<String> {
        let is_label = attribute.id == LABEL
            && attribute.kind == REFERENCE
            && Some(attribute.data) == self.label;
        if is_label {
            return Some(self.rename.label.to_owned());
        }
        let text = attribute.text.as_deref().filter(|text| !text.is_empty())?;
        let permission = || {
            self.permissions
                .contains(text)
                .then(|| self.unique(text))
                .or_else(|| self.own(text))
        };
        match attribute.id {
            0 if element.tag == "manifest" && attribute.name == "package" => {
                Some(self.rename.package.to_owned())
            }
            AUTHORITIES if !asked => Some(
                text.split(';')
                    .map(|name| self.unique(name))
                    .collect::<Vec<_>>()
                    .join(";"),
            ),
            NAME if matches!(
                &*element.tag,
                "permission"
                    | "permission-group"
                    | "permission-tree"
                    | "uses-permission"
                    | "uses-permission-sdk-23"
            ) =>
            {
                permission()
            }
            PERMISSION | READ_PERMISSION | WRITE_PERMISSION => permission(),
            TASK_AFFINITY => self.own(text),
            // A class named without its package is looked for in the app's, which is another now.
            NAME if element.is_component() => full_class(text),
            MANAGE_SPACE_ACTIVITY
            | TARGET_ACTIVITY
            | BACKUP_AGENT
            | PARENT_ACTIVITY
            | COMPONENT_FACTORY => full_class(text),
            _ => None,
        }
    }
}

fn full_class(name: &str) -> Option<String> {
    if name.starts_with('.') {
        Some(format!("{PACKAGE}{name}"))
    } else if name.contains('.') {
        None
    } else {
        Some(format!("{PACKAGE}.{name}"))
    }
}

/// The manifest of the one APK: `rename` is none for Discord's own package name.
pub fn one_apk(manifest: &[u8], rename: Option<Rename<'_>>) -> anyhow::Result<Vec<u8>> {
    let bytes = Bytes(manifest);
    ensure!(bytes.u16(0)? == XML, "not a binary manifest");
    let header = usize::from(bytes.u16(2)?);
    let chunks = bytes.chunks(header)?;
    let mut strings = None;
    let mut known = Vec::new();
    let mut elements = Vec::with_capacity(chunks.len());
    for (kind, chunk) in &chunks {
        let mut element = None;
        match *kind {
            STRINGS if strings.is_none() => strings = Some(Pool::parse(chunk)?),
            STRINGS => bail!("it has two tables of texts"),
            RESOURCES => {
                let first = usize::from(Bytes(chunk).u16(2)?);
                let ids = chunk.get(first..).context("cut short")?;
                known = ids
                    .as_chunks()
                    .0
                    .iter()
                    .map(|id| u32::from_le_bytes(*id))
                    .collect();
            }
            START => {
                let strings = strings.as_ref().context("no texts")?;
                element = Some(Element::parse(chunk, strings, &known)?);
            }
            _ => {}
        }
        elements.push(element);
    }
    let mut strings = strings.context("no texts")?;

    let names = rename.map(|rename| {
        let all = || elements.iter().flatten();
        Names {
            rename,
            permissions: all()
                .filter(|element| element.tag == "permission")
                .filter_map(|element| element.text(NAME).map(str::to_owned))
                .collect(),
            label: all()
                .filter(|element| element.tag == "application")
                .flat_map(|element| &element.attributes)
                .find(|attribute| attribute.id == LABEL && attribute.kind == REFERENCE)
                .map(|attribute| attribute.data),
        }
    });

    let mut out = Vec::with_capacity(manifest.len() + 4096);
    let mut asked = false;
    for ((kind, chunk), element) in chunks.iter().zip(&elements) {
        let Some(element) = element else {
            if *kind == END {
                let tag = strings.string(Bytes(chunk).place(20)?)?;
                asked &= tag != "queries";
            }
            // The table of texts comes last, once all new ones are known.
            if *kind != STRINGS {
                out.extend(*chunk);
            }
            continue;
        };
        asked |= element.tag == "queries";
        let needs_splits =
            element.tag == "meta-data" && element.text(NAME) == Some(SPLITS_REQUIRED);
        element.write(&mut out, |attribute| {
            if matches!(
                attribute.id,
                IS_SPLIT_REQUIRED | REQUIRED_SPLIT_TYPES | SPLIT_TYPES
            ) {
                return Ok(Change::Drop);
            }
            if needs_splits && attribute.id == VALUE {
                return Ok(Change::False);
            }
            let text = names
                .as_ref()
                .and_then(|names| names.text(element, attribute, asked));
            match text {
                Some(text) if attribute.text.as_ref() != Some(&text) => {
                    Ok(Change::Text(strings.push(&text)?))
                }
                _ => Ok(Change::Keep),
            }
        })?;
    }
    let strings = strings.build()?;
    let mut whole = [bytes.slice(0..header)?, &strings, &out].concat();
    let size = len32(whole.len())?;
    put(&mut whole, 4, size)?;
    Ok(whole)
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::fixtures::{Node, Value, node, xml};

    /// Every attribute of every element, as `tag@number-or-name=value`.
    fn said(manifest: &[u8]) -> Vec<String> {
        let bytes = Bytes(manifest);
        let chunks = bytes.chunks(8).unwrap();
        let strings = Pool::parse(chunks[0].1).unwrap();
        let known: Vec<u32> = chunks[1].1[8..]
            .as_chunks()
            .0
            .iter()
            .map(|id| u32::from_le_bytes(*id))
            .collect();
        let mut all = Vec::new();
        for (kind, chunk) in &chunks {
            if *kind != START {
                continue;
            }
            let element = Element::parse(chunk, &strings, &known).unwrap();
            for a in &element.attributes {
                let value = match (&a.text, a.kind) {
                    (Some(text), _) => text.clone(),
                    (None, REFERENCE) => format!("@{:x}", a.data),
                    (None, _) => a.data.to_string(),
                };
                all.push(format!("{}@{}={value}", element.tag, a.name));
            }
        }
        all
    }

    /// Everything a rename has to think of.
    pub(crate) fn discord() -> Node {
        use Value::{Bool, Number, Ref, Text};
        let named = |tag, name| node(tag, &[(NAME, "name", Text(name))], vec![]);
        node(
            "manifest",
            &[
                (0x0101_021B, "versionCode", Number(359_024)),
                (0x0101_021C, "versionName", Text("359.24 - Stable")),
                (IS_SPLIT_REQUIRED, "isSplitRequired", Bool(true)),
                (
                    REQUIRED_SPLIT_TYPES,
                    "requiredSplitTypes",
                    Text("base__abi,base__density"),
                ),
                (SPLIT_TYPES, "splitTypes", Text("")),
                (0, "package", Text("com.discord")),
            ],
            vec![
                node(
                    "uses-sdk",
                    &[
                        (0x0101_020C, "minSdkVersion", Number(28)),
                        (0x0101_0270, "targetSdkVersion", Number(35)),
                    ],
                    vec![],
                ),
                named("permission", "com.discord.permission.PUSH"),
                named("permission", "org.other.PERMISSION"),
                named("uses-permission", "com.discord.permission.PUSH"),
                named("uses-permission", "android.permission.INTERNET"),
                node(
                    "queries",
                    &[],
                    vec![node(
                        "provider",
                        &[(AUTHORITIES, "authorities", Text("org.other.app"))],
                        vec![],
                    )],
                ),
                node(
                    "application",
                    &[
                        (LABEL, "label", Ref(0x7F01_0000)),
                        (NAME, "name", Text(".App")),
                        (0x0101_04EA, "extractNativeLibs", Bool(false)),
                        (
                            COMPONENT_FACTORY,
                            "appComponentFactory",
                            Text("androidx.core.app.CoreComponentFactory"),
                        ),
                    ],
                    vec![
                        node(
                            "meta-data",
                            &[
                                (NAME, "name", Text(SPLITS_REQUIRED)),
                                (VALUE, "value", Bool(true)),
                            ],
                            vec![],
                        ),
                        node(
                            "activity",
                            &[
                                (LABEL, "label", Ref(0x7F01_0000)),
                                (NAME, "name", Text("com.discord.main.MainActivity")),
                                (TASK_AFFINITY, "taskAffinity", Text("com.discord.main")),
                            ],
                            vec![named("action", "com.discord.action.OPEN")],
                        ),
                        node(
                            "service",
                            &[
                                (NAME, "name", Text("Push")),
                                (PERMISSION, "permission", Text("org.other.PERMISSION")),
                            ],
                            vec![],
                        ),
                        node(
                            "provider",
                            &[
                                (NAME, "name", Text("com.discord.Files")),
                                (
                                    AUTHORITIES,
                                    "authorities",
                                    Text("com.discord.files;org.library.files"),
                                ),
                            ],
                            vec![],
                        ),
                    ],
                ),
            ],
        )
    }

    #[test]
    fn it_no_longer_asks_for_splits() {
        let old = xml(&discord());
        let new = one_apk(&old, None).unwrap();
        let (old, new) = (said(&old), said(&new));
        let gone: Vec<_> = old.iter().filter(|line| !new.contains(line)).collect();
        assert_eq!(
            gone,
            [
                "manifest@isSplitRequired=4294967295",
                "manifest@requiredSplitTypes=base__abi,base__density",
                "manifest@splitTypes=",
                "meta-data@value=4294967295",
            ]
        );
        let added: Vec<_> = new.iter().filter(|line| !old.contains(line)).collect();
        assert_eq!(added, ["meta-data@value=0"]);
    }

    #[test]
    fn beside_discord_everything_of_its_own_has_another_name() {
        let old = xml(&discord());
        let rename = Rename {
            package: "dev.example",
            label: "Beside",
        };
        let new = one_apk(&old, Some(rename)).unwrap();
        assert_eq!(crate::manifest::read(&new).unwrap().package, "dev.example");
        let (old, new) = (said(&one_apk(&old, None).unwrap()), said(&new));
        let added: Vec<_> = new.iter().filter(|line| !old.contains(line)).collect();
        assert_eq!(
            added,
            [
                "manifest@package=dev.example",
                "permission@name=dev.example.permission.PUSH",
                "permission@name=dev.example.org.other.PERMISSION",
                "uses-permission@name=dev.example.permission.PUSH",
                "application@label=Beside",
                "application@name=com.discord.App",
                "activity@label=Beside",
                "activity@taskAffinity=dev.example.main",
                "service@name=com.discord.Push",
                "service@permission=dev.example.org.other.PERMISSION",
                "provider@authorities=dev.example.files;dev.example.org.library.files",
            ]
        );
        assert_eq!(old.len(), new.len());
        for kept in [
            "activity@name=com.discord.main.MainActivity",
            "action@name=com.discord.action.OPEN",
            "provider@authorities=org.other.app",
        ] {
            assert!(new.iter().any(|line| line == kept), "{kept}");
        }
    }

    #[test]
    fn a_damaged_manifest_does_not_panic() {
        let whole = xml(&discord());
        let rename = Rename {
            package: "dev.example",
            label: "Beside",
        };
        for at in 0..whole.len() {
            let _ = one_apk(&whole[..at], Some(rename));
            for bad in [0, 1, 0x7F, 0xFF] {
                let mut bytes = whole.clone();
                bytes[at] = bad;
                let _ = one_apk(&bytes, Some(rename));
            }
        }
    }
}
