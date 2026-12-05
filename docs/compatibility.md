# Rofi compatibility in v0.1.0

`rofi-rs` is an independent launcher with a subset of Rofi’s modes. Keep upstream Rofi installed for scripts, window selection, or custom configuration that depends on its complete interface.

| Area | GTK | Native Wayland |
| --- | --- | --- |
| `-show drun` | XDG desktop entries, launch history and prepared prefix search | Same catalog and search |
| `-show files` | Indexed file search using plocate | Same worker and result limits |
| Rofi palette file | Reads six literal hex values from `$XDG_CONFIG_HOME/rofi/colors.rasi`, or the corresponding file under `$HOME/.config` | Uses the built-in palette |
| Rasi config and themes | Uses its own layout, bindings and options | Uses its own panel, bindings and options |
| `-dmenu` | CLI delegates to `/usr/bin/rofi` | Native subset described below |
| `--toggle` and `--warm` | Resident application mode | One-shot windows |
| Display stack | GTK 4 with layer-shell on Wayland | Wayland layer-shell with Cairo, Pango and shared-memory buffers |

The six GTK palette names are `bg`, `border-color`, `bg-hover`, `fg`, `fg-muted`, and `accent-soft`. Values use `#RRGGBB` or `#RRGGBBAA` followed by a semicolon. For example:

```css
* {
    bg: #15181cee;
    fg: #eeeeee;
    border-color: #697480;
}
```

The launcher reads desktop visibility entries and can seed its history from `$XDG_CACHE_HOME/rofi3.druncache`. It stores its own recent history in `rofi-rs/history` under the cache directory. Launcher-side preferences in `config.rasi`, Rasi imports and references, theme layouts, `-theme`, `-theme-str`, custom keybindings, `-matching` settings, `-monitor`, X11, Rofi plugins and modes such as `run`, `window`, `ssh` and scripted modes are outside the supported interface. Use system Rofi for those workflows.

## Native dmenu scripts

```sh
printf '%s\n' 'Open notes' 'Open browser' |
  rofi-rs --backend native -dmenu -i -no-custom -p 'Choose' -format i:s
```

Input is finite UTF-8 read to EOF, up to 16 MiB and 100,000 rows. Matches are whitespace-separated substring tokens in input order. Enter writes the selected result and exits 0. If custom input is allowed, Shift+Enter submits the query. Escape exits 1 with empty stdout. The query accepts up to 4,000 UTF-8 bytes.

Supported options are `-i`, `-p`, `-l` or `-lines` (1–30), `-sep` (one character), `-filter`, `-selected-row`, `-no-custom`, `-sync`, `-no-config`, `-dump`, and `-format` with `s`, `i`, `d`, `f`, `q`, and `F`. The built-in theme and result order differ from upstream options for sorting, normalization and matching. Use the default `rofi-rs -dmenu` delegation for asynchronous stdin, markup, row metadata and icons, multi-select, `-only-match`, `-format p`, or custom output codes. [Rofi 2.1.2 dmenu manual](https://davatorium.github.io/rofi/2.1.2/rofi-dmenu.5/)

## Native input, focus and outputs

Native is keyboard-driven. It uses compositor XKB layout and modifiers, compose, grapheme-aware editing and compositor repeat settings. Basic text-input-v3 support applies IME commit and preedit. Visual bidirectional caret movement, clipboard paste, full accessibility integration and precise IME candidate positioning are outside this release.

The compositor selects the output. The panel uses one seat and exclusive keyboard focus while mapped. A focus loss stops repeat and clears preedit. A closed layer or removed seat dismisses the window. Fractional scale and viewporter support are used together when advertised, with integer scaling as a fallback. Automatic placement, mixed-DPI transitions and IME behavior vary by compositor. [Native audit and live test matrix](../benchmarks/production/REPORT.md)
