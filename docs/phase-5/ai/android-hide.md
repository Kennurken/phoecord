# Hiding buttons and rows of Discord's on Android (5.4.3)

HideComposerButtons and HideNitroClutter leave views of Discord's out of the drawing. The code is `phoecord-android-ui/src/hide.rs` (how) and `phoecord-loader-android/src/hide.rs` (which). Run in the emulator on 26.12.2026, all but the boxes around the buttons: [what it showed](#what-the-emulator-showed).

## What can be hidden

The ids were read from Android's accessibility tree on 359.24 in the emulator (26.12.2026), so the ids are certain; the views' kinds are not known.

| Plugin | Setting | Id | At first |
|:--|:--|:--|:--|
| HideComposerButtons | `gift` | `composer.gift` | hidden |
| | `voice` | `Record Voice Message` | shown |
| | `expressions` | `composer.expressions` | shown |
| | `attachments` | `composer.attachments` | shown |
| HideNitroClutter | `shop` | `Shop`, in Settings only | hidden |
| | `quests` | `Quests`, in Settings only | hidden |
| | `boost` | `Server Boost`, in Settings only | shown |
| | `giftInventory` | `Gift Inventory`, in Settings only | shown |

Both plugins are off at first. A new place is one line in `PLACES`, with its name in the five languages.

**Never hidden:** the text field, `send`, and "Manage Subscriptions", where somebody ends a subscription. Since that row stays, the heading "Billing Settings" never stands alone. "Server Boost" and "Gift Inventory" hold things one has paid for, so they are shown until somebody chooses otherwise.

**Known, not built:** Quests, Shop and Nitro on one's own profile (`you-nav`) have no id. `CheckpointProfileEntrypoint` has one, but it is not a Nitro offer as far as I know. The Orbs card and the Wishlist tab have none.

## How a view is hidden

The view is made, changed and deleted as Rust says. Only the list of children it stands in goes to Java without it.

| Other way | Why not |
|:--|:--|
| Not making the view | Every later change of it would name a view Java does not know |
| A size of 0, or invisible | Rust's next change of the size brings it back, and the gap beside it stays |

- **Java bears it (read, live):** our own pages are taken off their navigator before they are deleted, and that works in the emulator.
- **Places.** Rust counts the hidden view in its list, and `ChildEdits` names places in it (keep 3, delete 1, insert these). Each is written anew with the places Java has. For that only the places of the hidden views are remembered, not the list. A test plays 300 random runs of edits, new names and switches against a model of Java's lists.
- **A view that becomes another.** If the button for voice messages turns into `send` by a new id, it comes back at once, at its place.
- **The box around a button.** The voice button stands in a box of its own that keeps its room without it. A box goes from its list too while everything in it is hidden, and is back in the same batch in which anything else comes into it, such as `send`, or in which the button gets another id. It has to be known for certain:
  - it was made without an id, in one batch with its list, and with a button of ours in that list. So its whole list is known, and it is followed from then on;
  - a box with nothing in it stays, and so does one with anything in it that is not hidden, one that gets an id, and one that scrolls;
  - only one box around the button, and none in Settings.

  A second random test puts boxes, buttons and names in and out: whatever is not hidden is seen.
- **A batch that cannot be read** gets the hidden views back in front of it, and nothing is hidden any more until Discord starts again. One line in the log says so.
- **Operation 12** (a view and a list of views, seen while a chat was scrolled) does something in Java that is not known. On a list with a view we follow, or about a view that is left out, it counts like a batch that cannot be read: the views come back in front of the batch, which goes on whole. The line is `hide: operation 12 on a list with a view we hide, nothing is hidden any more`. Any other one passes.
- **Lists that draw a part of their rows** (property `first`) are left alone, if they are made while something is hidden.
- **Switched off, nothing is read.** Switched on, a batch is read when it names one of the ids or a view we follow.
- **When a switch takes effect.** Off: at the next drawing. On: when the place is drawn anew. That is each opening of Settings, and for the message box perhaps only a new start, so `/phoecord toggle` asks for one there.

## Assumed about Discord

1. The voice button stands directly in its box, and that has nothing else in it. Otherwise the gap stays as it was. It also stays if the box was first drawn with `send` in it, as in a channel with a text not sent yet, until it is made anew.
2. The ids are the same in every language. "Shop" and "Record Voice Message" look like English texts. If they are translated nothing is hidden in other languages, and nothing breaks.
3. Rust deletes each view by its number. If it deleted only the box around it, a hidden button would stay in Java's memory until Discord is closed.
4. A line between two rows belongs to a row. Otherwise one line too many may be seen in Settings.

## What the emulator showed

26.12.2026, before the boxes were hidden.

- "Shop" and "Quests" gone, the gift button gone without a gap, all buttons back at once when switched off. No operation 12 on what is hidden, no crash.
- **The row beside the message box,** from Android's own tree of views (our kinds are not known): in `composer-controls-frame` one horizontal row with a box for `composer.attachments`, one for `composer`, one for `composer.gift` and `composer.expressions` together, and one for `Record Voice Message` or `send`: the same box, different ids.
- **The gap:** with the voice button hidden and an empty field, its box stayed, about 140 px at the right (the field ended at 873 of 1035). That is what hiding the box is for. **Not seen on Android yet.**

**Not done:** pressing the rows in Settings, answering and editing with hidden buttons, changing between channels, the emoji picker, a real voice message, another language, the icons on one's own profile.

## The question for the Mac

1 is answered but for the kinds, above; the others are open.

Names of ids and kinds only, no texts. With the recorder on (`android-screens.md`):

1. Open a channel. In the `tree` with `composer-controls-frame`: the lines from that view down to the buttons, with their indent. **Is each button a direct child of the same view, or in a box of its own?** Which kinds?
2. Type a letter, delete it. Which `change of` and `tree` lines come, and does a line for a view that was there show `accessibilityId`? (Is the button for voice messages the same view as `send`?)
3. Open Settings. In the `tree` with `settings.row.logout`: the lines from the section with "Shop" down to its rows. Are there views without an id between the rows?
4. On one's own profile, the four buttons under `you-nav`: for each its kind and the `res://` name of its picture.
5. Discord in another language (Russian or Turkish): `adb shell uiautomator dump`: do the ids "Shop", "Quests", "Server Boost", "Gift Inventory" and "Record Voice Message" read the same? Yes or no for each.

The recorder writes only words of its list. If the ids come out as `?` or `text`, say so and I add the words.

## The test plan

`adb logcat -s PhoeCord` beside each step.

| | Step | Expected |
|--:|:--|:--|
| 1 | Both plugins off, open a channel and Settings | Everything is there, no line with `hide:` |
| 2 | HideNitroClutter on, leave Settings, open them again | "Shop" and "Quests" are gone, the rows around them stand as before, "Manage Subscriptions" is there. `hide: Shop is left out`. PhoeCord's own row is there |
| 3 | Press every row near them, scroll, go into a page and back | Each opens its own page |
| 4 | HideComposerButtons on, start Discord again, open a channel | No gift button, no gap in its place. `hide: composer.gift is left out` |
| 5 | Type a text, delete it, type again, send, answer a message, edit one | The box, `send` and the other buttons come and go as always |
| 6 | Hide the voice button too, start again; type and send | `send` appears with the text and works; with an empty field no voice button **and no gap: the field goes to the right edge**. `hide: the box around Record Voice Message is left out`. Ten times quickly: `send` is there each time |
| 7 | Hide all four, start again; type and send | Only the field over the whole width, and `send` with a text |
| 8 | Switch HideComposerButtons off, go back to the channel | The buttons are back, without a new start |
| 9 | Change channels twenty times, open the emoji picker, turn the screen, go Home and return | No crash, no line that ends with `nothing is hidden any more` |
| 10 | With the voice button hidden: leave a text unsent, go to another channel and back, delete the text | `send` is there with the text. Is there a gap without it? |
| 11 | Voice button shown, the others hidden: record a voice message and send it | As without the plugin |
