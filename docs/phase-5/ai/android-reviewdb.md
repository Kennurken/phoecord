# ReviewDB in profiles on Android (5.4.3)

Written on 26.12.2026. **None of it has run in the app.** The tests use a profile made by hand in the form that was seen on 359.24 (359024): the structure, never the names or texts.

Read only, off at first: a section at the end of the profile with the number of reviews and the first five, or "No reviews". No writing, no voting, no sign-in to ReviewDB.

## Whose profile it is

No id in the profile holds the user's number, and the drawing comes 2 ms after the press, before any answer. I considered two ways:

| Way | Why, or why not |
|:--|:--|
| The request `/users/{id}/profile` that goes out around the opening | Not taken. The client may have the profile already and send nothing, while a request for somebody else falls into the same moment: one request would look certain and be the wrong person |
| **The address of the picture that is drawn** | Taken. `cdn.discordapp.com/avatars/<user>/…`, `/guilds/<server>/users/<user>/avatars/…`, the same with `banners`. It is the picture at the top of this very profile |

All such addresses in the banner and the picture have to name the same user. If they name nobody or two, there is no section. So **somebody without a picture and a banner of their own gets none**: Discord's default pictures have no number. If the client later changes the picture to another user's in the same views, our two texts are emptied.

**Assumed:** that the property `uri` of these pictures holds the full `https` address. The recorder writes only that it is a text. If it does not, no profile gets a section, and the log says `profile: its picture names nobody, no section` or `profile: it has no address of a picture, no section`.

## Where and how

`phoecord-android-ui/src/profile.rs`: `profile-scroll` (a `scroll`) > one `stack` > one `view`: the first child a `stack` with the banner, the last a `view` with the content. In the content the first child is the `stack` with the picture; the last view of its last view holds the sections. Each has to begin with a `text` of the role `header`. In anything else, with a `profile-tab…` too, nothing is drawn and one line says why (each reason once a start).

- **The look** is copied from one of Discord's sections: its box, its header, a plain text and the boxes this text is in. What listens to a press, names and limits of lines are left out. A text in parts (formatted) or in a box of fixed size is not copied; without any plain text there is no section.
- **The section comes with the profile**, in Discord's own batch, with "Loading…" or what is known already. When the reviews arrive only the texts of our two views change, at the end of a `nativeDispatch` as the settings page does. No list of Discord's is touched then.
- **It stays last** when Discord sets its list anew, and its views are deleted in the same operation as Discord's.
- After a batch that cannot be read, a drawing Java refuses, or a drawing from another thread, nothing of ours is changed any more.
- **Known gaps:** a change of the theme does not repaint ours until the profile is opened again; a profile whose sections come only later gets none.

## What is asked of ReviewDB

`GET https://manti.vendicated.dev/api/reviewdb/users/{id}/reviews`, only when a section was drawn, and for a user again after ten minutes at the earliest. **The site learns the number of each user whose profile gets a section, and the phone's address**; the plugin's text on the page says the first. Nothing for your own profile, nothing with the plugin off. The reviews are kept in memory only.

Reviews by people you blocked are left out. Whom you blocked is known from `READY`, so after switching the plugin on Discord has to be opened again for that.

## Steps for the Mac

The recorder may stay on. Watch `adb logcat -s PhoeCord | grep ' profile: '` all the time. Send structure and lines only, no names and no texts of reviews.

| | Step | Pass, or send back |
|--:|:--|:--|
| 1 | `/phoecord plugins` | `review_db` is there and off. Open the bot's profile: no section of ours, no `profile:` line |
| 2 | `/phoecord toggle id:review_db`, close Discord and open it, open the profile of a user **with a picture of their own**, without tabs | A last section "Reviews" with "Loading…", then "Reviews (n)" or "No reviews". If nothing: the `profile:` line |
| 3 | A picture of the section beside the one above it, dark and light theme | Same box, same letters, text not cut, nothing under the edge of the screen when scrolled down |
| 4 | Swipe the profile away, open the next one, ten times quickly, two users in turn | Each its own number of reviews, no crash |
| 5 | From a profile open another one on top (mutual friends), go back | Both keep their own section |
| 6 | A user with a default picture | No section, `its picture names nobody` |
| 7 | A profile with tabs; your own profile | No section; `it has tabs` for the first, no line for the second |
| 8 | Airplane mode, a profile not opened before | "The reviews could not be loaded" after at most 15 s, Discord goes on. Airplane mode off, open it again: the reviews |
| 9 | Close the profile while it says "Loading…", then turn the phone with a profile open | No crash. After turning: is the section still there |
| 10 | Type a note in the profile, save it | Discord's note works as before, ours stays last |
| 11 | Switch the plugin off, open a profile | No section |
