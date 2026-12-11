//! The owner of a server the loader's names model never read from the gateway.
//!
//! On a proxy launch the loader sees the gateway through the read-only inflate hook only; the
//! REST answers that name an owner reach the proxy alone. When a member list is drawn for a server
//! with no known owner, [`want`] asks the proxy once (`owner.get`), on a thread of its own, and
//! puts the answer in the names model, so the crown shows from the next draw.

use crate::ipc::Msg;
use phoecord_plugins::names::shared_names;
use std::sync::Mutex;
use std::time::Duration;

/// Servers asked about (or being asked about), each once per launch.
static ASKED: Mutex<Vec<u64>> = Mutex::new(Vec::new());
/// The most servers asked about.
const MOST: usize = 200;
/// Tries per server, a few seconds apart: the proxy may not be connected yet.
const TRIES: u32 = 3;

/// Whether `guild` is new to [`want`] (and so now marked as asked).
fn first_time(guild: u64) -> bool {
    let mut asked = ASKED
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    if asked.contains(&guild) || asked.len() >= MOST {
        return false;
    }
    asked.push(guild);
    true
}

/// Asks the proxy, off the calling thread, who owns `guild`; once per server.
pub fn want(guild: u64) {
    if !first_time(guild) {
        return;
    }
    let spawned = std::thread::Builder::new()
        .name("phoecord-owner".into())
        .spawn(move || ask(guild));
    if let Err(e) = spawned {
        crate::log::Logger::from_env().log(&format!(
            "owner of server {guild}: no thread to ask the proxy ({e})"
        ));
    }
}

fn ask(guild: u64) {
    let log = |line: &str| crate::log::Logger::from_env().log(line);
    for _ in 0..TRIES {
        let answer = crate::pipe::current_pipe_name()
            .and_then(|name| crate::pipe::request(&name, &Msg::OwnerGet { id: 1, guild }));
        match answer {
            Ok(Msg::OwnerValue {
                owner: Some(owner),
                data,
                ..
            }) => {
                if let Some(data) = data {
                    // Roles and owner as a server object: the names model reads it as it reads
                    // a `GUILD_UPDATE`.
                    shared_names().observe("GUILD_UPDATE", &phoecord_core::Val::from_json(data));
                }
                shared_names().set_owner(guild, owner);
                log(&format!("owner of server {guild}: learnt from the proxy"));
                return;
            }
            Ok(Msg::OwnerValue { owner: None, .. }) => {
                return log(&format!(
                    "owner of server {guild}: the proxy does not know it either (see phoecord.log)"
                ));
            }
            Ok(_) | Err(_) => std::thread::sleep(Duration::from_secs(3)),
        }
    }
    log(&format!(
        "owner of server {guild}: no answer from the proxy"
    ));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_server_is_asked_about_once() {
        assert!(first_time(777_000_001));
        assert!(!first_time(777_000_001));
        assert!(first_time(777_000_002));
    }
}
