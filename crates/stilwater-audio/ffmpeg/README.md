# FFmpeg for Stilwater

`stilwater-ffmpeg.dll` holds the FFmpeg 4.4 decoders the engine uses (sound: `xma2`, `wmav2`; menu movies: `binkvideo`). FFmpeg is free software under the
GNU LGPL, version 2.1 or later (no GPL parts are built). The DLL lies beside `stilwater.exe` and you may replace it with your own build.

Source: https://github.com/wmarti/FFmpeg, commit 0604b464c7cb4ebc94940cf1f324a3b26b87717c, unchanged. Only the list of decoders
(`dll/overlay`) is ours.

Build it yourself (CMake, Ninja, Visual Studio 2022 C++ build tools):

    dll\build.bat <FFmpeg source folder> <new build folder>

Your DLL must export the functions in `dll/stilwater-ffmpeg.def` and keep the struct layout of FFmpeg 4.4.
