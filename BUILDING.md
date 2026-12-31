# Build Stilwater yourself

No Setup needed. You need your own Saints Row disc image and, for Saints Row 2, your own PC copy.

## You need

- Windows 10 or 11, 64-bit, and about 20 GB of free space
- [Git](https://git-scm.com/download/win)
- [Rust](https://rustup.rs) 1.98 or newer
- [Visual Studio Build Tools 2022](https://visualstudio.microsoft.com/downloads/) with **Desktop development with C++**

## Saints Row and Saints Row 2 on PC

Run these in PowerShell, one after the other. Put your own disc image's path in the third one.

```powershell
git clone https://github.com/whompay/Stilwater.git stilwater
cd stilwater
cargo run --release -p srtool -- iso "C:\path\to\Saints Row.iso" extracted
cargo run --release -p stilwater
```

The third command copies the game's data (about 5 GB) from your disc image into `extracted`. The last one builds and starts the game. The first build takes several minutes.

Saints Row 2 is found by itself if you have it on Steam. If it is somewhere else, set its folder before you start the game:

```powershell
$env:SR2_DIR = "D:\Games\Saints Row 2"
```

If your game data is somewhere else, use `--packfiles`:

```powershell
cargo run --release -p stilwater -- --packfiles "D:\my\packfiles"
```

Mods go in a `mods` folder beside `target\release\stilwater.exe`. The ones in this repository's `mods` folder are examples you can copy there. The bowling mod is too big for the repository and only comes with Setup.

## Update

Get the newest source and build again. Only what changed is rebuilt, and your game data stays where it is.

```powershell
git pull
cargo run --release -p stilwater
```

## Tests

```powershell
$env:SR1_PACKFILES = "$PWD\extracted\packfiles"
cargo test --release -p stilwater --bin stilwater
```

Many tests read your own game files.

## FFmpeg

`crates/stilwater-audio/ffmpeg` holds a small ready-made FFmpeg DLL (LGPL). You may replace it; [its README](crates/stilwater-audio/ffmpeg/README.md) says how to build it from source.

## What is where

| Folder | What it does |
|---|---|
| `crates/stilwater` | the game: missions, menus, player, both games' rules |
| `crates/sr-*` | readers for the games' file formats, plus physics, drawing and AI |
| `crates/stilwater-audio`, `-move`, `-traffic2` | sound, player movement, traffic |
| `tools/srtool` | looks inside the game's archives, and reads disc images |
| `installer` | source of the PC and PSP Setup programs |

The PSP version is in [StilwaterPSP](https://github.com/whompay/StilwaterPSP).

## Pull requests

Small, focused ones are easiest to review. Say what you changed, which game you tested and what you saw. Please never add anything copied from the games: no artwork, sound, video, text dumps or game code.
