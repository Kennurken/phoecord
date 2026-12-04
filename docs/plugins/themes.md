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
- `[remap]` and `[background]`: see below (task 3.1.4).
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

## Colours outside the palette

`[remap]` draws one colour as another wherever the client builds it: colours written in the
client's own code that no token holds, and palette colours alike (task 3.1.4).

```toml
[remap]
"#1a1a1e" = "#101014"        # this colour at any alpha; its alpha is kept
"#5865f266" = "#ff007766"    # exactly this colour, alpha included
"#2b2c31" = "#20202880"      # this colour at any alpha, drawn at alpha 0x80
```

- Keys and values are hex only: `#rgb`, `#rrggbb` (any alpha matches, and a value of this form
  keeps it), `#rgba`, `#rrggbbaa` (exact). An exact key wins over a key without alpha.
- A remap of a value the palette also holds changes that token too.
- At most 256 entries; a bad entry is skipped and reported as `remap.<key>`.
- Applies from the client's start and on every edit of the file (checked live on 0.1.0.2208).

## Background picture

```toml
[background]
image = "midnight.png"   # next to theme.toml, or an absolute path
```

The loader serves the picture on `127.0.0.1` and draws it behind the whole client (task 3.1.4),
title bar included, with its aspect kept and centred (it is not cropped to fill the window).
The client's surfaces are opaque, so the picture shows only where the theme makes them
translucent. On 0.1.0.2208 two colours cover the whole window, and both have to go:

```toml
[remap]
"#121214" = "#00000000"   # the base under the window: server list, channel list, main panel
"#1a1a1e" = "#00000000"   # the main panel: friends list, header
```

(Or with alpha, e.g. `"#1a1a1e" = "#1a1a1e99"`, to tint the picture.) With `#121214` fully
transparent the title bar area shows the system's own title bar (light on a light Windows
theme); a little alpha keeps it dark. Translucent `[colors]`
tokens would do it too, but on 0.1.0.2208 `[colors]` applies only after the client's own theme
changes once (an open issue of 2.3.1); `[remap]` applies from the start.

- png, jpg, webp or gif, at most 32 MB.
- Drawn as it is: Phoenix cannot blur (the window is drawn opaque, see
  `docs/phase-3/ai/ledger.md`), so a blurred or dimmed background is a picture that is already
  blurred or dimmed. The setup's "Save to PhoeCord" will write one so (3.1.4, after 3.1.3).
- Checked live on 0.1.0.2208: the picture loads from the loopback address and shows behind the
  client with the two remaps above.
- A new picture (an edit of `theme.toml`) shows at the next redraw of the whole window, for
  example a resize; until then the old one stays.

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
