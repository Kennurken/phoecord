# Discord posts for 0.10.2 (to be posted when the release is signed)

Draft: early-access Phoenix opens through the "Discord Phoenix (PhoeCord)" shortcut (owner's decision 2026-12-11: sideloading next to Phoenix does not work).

## #news

```
## 🔥 PhoeCord 0.10.2: Discord Phoenix early access

Discord now lets people try Phoenix right from the normal app: **Settings → Phoenix → Switch to Phoenix**. PhoeCord 0.10.2 works with it.

**How to get going**
1. Update PhoeCord (installed copies update themselves, or grab it from https://phoecord.dev/download).
2. In Discord: **Settings → Phoenix → Switch to Phoenix**. Discord restarts into Phoenix.
3. Open Discord with the **Discord Phoenix (PhoeCord)** shortcut. PhoeCord's section is at the bottom of Settings.
No **Phoenix** page in your settings? You don't have early access yet: install Phoenix from the PhoeCord app (**Install → Install Discord Phoenix**).

**Good to know**
- **Use the PhoeCord shortcut.** Discord's own shortcut opens Phoenix without plugins. After Discord updates Phoenix, the PhoeCord shortcut just starts the new version; a version PhoeCord doesn't support yet opens without plugins until a PhoeCord update.
- **Installed Phoenix with PhoeCord before?** It keeps working and shows as "Phoenix installed somewhere else". To move to the early-access one, switch in Discord's settings; you'll sign in once there, it has its own data.
- **Canary 2.0.101368 and newer** still start without plugins. We're on it.
- **Intel Mac:** no release build any more; build from source (https://phoecord.dev/wiki#build).

Thanks to <@779870625938276394> for the bug report and finding a workaround 🩷

Something off? Tell us in <#1575717648891781302>.
```

## #changelog

```
## 🚀 PhoeCord 0.10.2 · Dec 11
- **Discord Phoenix early access:** switch to Phoenix in Discord's settings, then open it with the **Discord Phoenix (PhoeCord)** shortcut.
- **Install Discord Phoenix** in the PhoeCord app shows its button again (it spun forever on a PC without Phoenix) and first points you to early access.
- **Fixed:**
  - "Discord did not start" no longer pops up when Discord did start;
  - PermissionsViewer, ViewIcons, MemberCount, ShowConnections and a few more work again on a normal Phoenix start;
  - a cancelled Phoenix download no longer blocks the next one;
  - dropdowns in plugin settings show readable names.
- **New:** ImageZoom's lens: hold the left button on a picture to magnify it.
- Intel Macs: build from source.
**Download:** https://phoecord.dev/download · https://github.com/Nanda070/phoecord/releases/tag/v0.10.2
Installed copies update themselves.
```

## #faq (new and changed items)

New, before "Which Discord Phoenix builds work now?":

```
**How do I get Discord Phoenix?**
> If you have early access: open Discord → **Settings → Phoenix → Switch to Phoenix**, then open it with the **Discord Phoenix (PhoeCord)** shortcut. No **Phoenix** page in your settings? Install it from the PhoeCord app: **Install → Install Discord Phoenix**.
```

```
**I opened Discord and PhoeCord isn't there.**
> Open it with the **Discord Phoenix (PhoeCord)** shortcut (Start menu or desktop). Discord's own shortcut starts Phoenix without PhoeCord.
```

Change "I never had Discord Phoenix. Can PhoeCord install it?" to:

```
**No Phoenix page in Discord's settings. Can PhoeCord install Phoenix?**
> Yes. PhoeCord app → **Install** → **Install Discord Phoenix**, or `phoecord phoenix install [--release stable|canary]`. It downloads Discord's own package, checks its SHA-256 and installs it. Nothing of your other Discord is replaced.
```

Change "Which Discord Phoenix builds work now?": add "including the early-access Phoenix from Discord's settings".
