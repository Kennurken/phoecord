//! Plugin entries in Phoenix's context menus (tasks 2.3.5, 2.3.11): the pure part.
//!
//! Found live on Phoenix 0.1.0.2208 (private recon notes, 2.3.5): the right-click menu and the
//! "..." button share one build function, which runs on every frame while a menu is open. Each
//! entry is built into a record of [`MenuLayout::item_size`] bytes and appended to a `Vec` by a small shared
//! helper (grow if full, copy, `len += 1`). A record holds its label as a `SharedString` and its
//! click handler as an `Rc<dyn Fn(&ClickEvent, &mut Window, &mut App)>`, so every entry carries its
//! own handler and no native dispatcher is involved. The build function's context holds the
//! channel and the message the menu is for.
//!
//! So the hook (`hooks::context_menu`, Windows) appends, right after the native "Copy Message
//! Link" entry, one record per plugin entry: a copy of that native record with PhoeCord's label,
//! element id and handler ([`build_record`]). This module has the layout and the pure steps, tested
//! on plain bytes.

/// The largest entry record of any build and menu ([`RecordShape::size`]), for the buffers that
/// hold one: Discord 2.0.x's server menu records are 0x488 bytes (2.0.101321) or 0x498 bytes
/// (2.0.101441).
pub const ITEM_MAX: usize = 0x498;
/// The handler: `Rc<dyn Fn>` data pointer (to the `RcBox`) and vtable.
pub const HANDLER_RC: usize = 0x10;
pub const HANDLER_VTABLE: usize = 0x18;
/// The label `SharedString`: a tag word (static string), then pointer and length.
pub const LABEL_PTR: usize = 0xb8;
pub const LABEL_LEN: usize = 0xc0;
/// The element id, inline: a length byte and up to [`ID_MAX`] bytes, 16 bytes in all.
pub const ELEMENT_ID: usize = 0xc8;
pub const ID_MAX: usize = 15;
/// Offsets of the channel and message ids (`u64`) in the build function's context (`rdx`).
pub const CONTEXT_CHANNEL: usize = 0x80;
pub const CONTEXT_MESSAGE: usize = 0x88;

/// Where the ids sit in a native anchor entry's click handler: offsets into its closure (the value
/// of its `RcBox`, at `+0x10`). Found live on Phoenix 0.1.0.2208 (2.3.11).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ClosureIds {
    pub user: Option<usize>,
    pub guild: Option<usize>,
    pub channel: Option<usize>,
}

/// The struct sizes and closure offsets of one Phoenix build's context menus.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MenuLayout {
    /// Size of one entry record in the menu's `Vec` (the offsets inside it, [`HANDLER_RC`],
    /// [`LABEL_PTR`] and [`ELEMENT_ID`], are the same in the builds below).
    pub item_size: usize,
    /// The user menu's "Block" entry: server, channel and the user. ("Profile" holds the same ids
    /// but sits alone in its section, where an appended entry is not drawn.) `None` where the entry
    /// is not a native record with a closure (0.1.0.2498, see [`for_build`]).
    pub user: Option<ClosureIds>,
    /// The channel menu's "Copy Link" entry: the channel. ("Mark As Read" sits alone in its
    /// section.)
    pub channel: ClosureIds,
    /// The server menu's "Mark As Read" entry: the server.
    pub server: ClosureIds,
}

/// Phoenix 0.1.0.2208, found live (2.3.5, 2.3.11).
pub const LAYOUT_2208: MenuLayout = MenuLayout {
    item_size: 0x1f8,
    user: Some(ClosureIds {
        user: Some(0x30),
        guild: Some(0x8),
        channel: Some(0x18),
    }),
    channel: ClosureIds {
        user: None,
        guild: None,
        channel: Some(0x30),
    },
    server: ClosureIds {
        user: None,
        guild: Some(0x0),
        channel: None,
    },
};

/// Phoenix 0.1.0.2498, read from the code (2.4.21): the record grew by one 0x18-byte field after
/// the element id (the builder `0x90d5433` writes the label at body +0x90 and the id at +0xa8 as
/// on 2208; the record is 0x210 bytes, the copy in the append helper says so); the channel entry's
/// closure holds a context cloned in 0x38 bytes (0x30 on 2208) before the channel id; the server
/// entry's closure is the guild id alone. The user menu is built differently there: its entries
/// come from a callback of the menu context and are appended in one extension, so no record of it
/// has a closure to read the ids from. Its ids are read from the builder's arguments instead
/// (`user` in `rdx`, the server in `r9`, found live on 2498 and by `phoecord-sigs`'
/// `menu::user_menu_builder` on both builds), see `hooks::context_menu::IdSource::BuilderArgs`.
pub const LAYOUT_2498: MenuLayout = MenuLayout {
    item_size: 0x210,
    user: None,
    channel: ClosureIds {
        user: None,
        guild: None,
        channel: Some(0x38),
    },
    server: ClosureIds {
        user: None,
        guild: Some(0x0),
        channel: None,
    },
};

/// The menu layout of the build `file_version` (`None` for a build nobody checked).
pub fn for_build(file_version: Option<&str>) -> Option<MenuLayout> {
    match file_version? {
        "0.1.0.2208" => Some(LAYOUT_2208),
        "0.1.0.2498" => Some(LAYOUT_2498),
        // Other builds: 0.1.0.2498's layout where the record decoded from the menu builder has its
        // size (2.0.101321 and 2.0.101329: 0x210, the same props at +0x20). The closures' ids are
        // read the same way; a menu whose own targets miss stays off.
        _ => {
            let size = crate::structural::layouts()?.menu_item_size.as_ref().ok()?;
            (*size == LAYOUT_2498.item_size).then_some(LAYOUT_2498)
        }
    }
}

/// The ids a closure holds, read through `word`; an id that is unreadable or does not look like a
/// snowflake is `None` (a user menu in a DM has no server).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ReadIds {
    pub user: Option<u64>,
    pub guild: Option<u64>,
    pub channel: Option<u64>,
}

/// The ids in the closure of the handler whose `RcBox` is at `rc`.
pub fn read_closure(rc: usize, at: &ClosureIds, word: impl Fn(usize) -> Option<usize>) -> ReadIds {
    let value = rc.checked_add(0x10);
    let id = |off: Option<usize>| {
        let v = word(value?.checked_add(off?)?)? as u64;
        plausible_snowflake(v).then_some(v)
    };
    ReadIds {
        user: id(at.user),
        guild: id(at.guild),
        channel: id(at.channel),
    }
}

/// The ids of the message a menu is for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MenuTarget {
    pub channel_id: u64,
    pub message_id: u64,
}

/// Whether `v` looks like a Discord snowflake made between 2020 and 2027, so a wrong context
/// offset is refused instead of sent to a plugin.
pub fn plausible_snowflake(v: u64) -> bool {
    const FROM: u64 = 157_766_400_000; // 2020-01-01, in ms since Discord's epoch
    const TO: u64 = 378_691_200_000; // 2027-01-01
    (FROM..TO).contains(&(v >> 22))
}

/// Whether `v` looks like the id of a user or a server: a snowflake made after Discord opened
/// (May 2015) and before 2027. Wider than [`plausible_snowflake`], which would refuse every
/// account and server made before 2020.
pub fn plausible_user_id(v: u64) -> bool {
    const FROM: u64 = 10_368_000_000; // 2015-05-01, in ms since Discord's epoch
    const TO: u64 = 378_691_200_000; // 2027-01-01
    (FROM..TO).contains(&(v >> 22))
}

/// The channel and message ids from the build function's context at `ctx`, read through `word`;
/// `None` when either is unreadable or does not look like a snowflake.
pub fn read_target(ctx: usize, word: impl Fn(usize) -> Option<usize>) -> Option<MenuTarget> {
    let channel_id = word(ctx.checked_add(CONTEXT_CHANNEL)?)? as u64;
    let message_id = word(ctx.checked_add(CONTEXT_MESSAGE)?)? as u64;
    (plausible_snowflake(channel_id) && plausible_snowflake(message_id)).then_some(MenuTarget {
        channel_id,
        message_id,
    })
}

/// The 16 inline bytes of an element id: its length, then the bytes, zero padded. `None` when the
/// id is empty or longer than [`ID_MAX`].
pub fn inline_id(id: &str) -> Option<[u8; 16]> {
    if id.is_empty() || id.len() > ID_MAX {
        return None;
    }
    let mut out = [0u8; 16];
    out[0] = id.len() as u8;
    out[1..=id.len()].copy_from_slice(id.as_bytes());
    Some(out)
}

/// The message menu's entries MessageLogger hides on a message it keeps after its deletion, by
/// the element ids of the client's own records (the same in every language). Vencord's
/// MessageLogger removes these from the menu (its `apps` entry has no counterpart here); "pin",
/// "bookmark" and "reminder" are both the add and the remove entry.
pub const HIDDEN_WHEN_DELETED: &[&str] = &[
    "edit",
    "reply",
    "forward",
    "thread",
    "pin",
    "delete",
    "mark-unread",
    "bookmark",
    "reminder",
];

/// The user menu's entries drawn in the normal colour, by the element ids of the client's own
/// records. PhoeCord's entries copy one of these where the menu has it: a copy of the anchor
/// ("Block") is drawn red.
pub const PLAIN_USER_ENTRIES: &[&str] = &["close-dm", "message-user", "user-profile"];

/// The element id of the message menu's anchor entry, "Copy Message Link" (`with_id("copy-link")`
/// on 0.1.0.2498 and 2.0.x).
pub const MESSAGE_ANCHOR_ID: &str = "copy-link";

/// The element id of a record, when it is an inline one of valid UTF-8.
pub fn record_id(record: &[u8]) -> Option<&str> {
    RecordShape::ITEM.id_of(record)
}

/// Where one menu's entry records keep what PhoeCord writes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RecordShape {
    /// The record's size (what the menu's push helper copies).
    pub size: usize,
    /// The click handler's `Rc<dyn Fn>` (data, vtable); `None` where entries have no handler of
    /// their own and a click goes to the menu's id dispatcher by the entry's element id.
    pub handler: Option<(usize, usize)>,
    /// The label `SharedString`'s pointer and length (its tag word before them is the template's).
    pub label_ptr: usize,
    pub label_len: usize,
    /// The inline element id: a length byte, then the bytes.
    pub element_id: usize,
    /// Whether PhoeCord's label is written as a whole `SharedString` in its `&'static str` form
    /// ([`STATIC_FORM`] in the word before the pointer), whatever form the template's has. The
    /// 2.0.x server menu's labels are inline ("Mark As Read": its length in that first byte and
    /// the text after it), so writing only the pointer and length over one would be read back as
    /// inline bytes.
    pub static_label: bool,
    /// The 2.0.x server menu's two submenu bytes: the one that makes a record a submenu, and the
    /// one that makes a submenu's row clickable too ([`RecordShape::set_submenu`]); `None` for
    /// records that hold no such bytes.
    pub submenu: Option<(usize, usize)>,
}

/// The first byte of a compact `SharedString` holding a `&'static str` (pointer at `+8`, length at
/// `+16`): its drop frees nothing. Lower values are an inline string's length, `0x19` a heap one.
pub const STATIC_FORM: u8 = 0x18;
/// The highest first byte of a compact `SharedString` (`0x19`, the heap form).
pub const HEAP_FORM: u8 = 0x19;

impl RecordShape {
    /// Every menu on 0.1.0.2208 and 0.1.0.2498, and the message, user and channel menus on 2.0.x
    /// (with [`MenuLayout::item_size`] as the size).
    pub const ITEM: RecordShape = RecordShape {
        size: 0x210,
        handler: Some((HANDLER_RC, HANDLER_VTABLE)),
        label_ptr: LABEL_PTR,
        label_len: LABEL_LEN,
        element_id: ELEMENT_ID,
        static_label: false,
        submenu: None,
    };

    /// Discord 2.0.x's server menu (2.0.101321, 2.0.101329): the record its item constructor
    /// writes (label `SharedString` copied whole to `+0x1b8`, the element id built from a `&str`
    /// to `+0x1a0`, inline while shorter than 24 bytes), with no handler: a click is handed to the
    /// menu's id dispatcher.
    pub const SERVER_2_0: RecordShape = RecordShape {
        size: 0x488,
        handler: None,
        label_ptr: 0x1c0,
        label_len: 0x1c8,
        element_id: 0x1a0,
        static_label: true,
        submenu: Some((0x477, 0x47b)),
    };

    /// Discord 2.0.101441's server menu record (Canary): [`RecordShape::SERVER_2_0`]'s id and label
    /// where they were, 0x10 bytes longer, its submenu bytes 0x10 further on (the submenu record
    /// constructor sets `+0x487`, the server builder stores `+0x48b` after it).
    pub const SERVER_2_0_498: RecordShape = RecordShape {
        size: 0x498,
        submenu: Some((0x487, 0x48b)),
        ..RecordShape::SERVER_2_0
    };

    /// The 2.0.x server menu's shape for records of `size` bytes, the size the menu's
    /// record-to-item pass multiplies by; `None` for a size no build was read with.
    #[must_use]
    pub const fn server(size: usize) -> Option<RecordShape> {
        match size {
            0x488 => Some(RecordShape::SERVER_2_0),
            0x498 => Some(RecordShape::SERVER_2_0_498),
            _ => None,
        }
    }

    /// Sets whether a 2.0.x server menu `record` opens a submenu (the record's submenu byte);
    /// either way the row itself runs nothing on a click (the clickable byte). `false` when the
    /// shape has no submenu bytes or the record is too short.
    pub fn set_submenu(&self, record: &mut [u8], opens: bool) -> bool {
        let Some((flag, click)) = self.submenu else {
            return false;
        };
        if record.len() <= flag.max(click) {
            return false;
        }
        record[flag] = u8::from(opens);
        record[click] = 0;
        true
    }

    /// This shape with `size` (the build's own item size).
    #[must_use]
    pub const fn sized(self, size: usize) -> RecordShape {
        RecordShape { size, ..self }
    }

    /// The record's inline element id, when it is one of valid UTF-8 of at most [`ID_MAX`] bytes.
    #[must_use]
    pub fn id_of<'a>(&self, record: &'a [u8]) -> Option<&'a str> {
        let len = *record.get(self.element_id)? as usize;
        if len == 0 || len > ID_MAX {
            return None;
        }
        std::str::from_utf8(record.get(self.element_id + 1..=self.element_id + len)?).ok()
    }

    /// PhoeCord's record: `template` with its label, element id and (where records have one) its
    /// handler; everything else of the native record is kept as it is.
    #[must_use]
    pub fn build(
        &self,
        template: &[u8],
        handler: (usize, usize),
        label_ptr: usize,
        label_len: usize,
        id: &[u8; 16],
    ) -> Vec<u8> {
        let mut r = template[..self.size].to_vec();
        let put = |r: &mut [u8], at: usize, v: usize| {
            r[at..at + 8].copy_from_slice(&(v as u64).to_le_bytes());
        };
        if let Some((rc, vtable)) = self.handler {
            put(&mut r, rc, handler.0);
            put(&mut r, vtable, handler.1);
        }
        if self.static_label {
            let form = self.label_ptr - 8;
            r[form..self.label_ptr].fill(0);
            r[form] = STATIC_FORM;
        }
        put(&mut r, self.label_ptr, label_ptr);
        put(&mut r, self.label_len, label_len);
        r[self.element_id..self.element_id + 16].copy_from_slice(id);
        r
    }
}

/// Writes the icon `id` (a `u16`, the client's no-icon value for none) at `field` of PhoeCord's
/// `record`, so it shows its own icon, not the one of the native entry it was copied from
/// (issue #497). `false` when the field is not inside the record.
pub fn write_icon(record: &mut [u8], field: usize, id: u16) -> bool {
    match field
        .checked_add(2)
        .and_then(|end| record.get_mut(field..end))
    {
        Some(at) => {
            at.copy_from_slice(&id.to_le_bytes());
            true
        }
        None => false,
    }
}

/// Whether `record`'s label is a compact `SharedString` (first byte up to [`HEAP_FORM`]), so the
/// record is laid out as `shape` says and a copy with a static label in its place is dropped
/// without freeing anything. Only for shapes that write a [`RecordShape::static_label`].
pub fn known_label_form(shape: &RecordShape, record: &[u8]) -> bool {
    shape.static_label
        && shape
            .label_ptr
            .checked_sub(8)
            .and_then(|at| record.get(at))
            .is_some_and(|form| *form <= HEAP_FORM)
}

/// The element id of the server menu's anchor entry on Discord 2.0.x, "Mark As Read".
pub const SERVER_ANCHOR_ID: &str = "mark-guild-read";
/// The user menu's second anchor, the "Add Note" entry: the friends list pushes only its first
/// section (`user-profile`, `message-user`, `note`) through the helper and copies the rest in,
/// so its anchor push never comes (Linux 2.0.101321, 3.4.4); PhoeCord's entries go at the end of
/// that section, before its separator.
pub const USER_SECTION_ANCHOR_ID: &str = "note";

/// Whether `id` (the element id a menu's id dispatcher was handed) is the one of PhoeCord's
/// entries in `ids`; its index there.
pub fn phoecord_entry(id: &[u8], ids: &[[u8; 16]]) -> Option<usize> {
    ids.iter().position(|inline| {
        let len = inline[0] as usize;
        len != 0 && id == &inline[1..=len]
    })
}

/// Whether the record is one of the entries a deleted message's menu leaves out.
pub fn hidden_when_deleted(record: &[u8]) -> bool {
    record_id(record).is_some_and(|id| HIDDEN_WHEN_DELETED.contains(&id))
}

/// What every element id of PhoeCord's menu entries starts with.
pub const ID_PREFIX: &str = "phoecord-";

/// The element id of PhoeCord's `n`-th menu entry (unique next to the native ones).
pub fn element_id(n: usize) -> String {
    format!("{ID_PREFIX}{n}")
}

/// Whether `id` is the element id of one of PhoeCord's entries ([`element_id`]) or of the
/// server menu's PhoeCord submenu ([`SUBMENU_ID`]).
pub fn is_phoecord_id(id: &str) -> bool {
    id == SUBMENU_ID
        || id
            .strip_prefix(ID_PREFIX)
            .is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
}

/// The element id of the one record that holds PhoeCord's entries in Discord 2.0.x's server menu
/// (task 2.4.33): a submenu, like the menu's own "Notification Settings".
pub const SUBMENU_ID: &str = "phoecord-menu";
/// Its label (the project's name, the same in every language).
pub const SUBMENU_LABEL: &str = "PhoeCord";

/// Whether the id a submenu builder was handed (`id_len` bytes) is PhoeCord's submenu.
pub fn is_submenu_id(id: &[u8]) -> bool {
    id == SUBMENU_ID.as_bytes()
}

/// PhoeCord's record: `template` (the native record just appended) with PhoeCord's handler
/// (`rc`, `vtable`), label (`label_ptr`, `label_len`: a string that lives as long as the process)
/// and element id. Everything else of the native record is kept as it is.
pub fn build_record(
    template: &[u8],
    rc: usize,
    vtable: usize,
    label_ptr: usize,
    label_len: usize,
    id: &[u8; 16],
) -> Vec<u8> {
    RecordShape::ITEM
        .sized(template.len())
        .build(template, (rc, vtable), label_ptr, label_len, id)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn word_at(r: &[u8], at: usize) -> usize {
        u64::from_le_bytes(r[at..at + 8].try_into().unwrap()) as usize
    }

    #[test]
    fn old_accounts_and_servers_are_plausible_ids() {
        // An account from 2016 and a server from 2017: not "plausible snowflakes" (2020 on).
        for old in [168_290_535_847_493_632, 336_081_411_050_045_440] {
            assert!(plausible_user_id(old));
            assert!(!plausible_snowflake(old));
        }
        assert!(plausible_user_id(1_324_239_354_154_975_252));
        assert!(!plausible_user_id(42));
        assert!(!plausible_user_id(u64::MAX));
    }

    #[test]
    fn a_record_gets_our_handler_label_and_id_and_keeps_the_rest() {
        let mut template = [0u8; ITEM_MAX];
        for (i, b) in template.iter_mut().enumerate() {
            *b = i as u8;
        }
        let id = inline_id("phoecord-0").unwrap();
        let r = build_record(&template, 0x1000, 0x2000, 0x3000, 18, &id);
        assert_eq!(word_at(&r, HANDLER_RC), 0x1000);
        assert_eq!(word_at(&r, HANDLER_VTABLE), 0x2000);
        assert_eq!(word_at(&r, LABEL_PTR), 0x3000);
        assert_eq!(word_at(&r, LABEL_LEN), 18);
        assert_eq!(r.len(), ITEM_MAX);
        assert_eq!(&r[ELEMENT_ID..ELEMENT_ID + 16], &id);
        // Untouched: the tag before the handler, the label's tag word, the tail.
        assert_eq!(r[..HANDLER_RC], template[..HANDLER_RC]);
        assert_eq!(r[0xb0..LABEL_PTR], template[0xb0..LABEL_PTR]);
        assert_eq!(r[ELEMENT_ID + 16..], template[ELEMENT_ID + 16..]);
    }

    #[test]
    fn a_record_gets_its_own_icon_and_keeps_the_rest() {
        // 2.0.101321: the icon `u16` at +0x1e8 of a 0x210 record, 0xffff for none.
        let template: Vec<u8> = (0..0x210).map(|i| i as u8).collect();
        let mut r = template.clone();
        assert!(write_icon(&mut r, 0x1e8, 0x99));
        assert_eq!(u16::from_le_bytes([r[0x1e8], r[0x1e9]]), 0x99);
        assert_eq!(r[..0x1e8], template[..0x1e8]);
        assert_eq!(r[0x1ea..], template[0x1ea..]);
        assert!(write_icon(&mut r, 0x1e8, u16::MAX));
        assert_eq!(r[0x1e8..0x1ea], [0xff, 0xff]);
        // Past the record: nothing written.
        assert!(!write_icon(&mut r, 0x20f, 1));
        assert!(!write_icon(&mut r, usize::MAX, 1));
        assert_eq!(r[0x20f], template[0x20f]);
    }

    #[test]
    fn a_server_record_of_2_0_gets_our_label_and_id_and_no_handler() {
        let shape = RecordShape::SERVER_2_0;
        let mut template = vec![0u8; shape.size];
        for (i, b) in template.iter_mut().enumerate() {
            *b = (i * 7) as u8;
        }
        // The anchor's own id, inline as the item constructor writes it.
        let anchor = inline_id(SERVER_ANCHOR_ID).unwrap();
        template[0x1a0..0x1b0].copy_from_slice(&anchor);
        assert_eq!(shape.id_of(&template), Some(SERVER_ANCHOR_ID));
        let id = inline_id("phoecord-3").unwrap();
        let r = shape.build(&template, (0x1000, 0x2000), 0x3000, 9, &id);
        assert_eq!(r.len(), 0x488);
        assert_eq!(word_at(&r, 0x1c0), 0x3000);
        assert_eq!(word_at(&r, 0x1c8), 9);
        assert_eq!(shape.id_of(&r), Some("phoecord-3"));
        // No handler is written: the words where 0x210 records keep it are the template's.
        assert_eq!(r[..0x1a0], template[..0x1a0]);
        // The label is a whole static-form `SharedString`: 0x18, zeros, pointer, length.
        assert_eq!(r[0x1b8], STATIC_FORM);
        assert!(r[0x1b9..0x1c0].iter().all(|b| *b == 0));
        // The id's tail and everything past the label are the template's.
        assert_eq!(r[0x1b0..0x1b8], template[0x1b0..0x1b8]);
        assert_eq!(r[0x1d0..], template[0x1d0..]);
    }

    #[test]
    fn an_inline_native_label_is_a_known_form_and_is_replaced() {
        let shape = RecordShape::SERVER_2_0;
        let mut template = vec![0u8; shape.size];
        // "Mark As Read" inline, as the client keeps it: its length, then the bytes.
        template[0x1b8] = 12;
        template[0x1b9..0x1c5].copy_from_slice(b"Mark As Read");
        assert!(known_label_form(&shape, &template));
        let r = shape.build(
            &template,
            (0, 0),
            0x7000,
            5,
            &inline_id("phoecord-0").unwrap(),
        );
        assert_eq!(r[0x1b8], STATIC_FORM);
        assert_eq!(word_at(&r, 0x1c0), 0x7000);
        assert_eq!(word_at(&r, 0x1c8), 5);
        // The heap and static forms are known too; anything else is not a compact string.
        template[0x1b8] = HEAP_FORM;
        assert!(known_label_form(&shape, &template));
        template[0x1b8] = 0x1a;
        assert!(!known_label_form(&shape, &template));
        // 0x210 records keep their template's form and are not checked.
        assert!(!known_label_form(&RecordShape::ITEM, &template));
        const { assert!(!RecordShape::ITEM.static_label) };
    }

    #[test]
    fn phoecords_own_ids_are_told_from_discords() {
        assert!(is_phoecord_id(&element_id(0)));
        assert!(is_phoecord_id(&element_id(31)));
        for native in [
            "mark-guild-read",
            "copy-link",
            "phoecord-",
            "phoecord-x",
            "phoecord",
        ] {
            assert!(!is_phoecord_id(native), "{native}");
        }
        // As a record carries it.
        let mut r = vec![0u8; RecordShape::SERVER_2_0.size];
        r[0x1a0..0x1b0].copy_from_slice(&inline_id(&element_id(3)).unwrap());
        assert!(
            RecordShape::SERVER_2_0
                .id_of(&r)
                .is_some_and(is_phoecord_id)
        );
    }

    #[test]
    fn the_submenu_record_is_flagged_and_its_items_are_not() {
        let shape = RecordShape::SERVER_2_0;
        let template = vec![0u8; shape.size];
        let id = inline_id(SUBMENU_ID).unwrap();
        let mut parent = shape.build(&template, (0, 0), 0x3000, SUBMENU_LABEL.len(), &id);
        assert!(shape.set_submenu(&mut parent, true));
        assert_eq!(parent[0x477], 1);
        assert_eq!(parent[0x47b], 0);
        assert_eq!(shape.id_of(&parent), Some(SUBMENU_ID));
        // Its id counts as PhoeCord's, so a copy pass of the menu does not append it again.
        assert!(is_phoecord_id(SUBMENU_ID));
        assert!(is_submenu_id(b"phoecord-menu"));
        assert!(!is_submenu_id(b"guild-notifications"));
        assert!(!is_submenu_id(b"phoecord-menu2"));
        // An item copied from a native record that opens a submenu does not open one.
        let mut flagged = template.clone();
        flagged[0x477] = 1;
        flagged[0x47b] = 1;
        let mut item = shape.build(
            &flagged,
            (0, 0),
            0x3000,
            4,
            &inline_id("phoecord-0").unwrap(),
        );
        assert!(shape.set_submenu(&mut item, false));
        assert_eq!(item[0x477], 0);
        assert_eq!(item[0x47b], 0);
        assert!(!shape.set_submenu(&mut [0u8; 0x47b], true));
        assert!(!RecordShape::ITEM.set_submenu(&mut [0u8; 0x488], true));
        // Canary 2.0.101441's records: the same id and label, the submenu bytes 0x10 on.
        let canary = RecordShape::server(0x498).unwrap();
        let mut record = vec![0u8; canary.size];
        record[0x48b] = 1;
        assert!(canary.set_submenu(&mut record, true));
        assert_eq!((record[0x487], record[0x48b]), (1, 0));
        assert_eq!(canary.element_id, shape.element_id);
        assert_eq!(RecordShape::server(0x488), Some(shape));
        assert_eq!(RecordShape::server(0x490), None);
        // Not a dispatcher entry: a click on the submenu itself sends nothing.
        assert_eq!(
            phoecord_entry(SUBMENU_ID.as_bytes(), &[inline_id("phoecord-0").unwrap()]),
            None
        );
    }

    #[test]
    fn the_dispatcher_tells_phoecords_ids_from_discords() {
        let ids = [
            inline_id(&element_id(0)).unwrap(),
            inline_id(&element_id(1)).unwrap(),
        ];
        assert_eq!(phoecord_entry(b"phoecord-1", &ids), Some(1));
        assert_eq!(phoecord_entry(b"phoecord-0", &ids), Some(0));
        assert_eq!(phoecord_entry(b"mark-guild-read", &ids), None);
        assert_eq!(phoecord_entry(b"phoecord-", &ids), None);
        assert_eq!(phoecord_entry(b"phoecord-10", &ids), None);
        assert_eq!(phoecord_entry(b"", &[[0u8; 16]]), None);
    }

    #[test]
    fn closure_ids_are_read_from_the_handler_value() {
        // The owner's live check: server, channel and user in "Block"'s closure.
        let rc = 0x9000;
        let (g, c, u) = (
            1324239354154975252u64,
            1533312669321531572u64,
            936039926477242468u64,
        );
        let mem = move |a: usize| match a - rc - 0x10 {
            0x8 => Some(g as usize),
            0x18 => Some(c as usize),
            0x30 => Some(u as usize),
            _ => Some(0),
        };
        assert_eq!(
            read_closure(rc, &LAYOUT_2208.user.unwrap(), mem),
            ReadIds {
                user: Some(u),
                guild: Some(g),
                channel: Some(c)
            }
        );
        // In a DM the server slot holds no snowflake.
        let dm = move |a: usize| {
            if a - rc - 0x10 == 0x30 {
                Some(u as usize)
            } else {
                Some(0)
            }
        };
        let ids = read_closure(rc, &LAYOUT_2208.user.unwrap(), dm);
        assert_eq!((ids.user, ids.guild), (Some(u), None));
        assert_eq!(
            read_closure(rc, &LAYOUT_2208.server, mem).guild,
            None,
            "0x0 holds no id here"
        );
    }

    #[test]
    fn inline_ids_are_length_prefixed_and_bounded() {
        let id = inline_id("phoecord").unwrap();
        assert_eq!(id[0], 8);
        assert_eq!(&id[1..9], b"phoecord");
        assert!(id[9..].iter().all(|b| *b == 0));
        assert!(inline_id("").is_none());
        assert!(inline_id(&"x".repeat(16)).is_none());
        assert!(inline_id(&element_id(99_999)).is_some());
    }

    fn record_with_id(id: &str) -> [u8; ITEM_MAX] {
        let mut r = [0u8; ITEM_MAX];
        if let Some(inline) = inline_id(id) {
            r[ELEMENT_ID..ELEMENT_ID + 16].copy_from_slice(&inline);
        }
        r
    }

    #[test]
    fn a_deleted_messages_actions_are_told_by_their_element_id() {
        for id in ["edit", "reply", "delete", "pin", "mark-unread"] {
            assert!(hidden_when_deleted(&record_with_id(id)), "{id}");
        }
        for id in [
            "copy-link",
            "copy-text",
            "add-reaction",
            "copy-id",
            "phoecord-0",
        ] {
            assert!(!hidden_when_deleted(&record_with_id(id)), "{id}");
        }
        assert_eq!(record_id(&record_with_id("reply")), Some("reply"));
        assert_eq!(record_id(&[0u8; ITEM_MAX]), None, "no id");
        let mut long = [0u8; ITEM_MAX];
        long[ELEMENT_ID] = 16;
        assert_eq!(record_id(&long), None, "not an inline id");
    }

    #[test]
    fn the_target_comes_from_the_context_and_is_checked() {
        let ctx = 0x5000;
        let mem = |channel: u64, message: u64| {
            move |a: usize| match a - ctx {
                CONTEXT_CHANNEL => Some(channel as usize),
                CONTEXT_MESSAGE => Some(message as usize),
                _ => None,
            }
        };
        // The owner's ids from the live check.
        let (c, m) = (1219803441186996275, 1574877017390981191);
        assert_eq!(
            read_target(ctx, mem(c, m)),
            Some(MenuTarget {
                channel_id: c,
                message_id: m
            })
        );
        assert_eq!(read_target(ctx, mem(c, 0x20)), None, "not a snowflake");
        assert_eq!(read_target(ctx, |_| None), None, "unreadable");
    }

    #[test]
    fn each_checked_build_has_its_layout() {
        assert_eq!(for_build(Some("0.1.0.2208")).unwrap().item_size, 0x1f8);
        let l = for_build(Some("0.1.0.2498")).unwrap();
        assert_eq!(l.item_size, 0x210);
        assert_eq!(l.item_size, RecordShape::ITEM.size);
        const { assert!(RecordShape::SERVER_2_0.size <= ITEM_MAX) };
        assert_eq!(l.channel.channel, Some(0x38));
        assert!(l.user.is_none(), "the user menu has no closure on 2498");
        assert_eq!(for_build(Some("0.1.0.9999")), None);
        assert_eq!(for_build(None), None);
        const { assert!(LAYOUT_2208.item_size <= ITEM_MAX) };
    }
}
