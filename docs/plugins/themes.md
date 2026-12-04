# Themes

A PhoeCord theme is a small TOML file with a name and a palette. The Phoenix loader reads it and
paints the client with it (task 2.3.1); while you edit the file, the client follows within two
seconds.

> **Status.** The format, the colour parser, the file watcher, the three built-in themes and the
> hook that writes a theme into Phoenix's palette are written. The hook is not run on Phoenix yet
> (the live check is task 2.5.1), so what a theme changes there is not confirmed.

## The file

Put it as `theme.toml` next to `config.toml`. It is read when the client starts, and only when it
sets at least one real palette token.

```toml
name = "Midnight"

[colors]
background-base-low = "#101014"
background-base-lower = "rgb(20, 20, 26)"
text-default = "hsl(0, 0%, 93%)"
text-muted = "#9a9aa6cc"     # with alpha
background-brand = "#8c9eff"
```

- `name`: shown in the themes picker. Without it, the file name is used.
- `[colors]`: Phoenix palette token → colour. The keys are Phoenix's own 749 design-token names
  (`background-brand`, `text-default`, `border-subtle`, …; the full list is
  [`tokens_data.txt`](../../crates/phoecord-loader/src/theme/tokens_data.txt)). A key that is not
  one of them is skipped and reported in the loader log; the rest of the file still applies.
- Colours: `#rgb`, `#rgba`, `#rrggbb`, `#rrggbbaa`, `rgb()` / `rgba()`, `hsl()` / `hsla()`.
- A bad entry (unknown shape, a colour that does not parse) is skipped and reported; the rest of
  the theme still loads.
- The first time the client reads its palette, the loader log gets one `theme: first call:` line
  with the palette's tag and the first 24 default colours by token name.

The tokens the built-in themes set (which token paints which surface is read from the names and
from Discord's own `--background-base-*` variables, not yet checked on a running client):

| Token | What it paints |
|:---|:---|
| `background-base-low` | The chat and the main panels |
| `background-base-lower` | The channel list and side panels |
| `background-base-lowest` | The server list |
| `background-surface-high` | Menus, popouts, tooltips |
| `text-default` | Normal text |
| `text-muted` | Secondary text, timestamps |
| `text-link` | Links |
| `background-brand` | Buttons and accents |
| `status-online`, `status-warning`, `status-danger` | Status colours |

## Built-in themes

In [`themes/`](../../themes/) of the repository:

| File | Theme |
|:---|:---|
| `default.toml` | Discord (default): sets nothing, so the client keeps its own colours (its default values are not known yet) |
| `light.toml` | Discord Light |
| `high-contrast.toml` | High Contrast: black surfaces, every text colour at least 7:1 (WCAG AAA) |

## From a Vencord theme

```
phoecord theme import Midnight.theme.css --out midnight.toml
```

A Vencord theme is CSS for the web client. What carries over to a native palette are its colour
variables (`--background-primary: #313338;` on `:root`, `.theme-dark` and so on); `var(--x)`
references inside the file are followed. Everything else (selectors, layout, fonts, images,
`@import`ed files) has no counterpart and is not read.

The command prints, on the error stream:

- **No palette token for:** colour variables that map to no Phoenix token;
- **Skipped:** mapped variables whose value is not a colour PhoeCord reads (`var()` to a variable
  the file does not define, a gradient, a keyword).

Without `--out` the theme is printed. `--name` sets its name (default: the file name).

The variables it knows, by token:

| Token | Discord CSS variables |
|:---|:---|
| `background-base-low` | `--background-primary`, `--background-base-low`, `--bg-base-primary` |
| `background-base-lower` | `--background-secondary`, `--background-base-lower`, `--bg-base-secondary` |
| `background-base-lowest` | `--background-tertiary`, `--background-base-lowest`, `--bg-base-tertiary` |
| `background-secondary-alt` | `--background-secondary-alt` |
| `background-surface-high` | `--background-floating`, `--bg-surface-overlay` |
| `text-default` | `--text-normal`, `--text-default`, `--text-primary` |
| `text-muted` | `--text-muted`, `--text-secondary` |
| `text-link` | `--text-link` |
| `background-brand` | `--brand-experiment`, `--brand-500`, `--brand-new-500` |
| `status-online` | `--green-360` |
| `status-positive` | `--status-positive` |
| `status-warning` | `--status-warning`, `--yellow-300` |
| `status-danger` | `--status-danger`, `--red-400` |

When several of them are in one file, the last one wins, as in CSS.

## From the setup's themes tab

The setup's Themes tab (PDSTheme's editor, Phase 3) builds a theme with six editors and a live
preview. **Save to PhoeCord** writes it as a PhoeCord theme:

- `<data>/themes/<name>.toml` for Phoenix, listed by the themes picker and, unless switched off,
  made the active theme (`theme.toml`). Saving again after an edit replaces the same file; a
  built-in theme is never replaced (the name gets `-2`).
- `<data>/themes/<name>.css` next to it, the full stylesheet for Electron clients, and a copy in
  each Vencord or Vesktop themes folder found on the computer (a switch per folder). Enable it
  there in Settings → Themes.

Phoenix has no CSS, so only colours carry over. Each surface is the theme's surface colour laid
over the window's background at the theme's surface opacity; the accent, text and muted colours
go to the tokens that carry them (`background-brand`, `text-link`, `mention-foreground`,
`text-default`, `text-muted`, inputs, borders, scrollbars, about 60 tokens). The tab lists what
stays Electron only: fonts and sizes, a gradient (Phoenix gets the colour halfway between), the
background picture, see-through surfaces, corner radius and the button, avatar and message
styles, glass, motion, custom CSS.
