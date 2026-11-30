# Compare

A Beyond Compare–style comparison tool for Linux, built with Rust + egui/eframe.

![Compare](shots/compare.png)

## Features

- **Folder Compare** — background scanning with Beyond Compare's progressive
  coloring (gray while loading, white = same, purple = orphan, red = newer or
  different), custom folder/file icons, resizable/sortable columns
- **Sessions** — multiple comparison tabs, saved sessions for quick reopening,
  Session Settings (Specs, Comparison, Handling, Name Filters)
- **Sync operations** — Copy to left/right, Delete on left/right, Mirror and
  Update presets with a preview before anything is written
- **Text Compare** and **Hex Compare** for file pairs
- **Media Compare** — reads tags from MP3 (ID3v1/v2), FLAC, MP4/M4A/MOV and WAV
  with no external dependencies and compares every field side by side
- **Fast on huge trees** — directory types come from `readdir` (no per-entry
  stat), the UI rebuilds are throttled, and content checks run on background
  workers so the interface never freezes
- Case-insensitive folder paths (`/mnt/pool/Music/music` finds `Music`)
- Optional lazy scanning (top level first, subfolders read when expanded)
- Inter UI font bundled, with system Noto CJK + symbol fallbacks so every
  language renders

## Install

Any Linux, no administrator rights needed:

```sh
tar -xzf compare-<version>-linux-x86_64.tar.gz
cd compare-<version>-linux-x86_64
./install.sh
```

This puts `compare` in `~/.local/bin` and adds a launcher to your app menu.
Uninstall with `./install.sh --uninstall`.

On Arch-based systems (such as Omarchy):

```sh
cd app && makepkg -f --noconfirm && sudo pacman -U compare-<version>-1-x86_64.pkg.tar.zst
```

Note: the `compare` command may collide with ImageMagick's `compare` utility on
some systems; the app menu launcher always uses the full installed path.

## Building

```sh
cd app
cargo build --release
sh package.sh   # writes dist/compare-<version>-linux-x86_64.tar.gz
```

## Usage

Type a folder path on each side and press Enter to scan. Double-click a file to
open the Text/Hex/Media comparison for it; double-click a folder to expand it.
Everything else lives in the menu bar (Session, Actions, View, Tools, Help).
