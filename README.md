<div align="center">

<img src="docs/images/hero-en.png" alt="MonitorX: the Mac panel and the Claude panel" width="760">

# MonitorX

**How your Mac is doing and how much Claude Code you use, in the menu bar.**

[**Download for macOS**](https://github.com/aiuoki/MonitorX/releases/latest) · [Español](README.es.md)

macOS 14 or later · Apple silicon · English and Spanish

</div>

## What it shows

**Your Mac**
- Memory, CPU by core, GPU, disk, network and power, with temperatures.
- Battery health and cycles, the battery of Bluetooth devices, other disks, and data used today and this month.
- The apps that use the most, and a history of 90 days by the minute.
- The peaks of any day, hour by hour, with the apps behind them.

**Claude Code**
- How much of your 5-hour and weekly limits is used, and when they reset.
- What your usage would cost at API prices: by day, project, model, kind of work and conversation.

**The way you like it**
- One figure or several in the menu bar, four ring styles, or no icon at all.
- Four colors, and the cards you want in the order you want, with a live preview.
- Only interested in one half? Turn the other off.

<div align="center"><img src="docs/images/customize-en.png" alt="Customizing the panel and the menu bar" width="760"></div>

## Install

1. Download `MonitorX-en.dmg` from the [latest release](https://github.com/aiuoki/MonitorX/releases/latest) and open it.
2. Drag MonitorX to Applications and open it from there.
3. macOS blocks it the first time, because the app is not notarized by Apple. Go to **System Settings → Privacy & Security** and click **Open Anyway**.

There is nothing else to install. The exact Claude percentages need [Claude Code](https://code.claude.com/docs) for the terminal, signed in; without it, MonitorX shows an estimate marked with ≈.

New versions appear in **Settings**, and you install them with a click.

## Privacy

Your data stays on your Mac. There are no accounts and no analytics, and the pages only answer to your own computer. If several people share the Mac and are logged in at the same time, be aware that their accounts can also reach those pages. MonitorX goes online for three things:

| | When |
|---|---|
| Your public IP address, from `api.ipify.org` | while the network card is on screen |
| New versions, from GitHub | when the app opens, and once a day |
| Your plan limits, asked by your own Claude Code | while you look at them, or if the menu bar shows them |

## Light on your Mac

Measured on an M3 Pro: about 24 MB of memory and 0.2 % of one core at rest, and around 3 % of one core with the panel open. The agent is written in Rust and the app in Swift.

## Build it yourself

You need Rust and Xcode.

```sh
./scripts/build-app.sh    # dist/MonitorX.app
cargo test
```

The API, the data folders and how releases work are in [docs/development.md](docs/development.md).

## Credits

Made by [Daniel Ceban](https://github.com/aiuoki). Mac metrics by [macmon](https://github.com/vladkens/macmon). Released under the [MIT license](LICENSE); licenses of the libraries it includes: [THIRD-PARTY.txt](THIRD-PARTY.txt).

MonitorX is an independent project, not affiliated with Anthropic or Apple. Claude is a trademark of Anthropic.
