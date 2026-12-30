//! The gateway as `@ws` events: the engine sees each dispatch as it does on the desktop
//! (`phoecord-loader/src/hooks/gateway.rs`), before Rust gets it.

use crate::dispatch::Edit;
use crate::wire::{self, Frame, Reader};
use crate::{Bridge, Invoke};
use phoecord_core::Val;
use phoecord_transport::identify_account;
use serde::{Deserialize, Serialize};
use serde_json::value::RawValue;

/// What a dropped dispatch becomes, as on the desktop (`hooks/gateway.rs`): a name the client does
/// not know, with the same sequence number, so its session misses none.
const DROPPED_EVENT: &str = "PHOECORD_DROPPED";

/// Arguments longer than this are none of a gateway message: it has six short fields at most.
const MAX_ARGS: usize = 1024;

/// A gateway message whose data is not read yet.
#[derive(Deserialize)]
struct Message<'a> {
    op: i64,
    t: Option<String>,
    #[serde(borrow)]
    s: Option<&'a RawValue>,
    #[serde(borrow)]
    d: Option<&'a RawValue>,
}

#[derive(Serialize)]
struct Dispatch<'a> {
    t: &'a str,
    s: Option<&'a RawValue>,
    op: i64,
    d: &'a Val,
}

impl Dispatch<'_> {
    fn text(t: &str, s: Option<&RawValue>, d: &Val) -> Option<Vec<u8>> {
        serde_json::to_vec(&Dispatch { t, s, op: 0, d }).ok()
    }
}

/// The connection and what happened on it.
pub fn read_args<'a>(bridge: &Bridge, args: &'a [u8]) -> Option<(u32, &'a str)> {
    let (mut id, mut event) = (None, None);
    Reader(args).record(|field, value| {
        if field == bridge.names.id {
            id = Some(value.number_u32()?);
        } else if field == bridge.names.event {
            event = Some(value.str()?);
        } else {
            value.skip()?;
        }
        Some(())
    })?;
    Some((id?, event?))
}

/// An `@ws` event. `None`: pass it.
pub fn on_event(bridge: &Bridge, guest: i64, frame: &Frame<'_>) -> Option<Edit> {
    if frame.args.len() > MAX_ARGS {
        return None;
    }
    let (socket, event) = read_args(bridge, frame.args)?;
    match event {
        // Java says "binary" of what it has inflated, JSON or not.
        "text" | "binary" => {}
        "open" | "close" | "error" => {
            bridge.guests.socket_gone(guest, socket);
            return None;
        }
        _ => return None,
    }
    if frame.body.first() != Some(&b'{') || !bridge.engine.wants_gateway() {
        return None;
    }
    let message: Message<'_> = serde_json::from_slice(frame.body).ok()?;
    // Only the main gateway sends op 0 and a name: on a voice or stream connection op 0 is the
    // client's own IDENTIFY. That is how its connection is known.
    let name = message.t.filter(|_| message.op == 0)?;
    let d: Val = match message.d {
        Some(d) => serde_json::from_str(d.get()).ok()?,
        None => Val::Null,
    };
    let ready = (name == "READY")
        .then(|| d.id_at(&["user", "id"]))
        .flatten();
    let account = bridge.guests.dispatch(guest, socket, frame.args, ready);

    let before = bridge.take_events(guest);
    // Without `s`, as on the desktop: a plugin that copies the payload must not repeat it.
    let mut payload = Val::map();
    payload.set("op", Val::Int(0));
    payload.set("t", Val::Str(name.clone()));
    payload.set("d", d);
    let result = bridge.engine.on_dispatch_as(account, payload);
    let body = if result.drop {
        Dispatch::text(DROPPED_EVENT, message.s, &Val::map())
    } else if result.changed {
        let name = result.payload.str_at(&["t"]).unwrap_or(&name);
        let d = result.payload.get("d").unwrap_or(&Val::Null);
        Dispatch::text(name, message.s, d)
    } else {
        None
    };
    let queued = bridge.engine.chain_queued_as(account, result.sends);
    bridge.queue_frames(Some(guest), account, queued.frames);
    if !result.drop {
        bridge.later.note(guest, &result.payload);
    }
    let after = result.extra.into_iter().chain(queued.locals);
    let after = after.filter_map(|local| {
        bridge.later.note(guest, &local);
        event_of(bridge, frame.args, local)
    });
    Some(Edit {
        before,
        body,
        after: after.collect(),
        held: false,
    })
}

/// Only the kind of a message for Discord.
#[derive(Deserialize)]
struct Kind {
    op: i64,
}

const HEARTBEAT: i64 = 1;
const IDENTIFY: i64 = 2;
const RESUME: i64 = 6;

/// A `WebSocket.sendText` of the client's: the connection's number is all there is in the
/// arguments, and the text is the body, as it goes out. `None`: pass it.
///
/// Calls and streams have connections of their own where the same numbers mean other things. Only
/// the main gateway gets a token with op 2 or 6: that is how its connection is known.
pub fn on_send(bridge: &Bridge, guest: Option<i64>, frame: &[u8]) -> Option<Invoke> {
    let call = Frame::parse(frame)?;
    let socket = socket_of(bridge, call.args)?;
    if call.body.first() != Some(&b'{') {
        return None;
    }
    let kind: Kind = serde_json::from_slice(call.body).ok()?;
    if kind.op == HEARTBEAT {
        return None;
    }
    let mut payload: Val = serde_json::from_slice(call.body).ok()?;
    let signs_in =
        [IDENTIFY, RESUME].contains(&kind.op) && payload.str_at(&["d", "token"]).is_some();
    let account = if signs_in {
        let account = identify_account(&payload);
        if let Some(guest) = guest {
            bridge.guests.signs_in(guest, socket, account);
        }
        account
    } else {
        bridge.guests.gateway(guest?, socket)?
    };
    let result = bridge.engine.on_send_as(account, &mut payload);
    let mut effects = bridge.engine.chain_queued_as(account, result.sends);
    effects.locals.splice(0..0, result.locals);
    bridge.keep(guest, effects);
    if result.drop {
        return Some(Invoke::Dropped);
    }
    if !result.changed {
        return None;
    }
    let body = serde_json::to_vec(&payload).ok()?;
    let head = &frame[..frame.len() - call.body.len()];
    Some(Invoke::Replace([head, &body].concat()))
}

fn socket_of(bridge: &Bridge, args: &[u8]) -> Option<u32> {
    let mut id = None;
    Reader(args).record(|field, value| {
        if field == bridge.names.id {
            id = Some(value.number_u32()?);
        } else {
            value.skip()?;
        }
        Some(())
    })?;
    id
}

/// A frame of a plugin's for Discord, `{"op":…,"d":…}`, as the client's own `WebSocket.sendText`
/// on connection `socket`.
pub fn text_call(bridge: &Bridge, socket: u32, payload: &Val) -> Option<Vec<u8>> {
    let (module, method) = bridge.names.send_text?;
    let args = wire::number_record(&[(bridge.names.id, socket.into())]);
    let body = serde_json::to_vec(payload).ok()?;
    Frame {
        kind: wire::CALL,
        module,
        method,
        call_id: 0,
        args: &args,
        body: &body,
    }
    .encode()
}

/// A payload a plugin made for the client, as an `@ws` event of the connection `args` are from.
/// `None`: it is not a dispatch, or no longer holds.
pub fn event_of(bridge: &Bridge, args: &[u8], mut payload: Val) -> Option<Vec<u8>> {
    if !bridge.engine.local_goes_out(&mut payload) {
        return None;
    }
    let body = Dispatch::text(payload.str_at(&["t"])?, None, payload.get("d")?)?;
    Frame {
        kind: wire::EVENT,
        module: 0,
        method: bridge.names.ws,
        call_id: 0,
        args,
        body: &body,
    }
    .encode()
}
