# Capture README media on Hyprland

Run these commands from the root of your checkout in an active Hyprland terminal. The captures use the installed rofi-rs v0.1.0 binaries.

## Set up the capture area

If needed on Arch Linux, install the capture tools.

```sh
sudo pacman -S --needed grim slurp ffmpeg
```

Open the launcher to see where it appears, then close it with Escape. Switch to an empty workspace, use a plain background, and select a crop covering that area with a little margin. Keep the same output, workspace and scale for the rest of the capture. Review the crop for private filenames, application titles and notifications before recording.

```sh
mkdir -p assets/screenshots
launcher="$HOME/.local/opt/rofi-rs-v0.1.0/rofi-rs"
region="$(slurp)"
test -n "$region"
```

## Take the screenshots

Run the GTK block. Leave the launcher visible until the capture completes, then press Escape.

```sh
(sleep 3; grim -g "$region" assets/screenshots/gtk-drun.png) &
"$launcher" --backend gtk -show drun
```

Pick a harmless filename basename that is already indexed, and verify the paths in the visible results are suitable for publication. Start the native capture, type that basename and wait for the results. Keep the launcher open until the capture completes.

```sh
(sleep 7; grim -g "$region" assets/screenshots/native-files.png) &
"$launcher" --backend native -show files
```

## Record a demonstration GIF

This command samples the live launcher with Grim and encodes the frames with FFmpeg. Use the same terminal as for the screenshots to reuse the selected region. Type a short application query, use the arrows to change the selection, and press Escape within about six seconds.

```sh
(
  set -eu
  cd "$HOME/Projects/rofi-rs-public-v0.1.0"
  launcher="$HOME/.local/opt/rofi-rs-v0.1.0/rofi-rs"
  region="${region:-$(slurp)}"
  test -n "$region"
  work="$(mktemp -d)"
  trap 'rm -rf "$work"' EXIT
  touch "$work/recording"
  (
    frame=0
    while [ -f "$work/recording" ]; do
      frame=$((frame + 1))
      grim -g "$region" "$work/frame-$(printf '%06d' "$frame").png"
      sleep 0.08
    done
  ) &
  recorder=$!
  "$launcher" --backend native -show drun
  rm "$work/recording"
  wait "$recorder"
  ffmpeg -hide_banner -loglevel error -n -framerate 10 -i "$work/frame-%06d.png" \
    -filter_complex "split[a][b];[a]palettegen=stats_mode=diff[p];[b][p]paletteuse=dither=sierra2_4a" \
    -an -loop 0 assets/demo.gif
)
```

Review `assets/demo.gif` in the [README demo section](../README.md#demo). [Hyprland capture guide](https://wiki.hypr.land/useful-utilities/screenshots-and-recording/)

## Project graphics

- [Logo](../assets/logo.svg)
- [Light banner](../assets/banner-light.svg) and [dark banner](../assets/banner-dark.svg)
- [1280 × 640 social preview](../assets/social-preview.png) and its [SVG source](../assets/social-preview.svg)
- [Benchmark chart generator](../assets/benchmarks/render.py)

Regenerate the charts with `python3 assets/benchmarks/render.py`. The generator validates the published CSV checksum and compares its medians to the published JSON. To set the social preview, upload the PNG under **Settings → General → Social preview** after approving the README changes. [GitHub social preview settings](https://docs.github.com/en/repositories/managing-your-repositorys-settings-and-features/customizing-your-repository/customizing-your-repositorys-social-media-preview)
