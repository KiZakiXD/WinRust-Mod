# WinRust-Mod

Fork of [WinRust](https://github.com/The-Rustceeans/WinRust) tuned for a
ThinkPad T490s: lighter idle CPU/battery use, the same aesthetic shell,
and a live wallpaper that pauses instead of draining the battery.

`main` mirrors upstream. `mod` is the release branch: upstream fixes
cherry-picked from pull requests the maintainer closed without merging
(original authors kept), plus Mod changes:

- Dangerous-bug fixes first: cross-volume move, hosts debloat,
  `update all` purge/debloat, End process, watchdog.
- Network auto-update off, mod store off, screenshot upload off,
  purge out of the payload.
- Idle timers slowed down; live wallpaper pauses on lock, Battery
  Saver, and a covered desktop, with a speed cap on battery.

Discord and other Electron/.NET apps keep running as usual; only the
shell is replaced. Upstream license (MIT OR Apache-2.0) is unchanged.

**Maintained by @kizakixd**

[GitHub](https://github.com/KiZakiXD) · [Instagram](https://instagram.com/iamkizakixd) · [Telegram](https://t.me/kizakixd)
