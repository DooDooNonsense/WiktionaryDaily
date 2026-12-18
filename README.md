# Wiktionary Daily (desktop widget)

A small frameless widget for macOS and Windows that shows a random English
Wiktionary word and all of its English definitions. Built with Tauri 2.

- A new word every two minutes (changeable), with a line-by-line glide-in.
- Sits behind other windows (or on top, if you choose), no taskbar or Dock entry.
- Drag it by the card background; it remembers its position.
- Hover the top or bottom edge of the definitions to scroll.

## Menus

macOS has a full menu bar; Windows has no menu bar (the window has no title bar),
so the same menus live on the tray icon. On macOS the menu-bar icon holds a short
list (New Word, See Word, Hide Widget, Launch at Login, Quit).

- **Wiktionary Daily:** About, Launch at Login, Hide, Quit
- **Word:** New / Previous / Next Word, See Word on Wiktionary, Pause, Change Word
  Every (30 sec to 1 hour, or Never), Recent Words, Save Word, Saved Words,
  Clear Saved Words, Copy Saved Words
- **Copy:** Copy Word, Copy Word and Definitions, Copy Wiktionary Link
- **View:** Size (Small / Medium / Large), Keep on Top, Lock Position, Reset Position
- **Window:** Hide / Show Widget
- **Help:** Report a Problem, Wiktionary, Word of the Day, License

History (last 50 words), saved words and settings are stored on this computer only.
Saved words are snapshots, so they show the text you saw, even offline.

## Build

You need Node 18+ and Rust (https://rustup.rs). On Windows also install the
"Desktop development with C++" build tools; WebView2 ships with Windows 11.

    npm install
    npm run dev        # try it
    npm run build      # installers land in src-tauri/target/release/bundle/

Or push this folder to GitHub and run the "Build desktop widget" workflow
(Actions tab): it builds a macOS .dmg and a Windows installer as downloads.

## Where things live

- `src/index.html`: the card, word lookup, history, saved words, settings
- `src-tauri/src/lib.rs`: the menus, tray icon and window controls
- `src-tauri/tauri.conf.json`: window setup (size, transparency, stays behind)

The page and the menus talk through one command (`sync_state`) and one event
(`menu`); see the comment at the top of `lib.rs`.

## Notes

- Unsigned builds: macOS shows an "unidentified developer" warning (right-click
  the app, Open; if it says "damaged", run `xattr -cr "/Applications/Wiktionary Daily.app"`);
  Windows SmartScreen shows "More info, Run anyway".
- Text from Wiktionary, CC BY-SA 4.0 (credited on the card).
