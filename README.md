# Marke for macOS

Marke is a file manager for Apple silicon Macs with tabs, Quick Search and a window switcher.

## What’s new in 0.15.3

- **Folder sizes update as you browse.** Sort by Size to see rows move as measurements arrive. An ellipsis means the scan is still running.
- **Home shows where the space went.** The total includes both **My files** and a separate group for Library, Applications and dot-prefixed items. For example, 119 GB overall and 70 GB in My files leaves about 49 GB in that second group. Partial scans and shared APFS blocks can affect estimates.
- **Keep the sidebar collapsed.** Turn off **Expand the sidebar to the current folder** to keep your own branches open or closed while navigating.
- **Select multiple files.** Control-click or Command-click to toggle individual items, Shift-click to select a range, or Shift-drag to draw a selection box.
- **Switch between similar windows.** Option-Tab distinguishes windows with matching names and checks whether macOS reached the requested full-screen Space, including for Brave.

[Download Marke 0.15.3 for Apple silicon](https://github.com/harsheye/MArke/releases/download/macos-v0.15.3/Marke-0.15.3-arm64.dmg) · [Release notes and SHA-256 checksum](https://github.com/harsheye/MArke/releases/tag/macos-v0.15.3)

## Install

Requires macOS 14 or later. This build uses a local signing certificate and has no Apple notarization. Gatekeeper may block it. Verify the download against the published checksum before opening it.

1. Quit any running copy of Marke, including its background service.
2. Open the disk image and drag Marke into Applications.
3. Launch Marke and choose which optional services to enable. Grant Accessibility access if you use the window switcher. Choose the folders Quick Search should index.

## Get started

Hold Option and press Tab to browse windows. Type to filter by title or app. In Quick Search, try a date query such as `PDFs from last week`. Marke stores its own tags separately from Finder tags.

See the [macOS guide](packaging/macos/README.md) for shortcuts, permissions, the Terminal launcher and build instructions. When [reporting a switching issue](https://github.com/harsheye/MArke/issues), include your macOS version, the target app, the number of windows and which ones were full screen.

## Source and license

Marke is a modified version of [Arke](https://github.com/Koimsurai/Arke). See the [AGPLv3 license](LICENSE), [notices](NOTICE) and [trademark policy](TRADEMARK.md).
