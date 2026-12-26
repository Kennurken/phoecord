//! `phoecord-android-patcher` for the page `/android` of our site, in a worker of the browser: files
//! the page has go in as `Blob`s, one signed APK comes out as one. Nothing leaves the phone.
//!
//! The browser keeps `Blob`s on the disk. They are read here 1 MB at a time, and the result is made
//! of ranges of them, so little memory is needed however large Discord is.
//!
//! An error is a JavaScript `Error` with the message `<code>: <text>`; the page has its own words
//! for each code.
#![cfg(all(target_family = "wasm", target_os = "unknown"))]

use std::cell::RefCell;
use std::fmt::Display;
use std::io::{self, Read, Seek, SeekFrom};
use std::rc::Rc;

use js_sys::{Array, Function, Uint8Array};
use phoecord_android_patcher::one::{self, Checked, Lack, Part, Refused, TooLarge, Way};
use phoecord_android_patcher::{Pair, Unfit};
use wasm_bindgen::prelude::*;
use web_sys::{Blob, BlobPropertyBag, FileReaderSync};

const WINDOW: u64 = 1 << 20;
/// Smaller new parts are put into the APK as arrays; thousands of `Blob`s of 60 bytes are slow.
const SMALL: usize = 64 << 10;

fn error(code: &str, text: impl Display) -> JsError {
    JsError::new(&format!("{code}: {text}"))
}

fn failed(what: anyhow::Error) -> JsError {
    error("failed", format!("{what:#}"))
}

/// What the browser said when it could not do something.
fn browser(what: JsValue) -> io::Error {
    io::Error::other(format!("{what:?}"))
}

fn refused(refused: &Refused) -> JsError {
    let code = match refused {
        Refused::Stranger => "stranger",
        Refused::Unfit(Unfit::NotApk(_)) => "not-apk",
        Refused::Unfit(Unfit::OtherPackage) => "other-app",
        Refused::Unfit(Unfit::Patched) => "patched",
        Refused::Unfit(Unfit::Signature(_)) => "changed",
    };
    error(code, refused)
}

/// Tells the page how many bytes were read, and of how many.
#[derive(Default)]
struct Meter {
    tell: Option<Function>,
    done: f64,
    all: f64,
}

impl Meter {
    fn add(&mut self, bytes: u64) {
        self.done += bytes as f64;
        if let Some(tell) = &self.tell {
            let share = (self.done / self.all).min(1.0);
            let _ = tell.call1(&JsValue::NULL, &share.into());
        }
    }
}

/// A `Blob` as a file.
struct Page {
    blob: Blob,
    size: u64,
    at: u64,
    reader: FileReaderSync,
    /// The part read last, and where it starts.
    window: Vec<u8>,
    start: u64,
    meter: Rc<RefCell<Meter>>,
}

impl Page {
    fn new(blob: Blob, meter: &Rc<RefCell<Meter>>) -> io::Result<Self> {
        Ok(Self {
            size: blob.size() as u64,
            blob,
            at: 0,
            reader: FileReaderSync::new().map_err(browser)?,
            window: Vec::new(),
            start: 0,
            meter: Rc::clone(meter),
        })
    }
}

impl Read for Page {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        if self.at >= self.size || buffer.is_empty() {
            return Ok(0);
        }
        if !(self.start..self.start + self.window.len() as u64).contains(&self.at) {
            let end = (self.at + WINDOW).min(self.size);
            let part = slice(&self.blob, self.at, end)?;
            let bytes = self.reader.read_as_array_buffer(&part).map_err(browser)?;
            self.window = Uint8Array::new(&bytes).to_vec();
            self.start = self.at;
            if self.window.is_empty() {
                return Err(io::ErrorKind::UnexpectedEof.into());
            }
            self.meter.borrow_mut().add(end - self.at);
        }
        let part = &self.window[(self.at - self.start) as usize..];
        let count = part.len().min(buffer.len());
        buffer[..count].copy_from_slice(&part[..count]);
        self.at += count as u64;
        Ok(count)
    }
}

impl Seek for Page {
    fn seek(&mut self, to: SeekFrom) -> io::Result<u64> {
        let at = match to {
            SeekFrom::Start(at) => Some(at),
            SeekFrom::End(by) => self.size.checked_add_signed(by),
            SeekFrom::Current(by) => self.at.checked_add_signed(by),
        };
        self.at = at.ok_or(io::ErrorKind::InvalidInput)?;
        Ok(self.at)
    }
}

fn slice(blob: &Blob, start: u64, end: u64) -> io::Result<Blob> {
    blob.slice_with_f64_and_f64(start as f64, end as f64)
        .map_err(browser)
}

/// Parts of a file to be, in the browser's hands.
#[derive(Default)]
struct Parts(Array);

impl Parts {
    fn add(&self, part: Part, inputs: &[Blob]) -> io::Result<()> {
        let part: JsValue = match part {
            Part::Copy { input, range } => slice(&inputs[input], range.start, range.end)?.into(),
            Part::Bytes(bytes) => {
                let bytes = Uint8Array::from(&bytes[..]);
                if bytes.length() as usize <= SMALL {
                    bytes.into()
                } else {
                    let one = Array::of1(&bytes);
                    Blob::new_with_u8_array_sequence(&one)
                        .map_err(browser)?
                        .into()
                }
            }
        };
        self.0.push(&part);
        Ok(())
    }

    fn whole(&self) -> io::Result<Blob> {
        let about = BlobPropertyBag::new();
        about.set_type("application/vnd.android.package-archive");
        Blob::new_with_blob_sequence_and_options(&self.0, &about).map_err(browser)
    }
}

/// The files of one Discord, as they are added.
#[wasm_bindgen]
#[derive(Default)]
pub struct Discord {
    apks: Vec<Checked<Page>>,
    blobs: Vec<Blob>,
    meter: Rc<RefCell<Meter>>,
    /// Whose files are taken instead of Discord's.
    #[cfg(feature = "made-up")]
    certificate: Option<String>,
}

#[wasm_bindgen]
impl Discord {
    #[wasm_bindgen(constructor)]
    pub fn new() -> Self {
        Self::default()
    }

    #[cfg(feature = "made-up")]
    #[wasm_bindgen(js_name = madeUp)]
    pub fn made_up(&mut self, certificate: String) {
        self.certificate = Some(certificate);
    }

    /// Adds an APK, or a bundle of some, once Discord's signature over all of it is checked.
    /// `progress` gets the share that is done, from 0 to 1.
    pub fn add(&mut self, file: Blob, progress: Function) -> Result<(), JsError> {
        let not_apk = |what: anyhow::Error| {
            let code = if what.is::<TooLarge>() {
                "too-large"
            } else {
                "not-apk"
            };
            error(code, format!("{what:#}"))
        };
        let mut inside: Vec<Parts> = Vec::new();
        let mut page = Page::new(file.clone(), &Rc::default())?;
        let source = [file.clone()];
        let is_bundle = one::unpack(&mut page, |number, part| {
            if number == inside.len() {
                inside.push(Parts::default());
            }
            Ok(inside[number].add(part, &source)?)
        })
        .map_err(not_apk)?;
        let apks = if is_bundle {
            inside
                .iter()
                .map(Parts::whole)
                .collect::<io::Result<Vec<_>>>()?
        } else {
            vec![file]
        };

        *self.meter.borrow_mut() = Meter {
            tell: Some(progress),
            done: 0.0,
            all: apks.iter().map(Blob::size).sum(),
        };
        for apk in apks {
            let page = Page::new(apk.clone(), &self.meter)?;
            let checked = self.check(page).map_err(|error| refused(&error))?;
            self.apks.push(checked);
            self.blobs.push(apk);
        }
        Ok(())
    }

    fn check(&self, page: Page) -> Result<Checked<Page>, Refused> {
        #[cfg(feature = "made-up")]
        if let Some(certificate) = &self.certificate {
            return Checked::made_up(page, certificate);
        }
        Checked::new(page)
    }

    /// What is still missing, or wrong with the files together: a code, none when all is there.
    pub fn lacks(&self) -> Option<String> {
        let lack = one::sort(self.apks.iter().map(Checked::about)).err()?;
        let code = match lack {
            Lack::Base => "base",
            Lack::Library => "library",
            Lack::Density => "density",
            Lack::Versions => "versions",
            Lack::Unknown(_) => "unknown",
        };
        Some(code.to_owned())
    }

    /// The names of the splits that are there; `base` for the main one.
    pub fn splits(&self) -> Vec<String> {
        let name = |apk: &Checked<Page>| apk.about().split.clone();
        self.apks
            .iter()
            .map(|apk| name(apk).unwrap_or_else(|| "base".to_owned()))
            .collect()
    }

    /// The build number of Discord, such as 359024.
    pub fn version(&self) -> Option<f64> {
        Some(self.apks.first()?.about().version_code as f64)
    }

    /// The one signed APK: beside the normal Discord or instead of it.
    pub fn build(
        &mut self,
        loader: &[u8],
        keystore: &[u8],
        beside: bool,
        progress: Function,
    ) -> Result<Blob, JsError> {
        let pair = pair(keystore)?;
        // All of it once for the signature, and the library, the largest, once more.
        let size = |name: &str| {
            let sizes = self.splits().into_iter().zip(&self.blobs);
            let of_name = sizes.filter(|(split, _)| name.is_empty() || split == name);
            of_name.map(|(_, blob)| blob.size()).sum::<f64>()
        };
        let all = size("") + size("config.arm64_v8a");
        *self.meter.borrow_mut() = Meter {
            tell: Some(progress),
            done: 0.0,
            all,
        };
        let way = if beside { Way::Beside } else { Way::Instead };
        let parts = Parts::default();
        let blobs = &self.blobs;
        one::merge(&mut self.apks, loader, way, &pair, |part| {
            Ok(parts.add(part, blobs)?)
        })
        .map_err(failed)?;
        Ok(parts.whole()?)
    }
}

fn pair(keystore: &[u8]) -> Result<Pair, JsError> {
    Pair::from_keystore(keystore)
        .map_err(|what| error("key", format!("{what:#}")))?
        .ok_or_else(|| error("key", "a kind of key that can't be used here"))
}

/// A new signing key, as the bytes of a keystore.
#[wasm_bindgen(js_name = newKey)]
pub fn new_key() -> Result<Vec<u8>, JsError> {
    phoecord_android_patcher::new_keystore().map_err(failed)
}

/// Whether these are the bytes of a keystore of ours; an error if not.
#[wasm_bindgen(js_name = checkKey)]
pub fn check_key(keystore: &[u8]) -> Result<(), JsError> {
    pair(keystore).map(drop)
}
