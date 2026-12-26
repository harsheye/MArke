# Marke for macOS · Local prototype

Built on Apple silicon with macOS 27.3, Command Line Tools and Cargo 1.100.1. Run from the repository root.

```sh
./packaging/macos/setup-signing.sh  # Once per Mac user for local development
./packaging/macos/build.sh
./packaging/macos/test.sh
./packaging/macos/dmg.sh  # Verify and package the signed app under target/
open target/Marke.app
```

The build script stages and verifies the signed development bundle before replacing the previous app. Quit before rebuilding. To start in a specific folder with Marke closed, use `open target/Marke.app --args "$PWD"`. The bundle lives in Cargo's target directory and can be regenerated after a clean.

## Open a folder from Terminal

After building, link the launcher once from the repository root. Make sure `~/.local/bin` is on your PATH.

```sh
mkdir -p "$HOME/.local/bin"
ln -s "$PWD/packaging/macos/marke" "$HOME/.local/bin/marke"
marke .
marke /Applications
marke "path with spaces"
```

The command accepts one directory and resolves relative paths from your shell. It opens the signed build in `target/Marke.app` and uses Marke’s tab or window settings when already running. Quit any older build once after upgrading.

## Persistent local signing

The setup script creates a local, self-signed code-signing identity in the user's login Keychain. The private key is imported as non-exportable. Its certificate fingerprint lives in `~/Library/Application Support/Arke/Signing/identity.sha1`, outside the repository and Cargo’s build directory. Repeating setup checks the existing pin. No system trust settings are changed.

Use `packaging/macos/build.sh` to rebuild. The script checks the bundle ID and pinned certificate. On a normal local rebuild it also compares the designated requirement to the existing certificate-signed app and verifies the new bundle against that requirement before replacing it. If signing or verification fails, the last signed app stays in place. The raw Cargo binary has a different identity. For Apple distribution builds use a suitable Apple identity via `ARKE_CODESIGN_IDENTITY` and a separate distribution and notarization process. An explicit value of `-` requests an ad hoc signature and loses continuity.

Keychain may ask for permission for `/usr/bin/codesign` to use the Arke Local Development key. That approval is independent of Full Disk Access. A denied key request can produce `errSecInternalComponent`. The local certificate may appear as untrusted for distribution. Check the actual bundle with `codesign --verify --strict --verbose=2 target/Marke.app` and inspect its identity with `codesign -dr - target/Marke.app`. The designated requirement should contain the identifier and certificate fingerprint. The optional `packaging/macos/test-signing.sh` signs a temporary copy with a changed version, compares the two requirements and verifies each app against the other’s requirement. It needs access to the signing key.

Keep the same certificate, bundle ID and path. Switching from ad hoc signing can require one fresh privacy approval. A stable signing requirement helps macOS recognize updates, but macOS controls privacy decisions. See [Apple’s code signing requirements](https://developer.apple.com/documentation/technotes/tn3127-inside-code-signing-requirements/).

## Folder access and optional Full Disk Access

The welcome screen offers three choices. **Keep Current Settings** leaves your current search locations and system permissions alone.

1. **Selected Folders** replaces search locations with checked common folders, custom folders and external drives.
2. **My Files** indexes your home directory except Applications, Library and hidden folders. This covers ordinary files in the home directory itself and new personal folders. Reapply under **Settings → Search → Use My Files**. To switch back, remove the home root and add folders.
3. **Full Disk Access** opens System Settings after confirmation. Approve Marke manually and reopen it. This option keeps the current index scope. [Apple’s Full Disk Access guide](https://support.apple.com/en-us/149699) describes the system permission.

## Storage and permissions

Open your home directory to see **My files** in the status row with Calculate folder sizes enabled. Individual files show logical lengths. Folder rows show allocated file space, skipping symlinks, nested mounts and repeated hard links within each walk. My files combines those values for personal items, excluding Applications, Library and hidden folders. APFS clones can share blocks, so these estimates need not add up to disk usage. Partial totals indicate incomplete folder measurements. Inaccessible descendants may be omitted. Disk usage is capacity less available space for the whole volume, including other users and system files.

List rows show Unix permissions. Compact tiles show the same permissions in octal. A locked directory failed the read or traversal check at listing time. Refresh after changing access. Mode bits describe owner, group and others. ACLs and macOS privacy controls can further affect access. Use Rename explicitly, including from the context menu.

## Optional root session

Only use **Open-Marke-as-Root.command** with a trusted signed local build. The launcher verifies the pinned signing identity and requests administrator authentication in Terminal with sudo. The separate process uses /var/root for settings and starts at /. It displays a root warning before opening. Quit promptly when finished. This does not enable root login or grant Full Disk Access.

## Remembered folders

Marke saves selected paths, available volume identities and Foundation bookmarks in per-user settings. It resolves bookmarks without mounting disks or showing a picker and checks directory readability before indexing. Reconnect the original drive or reselect an unavailable folder. Older entries without bookmarks use their saved paths and volume checks. Removing an entry drops its bookmark and stops indexing that root. The unsandboxed app can still browse other accessible locations. macOS controls grants and revocation under Privacy & Security. Keep a stable signing identity across builds.

## Browse

Use the Favorites tiles to open Desktop, Downloads, Documents, Pictures, Movies or Music. Click the home directory under This Mac to browse your own files. Use Return to open a selection, or double-click. Use the breadcrumb links for ancestors.

| Keys | Action |
|---|---|
| ⌘L | Edit the path, including ~/Downloads |
| ⌘↑ / ⌘↓ | Parent / open selection |
| ⌘[ / ⌘] | Back / forward |
| ⌘R | Refresh |
| ⌘F | Filter this folder |
| ⌘⇧F | Search subfolders |
| ⌘K | Search all indexed folders |
| ⌘⇧. | Toggle hidden items |
| ⌘T / ⌘W | New tab palette / close tab |
| ⌘, / ⌘Q | Settings / quit |

The Command shortcuts supplement Marke's Control shortcuts. Some hints still show the originals. The native menus are in English. Preferences are stored in ~/Library/Application Support/Arke/settings.json. Finder settings are untouched.

## Quick Look and thumbnails

Select a file and press Space. Marke gives local file URLs to the system Quick Look panel. With several files selected, use the arrow keys or Quick Look’s index sheet to browse them. Space or Escape closes the panel. A configured external preview command takes priority. Marke retains its own preview for archive entries and remote locations.

Use Large icons or Photos to see thumbnails. Marke’s thumbnail and network thumbnail settings still control loading. The existing media workers and cache use Quick Look Thumbnailing for pictures, movies and supported documents. Quick Look requests time out after five seconds. The preview pane uses Core Graphics for PDF pages and retains Marke’s text, code and folder views. Installed preview providers and filesystem access determine what can be displayed.

## Dragging files

Drag local items from the list, grid, columns or shelf past the window edge to hand them to AppKit. Finder receives file URLs. Cross-application file drops offer a copy in both directions. Within Marke the drag setting determines whether a same-volume drop moves or copies. Hold Option for a copy. The normal conflict dialog and progress center handle incoming copies. Finder controls transfers dropped into Finder. Promised files and dragging from an archive or remote server into Finder are outside this prototype.

The smoke suite exercises the GPUI viewport exit, native payload, session end, incoming drop, thumbnail preferences and native image and PDF rendering. For a manual Finder check use two disposable folders. Drag a file and folder from Marke into Finder, check the originals, then drag another file from Finder into Marke. Repeat the incoming drop and select Keep Both. Cancel an outbound drag with Escape and check that the source remains intact.

## File operations

| Keys in the file list | Action |
|---|---|
| ⌘C then ⌘V | Copy, including file URLs from Finder |
| ⌘C then ⌥⌘V | Move the copied selection here |
| ⌘X then ⌘V | Cut and move within Marke |
| ⌘Return or F2 | Rename |
| ⇧⌘N | New folder |
| ⌘Delete (backspace) | Move to macOS Trash |
| ⌘Z / ⇧⌘Z | Undo / redo supported operations |

Marke uses the existing conflict dialog. Keep Both assigns an unused name, Skip leaves that item alone, and Replace overwrites the existing file. **Undo cannot recover the previous contents after Replace.** A taken rename is refused. On a move between volumes, Marke reads back and compares file data before removing originals. It requests extended attributes, resource forks and ACLs through Darwin's fcopyfile. Filesystem support varies. A failed metadata operation can stop a transfer.

Under Settings → File operations, adjust same-drive queuing, copy verification, Trash confirmation and extension warnings. Long operations appear in the progress center with pause, resume and cancel. Very short jobs can finish before the progress card appears. Cancel stops outstanding work. Items already finished can remain in the destination. Newly copied folders are staged under a hidden temporary name on the destination volume before publication.

Marke uses the system Trash for local files. Undo needs the trashed item to remain available and the original name to be free. A failed Trash request does not trigger permanent deletion. The Trash page reads your home Trash and per-user Trash on mounted local volumes. It shows the current file name and modification date. Use Cut and paste into a folder to recover an item there, or Show in Finder for Put Back and permanent deletion. If macOS blocks listing, use Open Trash in Finder or grant Full Disk Access to the installed app and reopen it.

Run `./packaging/macos/test-operations.sh` to exercise moves and undo on a temporary 64 MB APFS image and Trash and restore on a generated test file. The main test suite uses a private pasteboard and disposable files for file operation checks.

## Live search

Marke retains the existing bundle ID `local.doomsday.Arke`, signing key and Arke data directories so existing profiles continue to work. The first signed build compares its identity to the previous Arke.app.

Use **⌘K → This Mac** to search across the folders selected in **Settings → Search**. Try `valor dist folder rusti` or `dist rusti valor folder`. All terms must occur somewhere in the path and at least one must match the final folder name. Intervening directories are allowed. For a mixed file and folder search, omit the word `folder`. Dependency folders are ranked after project folders for equally exact names.

The packaged app requires full Xcode for Swift and App Intents metadata extraction. Run `packaging/macos/build.sh` from the repo root. The plain Cargo build omits this bridge. Use an Apple Development or Developer ID Application identity with a Team ID for system registration. Changing the signing identity can require granting folder access again. The local development certificate can pass codesign verification while macOS rejects App Intents and Core Spotlight.

On a registered build, **Marke → Spotlight… → Share Names** opts into direct system results for up to 1,000 files and 1,000 folders. This sends names and up to four ancestor names to the on-device index. Spotlight controls matching and ranking. Marke checks its local index revision every five seconds while running. Stop Sharing requests removal of Marke’s entries. System results can remain stale while Marke is closed or if macOS rejects the update.

On macOS 26 or newer, try **Open in Marke** in Spotlight and enter a query in the file or folder field. The entity picker requests up to 25 results from the running search service. **Search Marke** opens the full query in the app. Try `valor dist folder rusti` or `videos downloaded yesterday`. Plain Spotlight input uses the system matcher.

Marke also queries Spotlight locally. Ordinary filename queries of three or more characters also run a bounded Spotlight lookup with `/usr/bin/mdfind`. In **Search this Mac**, enter `spotlight:invoice` for Spotlight alone. Results stay within selected, available roots. Marke checks disk identity, exclusions, hidden paths, bundle boundaries and readable parents before showing additional matches. Symlink paths are skipped. On unindexed drives or when Spotlight times out, normal searches still use the live index.


Press ⌘K and enter a query. On a new profile choose **Choose folders…** to start the index. For additional locations go to **Settings → Search → Search this Mac → Add folders…**. The native picker accepts multiple folders. Adding a parent replaces overlapping children. Remove stops searching a folder. Rebuild requests a fresh scan. Turning search off stops the watcher but retains preferences and the local cache.

Try `index_service ext:rs`, `type:image dm:7d`, `size:>10mb`, or `docs/report`. Marke ranks literal hits above similar names and uses the existing optional history setting. Date filters use the Mac's local time. This Mac indexes file names and metadata. File contents are outside the global index.

| Search example | What it finds |
| --- | --- |
| `PDFs from last weekend` | PDFs modified on the previous completed Saturday and Sunday |
| `photos from last week` | Images modified during the previous Monday through Sunday |
| `videos last month size:>10mb` | Videos over 10 MiB modified in the previous calendar month |
| `fuzzy:rprt ext:pdf` | Exact and similar PDF filenames containing the letters in order, including Report.pdf |
| `regex:"^invoice \d+\.pdf$"` | Filenames like Invoice 42.pdf, ignoring case |

Use double quotes to keep a date phrase literal. Date phrases use the current local UTC offset. A daylight saving change can shift a historical midnight boundary. Regex uses Rust regex syntax and bounded compilation. Click **Size** or **Type** in search results to sort within exact and similar sections. Click again to reverse and a third time to return to relevance. Size uses bytes, including previously calculated folder totals. Unknown folder sizes stay last.

Marke watches selected folders recursively via FSEvents before scanning. The watcher groups changes for 300 ms, then a worker updates the index and refreshes open queries. The item count describes the last scan. Result lists include subsequent changes. The app loads its per-user snapshot from ~/Library/Caches/Arke and rescans at launch for changes made while it was closed. During reconciliation, old hits can appear briefly. There is no background service after quitting. Use Rebuild if a folder was inaccessible or changes were missed.

Use local drives for reliable live search. Network servers may not send remote change events. Dot directories and common bundles such as .app and .photoslibrary are skipped beneath chosen roots. The app's exclusions are independent of Spotlight privacy. Removing a location changes the search scope but does not guarantee immediate erasure of old cache files or history.

The macOS test script runs the UI tests serially because they share accessibility state. A fresh test process restores a saved bookmark and lists a temporary folder without reopening the picker. This tests restoration independently of protected-folder consent. The suite also checks a real, temporary two-folder index, live queries, rename and move events, size changes, exclusions, restart, picker behavior, keyboard navigation and settings persistence.

## Shared folders and mounted disks

This Mac includes Shared (/Users/Shared) and the signed-in account’s Public folder. In Settings → Sidebar and Home, use **Pin folder…** to add a particular accessible Public folder or mounted share to Favorites. The two visibility switches control Shared and Public and mounted volumes. A pin grants no additional access. Device and shared folders are not indexed automatically.

Local disks and disk images appear under This Mac. Mounted network shares appear under Network. Finder-hidden volumes are omitted. A volume with its read-only flag set is labeled Read-only. Right-click a supported external disk and choose Eject. Marke uses NSWorkspace and never forces removal. On external removal, panes browsing the device return to the user folder. On rename, a matching volume UUID lets Marke follow the mount and rebase selected search paths. A four-second background check backs up mount notifications.

Access stays with the logged-in user. The browser reports denied listings and checks read-only status before creating items. Cached search hits are checked against listing permission and current file metadata on the search worker. macOS privacy prompts may still be necessary. Changing permissions is outside this prototype. A write-only Drop Box does not permit browsing. Mounts without a stable UUID under /Volumes can be browsed but cannot be automatically trusted for persistent indexing. Reconnect the original volume or remove its search location and select it again. A UUID identifies a filesystem but is not a security credential.

### Local verification

Run `./packaging/macos/test.sh` for the serial smoke suite, including a temporary write-only directory and same-name replacement tests. Separately run the following integration test on macOS to create, attach, verify and eject a disposable 32 MB image.

```sh
cargo test --locked -p arke-app --lib eject_disposable_image -- --ignored --nocapture
```

## Scope

This is a local, unsandboxed development build. macOS privacy prompts can still apply. No automatic grant of protected folder access, login item or Finder takeover is needed. Marke uses GPUI's Metal runtime shaders, Apple text rendering, Foundation locations and the existing Rust directory reader. Open and reveal use /usr/bin/open. The smoke tests cover paths, keyboard history, settings persistence, localized strings and settings search.

This prototype still has upstream desktop integration controls and some Windows-oriented hints and filename checks. Sandbox bookmarks, complete package handling and end-to-end Spotlight validation remain future work.

### Marke Quick Search

Start the packaged app once. Press **Control–Option–Space** in any application to toggle Quick Search. The shortcut uses the native hotkey API and Marke’s existing search index. It does not require Core Spotlight publication or a Team ID. If another app owns the shortcut, use **Marke → Quick Search**.

Enter a name or a query such as `valor dist folder rusti` or `PDFs from last week`. Use ↑ and ↓ to select, Return to open a folder in Marke or a file with its default app, ⌥Return to show the selection in Finder, ⌘Return for the full search, and Escape to dismiss. Closing the last browser window leaves the packaged app running. Use ⌘Q to quit and release the shortcut. Quick Search is disabled for root sessions.

In **Settings → Search → Quick Search**, click **Edit**, press a combination or use the controls to select a letter, number or Space with Control, Option or Command. Shift is optional. Click **Save** to apply. **Use Default** selects ⌃⌥Space. Escape cancels. The shortcut uses physical US key positions. Switching off Quick Search releases the shortcut immediately. Select files, folders or both, and choose whether to include mounted volumes. At least one type stays selected. These filters apply to the panel, while ⌘Return opens the full search. The panel depends on Search this Mac and its indexed folders.

Run `bash packaging/macos/test-quick-search.sh` in a graphical Mac session to check app-local hotkey event handling, focus and re-registration without sending keyboard input to any other process.

### Background login

Turn on **Settings → General → Startup and background → Start Marke at login**. If macOS requests approval, review Marke in System Settings → General → Login Items. The switch reads the system registration, independent of imported search preferences. Leave **Search this Mac** and **Quick Search** enabled for the global shortcut.

The signed helper in Contents/Library/LoginItems starts the enclosing app with `--background` through LaunchServices. It skips launch when Marke is already running. Disabling the option removes the registration for future logins. ⌘Q still quits the current session.

### Reveal downloads in Marke

**Settings → General → Reveal files from other apps in Marke** uses the per-user NSFileViewer preference. Apps that use the workspace reveal API can select a file in Marke even when it is outside the search index. A reveal never launches the selected file. Apps that explicitly call Finder may ignore this preference. Restart a browser that cached its previous viewer. Turn this off before removing Marke. Avoid registering another app with the same bundle identifier.

## Option-Tab window switcher

Open **Settings → General → Window Switcher → Configure…** or use **Marke → Window Switcher…** in the macOS menu bar. It starts off. Choose a mode, save, choose Open Accessibility, and allow Marke in **System Settings → Privacy & Security → Accessibility**. Save the mode again or restart Marke after granting access. The choice persists while the shortcut runs only when Marke is open as a regular user. Command-Tab remains available.

- **Active windows only** lists open windows across apps, including covered windows, Stage Manager groups and windows on other Spaces when exposed by Accessibility. It excludes minimized windows and hidden apps.
- **Active + background windows** adds minimized windows and hidden apps. Selecting a minimized or hidden window restores it.

Tap **Option-Tab** to switch, or keep Option down to see the grid. Tab moves forward, Shift-Tab goes back, arrow keys navigate and typing filters by app or window title. Use 1–9 before filtering to jump. Click, press Return or release Option to select. Escape cancels. The grid orders visible windows front to back and places background windows last.

Optional previews periodically refresh ScreenCaptureKit snapshots for matching windows while the panel is open. Keep **Show window previews** checked and allow Screen Recording if prompted. Without that access, app icons and titles still work. Images are held in memory for the current switch only. The switcher matches Accessibility windows with the desktop by app and frame. Apps with custom window roles, duplicate frames or inaccessible windows may be missing or ambiguous.

Run `bash packaging/macos/test-window-switcher.sh` in a graphical session. It tests filtering, keyboard handling and overlapping windows locally without installing a global keyboard tap. To check cross-app behavior manually, open two windows of one app, cover one, minimize another window and hide a different app. Verify both covered and covering windows appear in active mode, then select the minimized and hidden windows in the wider mode.


## Installing from the disk image

Open the DMG and drag Marke into Applications. Launch that copy when setting up permissions. The window switcher requests Accessibility from the running bundle and selects it in Finder for manual addition if needed. No separate service is required. Full Disk Access is a separate optional grant for protected folders. The local signing certificate is intended for this Mac. Distribution to other Macs requires separate signing and notarization.
