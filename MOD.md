# WinRust-Mod

Fork of [WinRust](https://github.com/The-Rustceeans/WinRust) for general
Windows laptops and PCs: lighter idle CPU/battery use, the same aesthetic
shell, and a live wallpaper that pauses instead of draining the battery.
Defaults adapt to the machine — charger, Battery Saver, lock state — they
are not tuned for one laptop. A ThinkPad T490 is the reference test
machine, nothing more.

`main` mirrors upstream. `mod` is the release branch: upstream fixes
cherry-picked from pull requests the maintainer closed without merging
(original authors kept), plus Mod changes:

- Bloatware clean-up (`debloat apps`): a curated list (trial antivirus,
  OneDrive, promoted games/apps, Lenovo Now/Welcome) shown only when
  actually installed, ticked by hand, confirmed by exact name, removed
  through the official uninstaller and journaled to
  `%ProgramData%\winrust-debloat\removed-apps.txt` for later reinstall.
  Lenovo Vantage, Edge/WebView2, drivers and runtimes are never offered.
- Dangerous-bug fixes first: cross-volume move, hosts debloat,
  `update all` purge/debloat, End process, watchdog.
- Network auto-update off, mod store off, screenshot upload removed,
  purge out of the payload. Dead UI for all of those is hidden too.
- Idle timers slowed down; live wallpaper pauses on lock, Battery
  Saver, a covered desktop, and when another wallpaper engine
  (Wallpaper Engine, Lively) is rendering; battery height/fps caps
  are settable in Settings.
- Power profile in Settings → Power: Auto / Hemat / Seimbang / Estetik.
  Auto follows the charger — plugged in (or a desktop with no battery)
  is Estetik, on battery Seimbang, Battery Saver or a low battery Hemat.
  Hemat trims widget reads, glass blur, island stats, hover previews and
  folder-size auto-calculation at read time; it never rewrites your
  settings, so switching back restores everything.
- Native desktop toggle (Settings → Personalization) for Wallpaper
  Engine users; applies at the next sign-in.
- A refused IFEO registry write (tamper protection, antivirus) now
  degrades that one redirect with a readable warning instead of failing
  the whole install.
- After sleep, the bar, island, desktop and live wallpaper repaint and
  re-fit themselves.
- Dynamic Island (Bar settings → Dynamic Island): music and
  notifications first, then volume, brightness, charger, low battery,
  Wi-Fi, Caps Lock and the timer, all from signals the bar already
  has. The morph is one spring family with a two-way content fade, so
  interrupting it bends instead of jumping. Master switch, per-function
  switches and a no-animation option are in the same settings page;
  off stops the island's timer and media watching too.
- Lord look preset (Bar settings → Saved looks): one click for a compact
  clear-glass dock at the bottom (38 px, 28 px icons) with CPU/RAM/network
  pills in the same glass; a second click puts your old look back exactly.
  The preset never re-bakes its glass on a timer, so a page scrolling under
  the dock does not pay a screen capture. The power profile still gates the
  costly parts — Seimbang reads widgets at most every five seconds, Hemat
  draws solid and lets the widgets sleep.

Discord and other Electron/.NET apps keep running as usual; only the
shell is replaced. Upstream license (MIT OR Apache-2.0) is unchanged.

Download: upstream official builds live at
https://github.com/The-Rustceeans/WinRust/releases/latest — this fork's
own releases will appear at
https://github.com/KiZakiXD/WinRust-Mod/releases once a build is
verified on a real machine. There is no Mod installer yet.

**Maintained by @kizakixd**

[GitHub](https://github.com/KiZakiXD) · [Instagram](https://instagram.com/iamkizakixd) · [Telegram](https://t.me/kizakixd)
