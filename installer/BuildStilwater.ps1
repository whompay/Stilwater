# inst53: builds installer\package\Stilwater Setup.exe (Stilwater engine setup). The old recomp setup (Build.ps1) is untouched.
# Usage: powershell -ExecutionPolicy Bypass -File installer\BuildStilwater.ps1 [-Engine <path to stilwater.exe>]
param([string]$Engine = '', [string]$Out = '', [string]$Stage = '', [string]$Dxc = '', [string]$Mods = '', [string]$Notices = '', [string]$Version = '0.1', [string]$Update = '') # polish65: -Dxc = folder with dxcompiler.dll + dxil.dll (default: the engine's folder) # feedback55: -Out / -Stage = test builds that leave package\ and stilwater\payload alone
$ErrorActionPreference = 'Stop'
# update191: -Version goes into the launcher (the updater compares it) and Setup; -Update = where to write Stilwater-Update.zip
if ($Version -notmatch '^\d+\.\d+(\.\d+)?$') { throw "version must look like 0.2 or 0.1.3: $Version" }
$full = [version]$Version; $full = '{0}.{1}.{2}.0' -f $full.Major, $full.Minor, [Math]::Max(0, $full.Build)
function Set-SourceVersion($name) {
  $t = [IO.File]::ReadAllText((Join-Path $src $name)); if (-not $t.Contains('AssemblyVersion("0.1.0.0")')) { throw "no version line in $name" }
  $o = Join-Path $versioned $name; [IO.File]::WriteAllText($o, $t.Replace('AssemblyVersion("0.1.0.0")', "AssemblyVersion(`"$full`")").Replace('"Stilwater 0.1 Setup"', "`"Stilwater $Version Setup`""), (New-Object Text.UTF8Encoding $true)); $o
}
$installerRoot = $PSScriptRoot
$repoRoot = Split-Path $installerRoot -Parent
if (-not $Engine) { $Engine = Join-Path $repoRoot 'target\release\stilwater.exe' }
if (-not (Test-Path $Engine)) { throw "engine not found: $Engine (build MAIN first)" }
$csc = "$env:WINDIR/Microsoft.NET/Framework64/v4.0.30319/csc.exe"
$src = Join-Path $installerRoot 'stilwater'
$stage = if ($Stage) { $Stage } else { Join-Path $src 'payload' }
if (-not $Out) { $Out = Join-Path $installerRoot 'package\Stilwater Setup.exe' }
if (Test-Path $stage) { Remove-Item -Recurse -Force $stage }
$versioned = Join-Path ([IO.Path]::GetTempPath()) ("stilwater-src-" + [guid]::NewGuid().ToString("N")); New-Item -ItemType Directory $versioned | Out-Null
New-Item -ItemType Directory -Force "$stage/Engine", (Split-Path $Out -Parent) | Out-Null
& $csc /nologo /target:winexe /optimize+ /reference:System.Windows.Forms.dll /reference:System.Drawing.dll /reference:System.Web.Extensions.dll /reference:System.IO.Compression.dll /reference:System.IO.Compression.FileSystem.dll "/out:$stage\Stilwater.exe" (Set-SourceVersion 'StilwaterLauncher.cs') "$src\StilwaterUpdate.cs"
if ($LASTEXITCODE) { throw 'Launcher build failed' }
Copy-Item -LiteralPath $Engine -Destination "$stage/Engine/stilwater.exe" -Force
# polish65 DXC65: ship the DXC shader compiler next to the engine (wgpu DX12 then uses DXC: pipelines ~7.2 s -> ~1.9 s at boot,
# coord62b BOOT62). Taken from the engine's folder (MAIN copies them to target\release), else -Dxc <folder>.
$dxcDir = if ($Dxc) { $Dxc } else { Split-Path $Engine -Parent }
foreach ($d in 'dxcompiler.dll', 'dxil.dll') {
  $f = Join-Path $dxcDir $d
  if (-not (Test-Path $f)) { throw "$d not found in $dxcDir (needed for fast shader compiles; pass -Dxc <folder>)" }
  Copy-Item -LiteralPath $f -Destination "$stage/Engine/$d" -Force
}
# ffmpeg182: FFmpeg (LGPL) is its own replaceable DLL beside the engine; the exe does not start without it
Copy-Item -LiteralPath (Join-Path $repoRoot 'crates\stilwater-audio\ffmpeg\stilwater-ffmpeg.dll') -Destination "$stage/Engine/stilwater-ffmpeg.dll" -Force
# release182: vcruntime140.dll is not part of a fresh Windows; Microsoft allows shipping it beside the program
$vs = & "${env:ProgramFiles(x86)}\Microsoft Visual Studio\Installer\vswhere.exe" -products * -latest -property installationPath
$crt = Get-ChildItem "$vs\VC\Redist\MSVC\*\x64\Microsoft.VC143.CRT\vcruntime140.dll" | Sort-Object FullName | Select-Object -Last 1
if (-not $crt) { throw 'vcruntime140.dll not found in the Visual Studio redist folder' }
Copy-Item -LiteralPath $crt.FullName -Destination "$stage/Engine/vcruntime140.dll" -Force
Copy-Item "$src/Player-Readme.txt" "$stage/Read me.txt" -Force
# release182: mods + modding guide + third-party notices ship too; -Notices = file made by notices.py, -Mods = folder with the mods
if ($Mods) { Copy-Item -LiteralPath $Mods -Destination "$stage/Engine/mods" -Recurse -Force; Copy-Item (Join-Path $repoRoot 'MODDING.md') "$stage/Modding guide.txt" -Force }
if ($Notices) { Copy-Item -LiteralPath $Notices -Destination "$stage/Third-party notices.txt" -Force } else { Write-Warning 'no -Notices file: do not publish this package' }
# release182: a public exe must not carry the builder's user folder (scrub.py removes it from the build paths)
if ([Text.Encoding]::GetEncoding(28591).GetString([IO.File]::ReadAllBytes("$stage/Engine/stilwater.exe")) -match ('(?i)Users[\\/]+' + [regex]::Escape($env:USERNAME))) { Write-Warning 'the engine contains your Windows user name (run scrub.py first): do not publish this package' }
$zip = if ($Stage) { Join-Path (Split-Path $Stage -Parent) 'payload.zip' } else { Join-Path $src 'payload.zip' }
Compress-Archive -Path "$stage/*" -DestinationPath $zip -Force
if ($Update) { Copy-Item -LiteralPath $zip -Destination $Update -Force }
& $csc /nologo /target:winexe /optimize+ /reference:System.Windows.Forms.dll /reference:System.Drawing.dll /reference:System.IO.Compression.dll /reference:System.IO.Compression.FileSystem.dll "/resource:$zip,payload.zip" "/out:$Out" (Set-SourceVersion 'StilwaterSetup.cs')
if ($LASTEXITCODE) { throw 'Setup build failed' }
Remove-Item -Recurse -Force $versioned
Get-Item $Engine | Select-Object FullName, Length, LastWriteTime
Get-FileHash $Out
(Get-Item $Out).Length
