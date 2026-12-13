//! MessageLogger's marks on the proxy transport: the proxy runs the plugin, so the loader's
//! message rows had nothing to draw. This keeps a `logger.sub` connection to the proxy, which
//! pushes every mark (`logger.push`), and puts them into the loader's own
//! `phoecord_plugins::message_logger::shared_marks`, which the row hooks read as in an
//! in-process launch. While the connection lives the proxy's plugin leaves the messages' text
//! alone and drops the deletions it keeps (Sunbird's behaviour); when it ends the text carries
//! the marks again. Started only where the row hooks know which message a row draws
//! ([`super::message_row::rows_known`]), so a build without that keeps the text lines.
//!
//! The same shape as the menu gate's push (`super::menu_gate`).

use crate::ipc::{self, Msg, WireMark};
use phoecord_plugins::message_logger::{Change, Mark, Marks, Version, rfc3339};
use std::io::BufRead;
#[cfg(native_hooks)]
use std::sync::OnceLock;
#[cfg(native_hooks)]
use std::time::{Duration, Instant};

#[cfg(native_hooks)]
const RECONNECT: Duration = Duration::from_secs(2);
#[cfg(native_hooks)]
const RECONNECT_MAX: Duration = Duration::from_secs(30);

/// The mark a pushed one stands for.
pub fn mark_of(wire: &WireMark) -> Mark {
    let changes: Vec<Change> = wire
        .changes
        .iter()
        .map(|c| Change {
            text: c.text.clone(),
            removed: c.removed,
            at: c.at,
        })
        .collect();
    Mark {
        deleted: wire.deleted,
        deleted_at: wire.deleted_at,
        channel_id: wire.channel,
        posted_at: wire.posted_at.clone(),
        history: changes
            .iter()
            .filter(|c| !c.removed)
            .map(|c| Version {
                content: c.text.clone(),
                at: Some(rfc3339(c.at / 1000)),
            })
            .collect(),
        changes,
        current: Version {
            content: wire.current.clone().unwrap_or_default(),
            at: None,
        },
        ..Mark::default()
    }
}

/// Applies one `logger.push` to `marks`.
pub fn apply(marks: &Marks, reset: bool, put: &[WireMark], remove: &[u64]) {
    if reset {
        marks.clear();
    }
    for wire in put {
        marks.put(wire.id, mark_of(wire));
    }
    for id in remove {
        marks.forget(*id);
    }
}

/// Reads `logger.push` lines from `r` into `marks` until the connection ends. Returns why.
pub fn read_pushes<R: BufRead>(r: &mut R, marks: &Marks) -> String {
    loop {
        match ipc::read_line(r) {
            Err(e) => return format!("read failed: {e}"),
            Ok(Err(e)) => return format!("bad line: {e}"),
            Ok(Ok(ipc::Read1::Eof)) => return "closed".into(),
            Ok(Ok(ipc::Read1::Line(l))) => match ipc::decode_line(&l) {
                Ok(Msg::LoggerPush {
                    reset,
                    marks: put,
                    remove,
                }) => apply(marks, reset, &put, &remove),
                Ok(_) => {}
                Err(e) => return format!("bad line: {e}"),
            },
        }
    }
}

/// Keeps the push connection: subscribes, reads until it breaks, tries again with a growing
/// pause (an older proxy drops the subscription at once). The marks go when it breaks: the
/// proxy writes them into the text again meanwhile.
#[cfg(native_hooks)]
fn subscribe_forever() {
    use std::io::{BufReader, Write};
    let marks = phoecord_plugins::message_logger::shared_marks();
    let mut pause = RECONNECT;
    let mut id = 0;
    let mut said = false;
    loop {
        let began = Instant::now();
        let Ok(name) = crate::pipe::current_pipe_name() else {
            return;
        };
        if crate::worker::in_process().is_some() {
            return;
        }
        if let Ok(mut f) = crate::pipe::connect_waiting(&name) {
            id += 1;
            if let Ok(line) = ipc::encode_line(&Msg::LoggerSub { id })
                && f.write_all(&line).and_then(|()| f.flush()).is_ok()
            {
                let why = read_pushes(&mut BufReader::new(f), &marks);
                if !said || began.elapsed() > RECONNECT_MAX {
                    crate::log::Logger::from_env()
                        .log(&format!("message logger: marks push ended ({why})"));
                    said = true;
                }
            }
            marks.clear();
        }
        pause = if began.elapsed() > RECONNECT_MAX {
            RECONNECT
        } else {
            (pause * 2).min(RECONNECT_MAX)
        };
        std::thread::sleep(pause);
    }
}

/// Starts the push connection (once), on the proxy transport.
#[cfg(native_hooks)]
pub fn start() {
    static STARTED: OnceLock<()> = OnceLock::new();
    STARTED.get_or_init(|| {
        let spawned = std::thread::Builder::new()
            .name("phoecord-logger-marks".into())
            .spawn(subscribe_forever);
        match spawned {
            Ok(_) => crate::log::Logger::from_env()
                .log("message logger: the rows draw the proxy's marks (logger.sub)"),
            Err(e) => crate::log::Logger::from_env()
                .log(&format!("message logger: no marks push thread ({e})")),
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ipc::WireChange;
    use std::io::Cursor;

    fn wire(id: u64, deleted: bool) -> WireMark {
        WireMark {
            id,
            deleted,
            deleted_at: deleted.then_some(1_796_207_460_000),
            channel: 9,
            posted_at: None,
            changes: vec![WireChange {
                text: "helo".into(),
                removed: false,
                at: 1_796_205_600_000,
            }],
            current: Some("hello".into()),
        }
    }

    #[test]
    fn pushed_marks_become_the_rows_marks() {
        let marks = Marks::default();
        let lines: Vec<u8> = ipc::logger_lines(true, vec![wire(1, true), wire(2, false)], &[])
            .into_iter()
            .chain(ipc::logger_lines(false, vec![], &[2]))
            .flat_map(|m| ipc::encode_line(&m).unwrap())
            .collect();
        let why = read_pushes(&mut Cursor::new(lines), &marks);
        assert_eq!(why, "closed");
        let one = marks.get(1).unwrap();
        assert!(one.deleted && marks.is_deleted(1));
        assert_eq!(one.deleted_at, Some(1_796_207_460_000));
        assert_eq!(one.changes[0].text, "helo");
        assert_eq!(
            one.current.content, "hello",
            "the row puts the history above it"
        );
        assert_eq!(one.history[0].at.as_deref(), Some("2026-12-02T10:00:00Z"));
        assert!(marks.get(2).is_none(), "removed by the second push");
        // A reset empties the copy first.
        apply(&marks, true, &[wire(3, false)], &[]);
        assert!(marks.get(1).is_none() && marks.get(3).is_some());
    }

    #[test]
    fn a_long_history_is_cut_to_fit_one_line_and_big_pushes_are_split() {
        let mut big = wire(5, true);
        big.changes = (0..50)
            .map(|i| WireChange {
                text: "я".repeat(2000),
                removed: false,
                at: i,
            })
            .collect();
        let many: Vec<WireMark> = (10..400).map(|id| wire(id, false)).collect();
        let mut all = vec![big];
        all.extend(many);
        let lines = ipc::logger_lines(true, all, &[]);
        assert!(lines.len() > 1);
        let mut total = 0;
        for (i, line) in lines.iter().enumerate() {
            let bytes = ipc::encode_line(line).unwrap();
            assert!(bytes.len() <= ipc::MAX_LINE);
            let Msg::LoggerPush { reset, marks, .. } = line else {
                panic!("{line:?}")
            };
            assert_eq!(*reset, i == 0);
            total += marks.len();
            if let Some(cut) = marks.iter().find(|m| m.id == 5) {
                assert!(cut.changes.len() < 50 && !cut.changes.is_empty());
                assert_eq!(cut.changes.last().unwrap().at, 49, "the newest stay");
            }
        }
        assert_eq!(total, 391);
    }
}
