//! The microphone VoiceMessages records from (P.14): the default input device through winmm's
//! `waveIn`, 16-bit mono at [`RATE`] (the wave mapper converts from what the device gives).
//!
//! [`WaveIn::start`] opens the device on a thread of its own and says whether that worked; the
//! thread keeps four buffers of 100 ms queued, wakes on the device's event and copies each full
//! buffer into the take. A take keeps at most [`MAX_MS`] of sound and drops what comes after
//! (the plugin stops it there). [`WaveIn::stop`] ends the thread, which hands back the take:
//! `waveInReset` returns the buffer that was filling, so the take ends where the click was.
//! Nothing is written to disk.

use phoecord_plugins::voice_messages::{MAX_MS, Microphone, RATE};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc;
use std::sync::{Arc, Mutex, PoisonError};
use std::thread::JoinHandle;
use windows_sys::Win32::Foundation::{CloseHandle, HANDLE};
use windows_sys::Win32::Media::Audio::{
    CALLBACK_EVENT, HWAVEIN, WAVE_FORMAT_PCM, WAVE_MAPPER, WAVEFORMATEX, WAVEHDR, WHDR_DONE,
    waveInAddBuffer, waveInClose, waveInOpen, waveInPrepareHeader, waveInReset, waveInStart,
    waveInUnprepareHeader,
};
use windows_sys::Win32::Media::MMSYSERR_NOERROR;
use windows_sys::Win32::System::Threading::{CreateEventW, WaitForSingleObject};

/// Buffers queued on the device at once.
const BUFFERS: usize = 4;
/// Samples in one buffer: 100 ms.
const BUFFER_SAMPLES: usize = (RATE / 10) as usize;
/// The most samples a take keeps.
const MAX_SAMPLES: usize = (MAX_MS * RATE as u64 / 1000) as usize;

/// What has been recorded so far, capped at [`MAX_SAMPLES`].
#[derive(Default)]
struct Take {
    samples: Vec<i16>,
}

impl Take {
    fn push(&mut self, part: &[i16]) {
        let room = MAX_SAMPLES.saturating_sub(self.samples.len());
        self.samples
            .extend_from_slice(&part[..part.len().min(room)]);
    }

    fn ms(&self) -> u64 {
        self.samples.len() as u64 * 1000 / u64::from(RATE)
    }

    /// The samples from -1 to 1.
    fn into_samples(self) -> Vec<f32> {
        self.samples
            .into_iter()
            .map(|s| f32::from(s) / 32768.0)
            .collect()
    }
}

struct Running {
    stop: Arc<AtomicBool>,
    thread: JoinHandle<Take>,
}

/// The default input device.
#[derive(Default)]
pub struct WaveIn {
    running: Mutex<Option<Running>>,
    recorded_ms: Arc<AtomicU64>,
}

impl WaveIn {
    pub fn new() -> WaveIn {
        WaveIn::default()
    }
}

impl Microphone for WaveIn {
    fn start(&self) -> Result<(), String> {
        let mut running = self.running.lock().unwrap_or_else(PoisonError::into_inner);
        if running.is_some() {
            return Err("already recording".into());
        }
        let stop = Arc::new(AtomicBool::new(false));
        let recorded = self.recorded_ms.clone();
        recorded.store(0, Ordering::SeqCst);
        let (opened, opened_rx) = mpsc::channel();
        let thread = {
            let stop = stop.clone();
            std::thread::Builder::new()
                .name("phoecord-microphone".into())
                .spawn(move || record(&stop, &recorded, &opened))
                .map_err(|e| e.to_string())?
        };
        match opened_rx.recv() {
            Ok(Ok(())) => {
                *running = Some(Running { stop, thread });
                Ok(())
            }
            Ok(Err(e)) => {
                let _ = thread.join();
                Err(e)
            }
            Err(_) => Err("the recording thread ended".into()),
        }
    }

    fn recorded_ms(&self) -> u64 {
        self.recorded_ms.load(Ordering::SeqCst)
    }

    fn stop(&self) -> Vec<f32> {
        let running = self
            .running
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take();
        let Some(Running { stop, thread }) = running else {
            return Vec::new();
        };
        stop.store(true, Ordering::SeqCst);
        thread.join().map(Take::into_samples).unwrap_or_default()
    }
}

/// The device, its event and its buffers; closed on drop.
struct Device {
    handle: HWAVEIN,
    event: HANDLE,
    /// Boxed: the device holds each header's address until it is unprepared.
    #[allow(clippy::vec_box)]
    headers: Vec<Box<WAVEHDR>>,
    buffers: Vec<Vec<i16>>,
}

impl Device {
    fn open() -> Result<Device, String> {
        let format = WAVEFORMATEX {
            wFormatTag: WAVE_FORMAT_PCM as u16,
            nChannels: 1,
            nSamplesPerSec: RATE,
            nAvgBytesPerSec: RATE * 2,
            nBlockAlign: 2,
            wBitsPerSample: 16,
            cbSize: 0,
        };
        // SAFETY: an auto-reset event with no name and default security; checked for null.
        let event = unsafe { CreateEventW(std::ptr::null(), 0, 0, std::ptr::null()) };
        if event.is_null() {
            return Err("CreateEventW failed".into());
        }
        let mut handle: HWAVEIN = std::ptr::null_mut();
        // SAFETY: `handle` and `format` outlive the call; the callback is the event created above,
        // which stays open until the device is closed (`Drop`).
        let opened = unsafe {
            waveInOpen(
                &mut handle,
                WAVE_MAPPER,
                &format,
                event as usize,
                0,
                CALLBACK_EVENT,
            )
        };
        if opened != MMSYSERR_NOERROR {
            // SAFETY: the event created above, not used by anything else.
            unsafe { CloseHandle(event) };
            return Err(match opened {
                // MMSYSERR_BADDEVICEID, MMSYSERR_NODRIVER, WAVERR_BADFORMAT.
                2 | 6 => "no microphone".into(),
                32 => "the microphone does not record 16-bit mono".into(),
                code => format!("waveInOpen error {code}"),
            });
        }
        let mut device = Device {
            handle,
            event,
            headers: Vec::with_capacity(BUFFERS),
            buffers: (0..BUFFERS).map(|_| vec![0i16; BUFFER_SAMPLES]).collect(),
        };
        for i in 0..BUFFERS {
            let mut header = Box::new(WAVEHDR {
                lpData: device.buffers[i].as_mut_ptr().cast(),
                dwBufferLength: (BUFFER_SAMPLES * 2) as u32,
                dwBytesRecorded: 0,
                dwUser: 0,
                dwFlags: 0,
                dwLoops: 0,
                lpNext: std::ptr::null_mut(),
                reserved: 0,
            });
            // SAFETY: the header and its buffer are heap allocations owned by `device`, which
            // unprepares them before freeing them (`Drop`).
            let prepared =
                unsafe { waveInPrepareHeader(handle, &mut *header, size_of::<WAVEHDR>() as u32) };
            if prepared != MMSYSERR_NOERROR {
                return Err(format!("waveInPrepareHeader error {prepared}"));
            }
            device.headers.push(header);
            device.queue(i)?;
        }
        // SAFETY: an open device with its buffers queued.
        let started = unsafe { waveInStart(handle) };
        if started != MMSYSERR_NOERROR {
            return Err(format!("waveInStart error {started}"));
        }
        Ok(device)
    }

    /// Give buffer `i` (prepared) back to the device.
    fn queue(&mut self, i: usize) -> Result<(), String> {
        // SAFETY: header `i` is prepared and owned by `self` (see `open`).
        let added = unsafe {
            waveInAddBuffer(
                self.handle,
                &mut *self.headers[i],
                size_of::<WAVEHDR>() as u32,
            )
        };
        if added == MMSYSERR_NOERROR {
            Ok(())
        } else {
            Err(format!("waveInAddBuffer error {added}"))
        }
    }

    /// Copy every buffer the device is done with into `take`; give it back when `requeue`.
    fn collect(&mut self, take: &mut Take, requeue: bool) -> Result<(), String> {
        for i in 0..BUFFERS {
            // The device sets the flag on another thread; read it as it is now. `WAVEHDR` is
            // packed, so the field is read through a raw pointer, unaligned.
            let field = &raw const self.headers[i].dwFlags;
            // SAFETY: a valid field of a header owned by `self`, read without alignment.
            let flags = unsafe { field.read_unaligned() };
            if flags & WHDR_DONE == 0 {
                continue;
            }
            let bytes = self.headers[i].dwBytesRecorded as usize;
            take.push(&self.buffers[i][..(bytes / 2).min(BUFFER_SAMPLES)]);
            self.headers[i].dwFlags &= !WHDR_DONE;
            if requeue {
                self.queue(i)?;
            }
        }
        Ok(())
    }
}

impl Drop for Device {
    fn drop(&mut self) {
        // SAFETY: the device opened in `open`; reset returns every queued buffer, so each header
        // can be unprepared before its memory is freed with `self`; then the device and its event
        // are closed, once.
        unsafe {
            waveInReset(self.handle);
            for header in &mut self.headers {
                waveInUnprepareHeader(self.handle, &mut **header, size_of::<WAVEHDR>() as u32);
            }
            waveInClose(self.handle);
            CloseHandle(self.event);
        }
    }
}

/// The recording thread: open, say so, record until `stop`, give the take.
fn record(
    stop: &AtomicBool,
    recorded_ms: &AtomicU64,
    opened: &mpsc::Sender<Result<(), String>>,
) -> Take {
    let mut device = match Device::open() {
        Ok(device) => device,
        Err(e) => {
            let _ = opened.send(Err(e));
            return Take::default();
        }
    };
    let _ = opened.send(Ok(()));
    let mut take = Take::default();
    while !stop.load(Ordering::SeqCst) {
        // SAFETY: the device's own event, open while `device` lives.
        unsafe { WaitForSingleObject(device.event, 50) };
        if device.collect(&mut take, true).is_err() {
            break;
        }
        recorded_ms.store(take.ms(), Ordering::SeqCst);
    }
    // SAFETY: the open device; the buffer it was filling comes back marked done.
    unsafe { waveInReset(device.handle) };
    let _ = device.collect(&mut take, false);
    take
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_take_is_capped_and_turned_into_samples() {
        let mut take = Take::default();
        take.push(&[16384, -32768, 0]);
        assert_eq!(take.ms(), 0);
        take.push(&vec![0; BUFFER_SAMPLES]);
        assert_eq!(take.ms(), 100);
        take.push(&vec![1; MAX_SAMPLES]);
        assert_eq!(take.samples.len(), MAX_SAMPLES);
        assert_eq!(take.ms(), MAX_MS);
        assert_eq!(&take.into_samples()[..3], [0.5, -1.0, 0.0]);
    }

    #[test]
    fn stop_without_a_start_gives_nothing() {
        let mic = WaveIn::new();
        assert!(mic.stop().is_empty());
        assert_eq!(mic.recorded_ms(), 0);
    }
}
