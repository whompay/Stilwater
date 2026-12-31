<p align="center">
  <img src=".github/images/banner.jpg" alt="Stilwater. Saints Row, on a new engine." width="100%">
</p>

<p align="center">
  <img src="https://img.shields.io/github/v/release/whompay/Stilwater?style=for-the-badge&label=version&color=8b3fe0" alt="Newest version">
  <img src="https://img.shields.io/github/release-date/whompay/Stilwater?style=for-the-badge&label=last%20update&color=8b3fe0" alt="Date of the last update">
  <img src="https://img.shields.io/badge/Windows-10%20%7C%2011-2a0f55?style=for-the-badge" alt="Windows 10 and 11">
  <img src="https://img.shields.io/badge/made%20with-Rust-2a0f55?style=for-the-badge" alt="Made with Rust">
  <img src="https://img.shields.io/badge/mods-supported-ffb93d?style=for-the-badge" alt="Mods supported">
</p>

<h3 align="center">Play <b>Saints Row</b> (2006) and parts of <b>Saints Row 2</b> on PC,<br>on an engine written from scratch, with your own game files.</h3>

<p align="center">
  <a href="../../releases/latest"><b>Download</b></a> &nbsp;·&nbsp;
  <a href="#features"><b>Features</b></a> &nbsp;·&nbsp;
  <a href="#install"><b>Install</b></a> &nbsp;·&nbsp;
  <a href="MODDING.md"><b>Make a mod</b></a> &nbsp;·&nbsp;
  <a href="BUILDING.md"><b>Build it yourself</b></a> &nbsp;·&nbsp;
  <a href="#ports"><b>Ports</b></a> &nbsp;·&nbsp;
  <a href="../../issues"><b>Report a bug</b></a>
</p>

<table>
  <tr>
    <td width="50%"><img src=".github/images/sr1-mission.jpg" alt="The player outside the church, next to a purple mission marker"><br><sub><b>Saints Row</b>: starting a story mission at the church</sub></td>
    <td width="50%"><img src=".github/images/sr1-chase.jpg" alt="Ramming a car on a downtown street"><br><sub><b>Saints Row</b>: running a target off the road</sub></td>
  </tr>
  <tr>
    <td><img src=".github/images/sr2-radio.jpg" alt="Driving a pickup with the station name on screen"><br><sub><b>Saints Row 2</b>: driving with the car radio on</sub></td>
    <td><img src=".github/images/graphics-menu.jpg" alt="Graphics menu in front of the church at dusk"><br><sub>Graphics options you can change while you play</sub></td>
  </tr>
  <tr>
    <td><img src=".github/images/basketball.jpg" alt="Three on three basketball"><br><sub><b>Included mod</b>: streetball, one on one or three on three</sub></td>
    <td><img src=".github/images/bowling.jpg" alt="The Gutter Ball Lanes bowling alley"><br><sub><b>Included mod</b>: a bowling alley you can walk into</sub></td>
  </tr>
</table>

> [!WARNING]
> **This is version 0.1.** Expect bugs and missing pieces, especially in Saints Row 2. Known problems are listed with each release.

## Features

| | Saints Row | Saints Row 2 |
|---|:---:|:---:|
| Open city on foot and by car | ✅ | ✅ |
| Character creator | ✅ | ✅ |
| Story missions | ✅ some scenes incomplete | 🚧 first part |
| Shops, police and gangs | ✅ | 🚧 |
| Music player and your own playlist | ✅ | ✅ |
| Car radio | ✅ | ✅ |
| Trainer (F10) | ✅ | ✅ no respect or car repair |
| Mods | ✅ | not yet |

Both games can be played with a keyboard and mouse or with an Xbox or PlayStation controller. The button pictures on screen match what you use.

### Built-in trainer

Press **F10** for god mode, infinite ammo, money and sprint, never wanted, all weapons, car spawning, time of day and teleport to your waypoint. Everything starts off. Money, respect and weapons you get from it are saved, so use a separate save if you want to keep your progress clean.

## Install

**You need**
- Windows 10 or 11, 64-bit, and about 6 GB of free space
- your own **Saints Row** Xbox 360 disc image, World version (En, Fr, De, Es, It)
- your own **Saints Row 2** for PC

**Then**
1. Download `Stilwater Setup.exe` from the [latest release](../../releases/latest).
2. Choose your disc image and your Saints Row 2 folder. Setup finds the Steam version by itself.
3. Press **Install**, then play.

Windows may show an "unknown publisher" warning, because the installer is not signed.

> [!IMPORTANT]
> Stilwater contains no game files. You need your own copies of both games, and I can't tell you where to download them.

### Updates

You only install once. Stilwater looks for new versions after you start the game, and offers the newest one the next time you play. It goes straight there from any older version, and your saves, settings, mods and game files are kept. What is new in each version is on the [Releases](../../releases) page.

### Rather not run an installer?

All the source code is here. [Build it yourself](BUILDING.md) with a few commands.

## Mods

Put a mod folder in `Engine\mods` and turn it on under **MODS** in the main menu. New missions, scripts, textures, props and buildings all work in Saints Row 1, and you don't have to build anything. The [modding guide](MODDING.md) starts with a first mod in five minutes, and two example mods are included.

## Ports

Stilwater on other systems. Like the PC version, a port needs your own game files.

| System | Status | What it can do | By | Link |
|---|---|---|---|---|
| **Sony PSP** | 🚧 in development | Saints Row 1: open city, driving, shooting, cutscenes and the first story missions | [whompay](https://github.com/whompay) | [StilwaterPSP](https://github.com/whompay/StilwaterPSP) |
| *Your console here* | 💡 wanted | | *you?* | [tell me about it](../../issues/new?title=Port%3A%20) |

**Want to bring Stilwater to another console?** [Open an issue](../../issues/new?title=Port%3A%20) with the system you have in mind and what you have made before. The [source code](BUILDING.md) is all here, and the PSP port is a good example to start from. Working ports get a row and a link here.

## Help out

Pull requests are welcome, for the engine and for the [PSP port](https://github.com/whompay/StilwaterPSP). [BUILDING.md](BUILDING.md) shows how to build it and what is where.

## Found a bug?

[Open an issue](../../issues/new) and say which game you were playing, where you were and what happened. Attach `Engine\stilwater.log` if you can. It may contain folder names from your PC, so look through it first.

## License

Copyright 2026 whompay. Stilwater is released under the [Apache License 2.0](LICENSE).

The license does not cover content from the Saints Row games, including what the screenshots show, or the [third-party software](THIRD-PARTY-NOTICES.txt), which keeps its own licenses. FFmpeg, for example, is under the LGPL.

## Legal

Stilwater is a fan project. It is not affiliated with or endorsed by Volition, THQ Nordic, Deep Silver, Plaion or Microsoft. Saints Row is a trademark of its owner, and the screenshots show content that belongs to its owners. The software Stilwater is built with is listed in [THIRD-PARTY-NOTICES.txt](THIRD-PARTY-NOTICES.txt).
