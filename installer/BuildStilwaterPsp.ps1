# setup189: builds "Stilwater PSP Setup.exe". usage: BuildStilwaterPsp.ps1 -Pack <psp-pack.exe> -Eboot <EBOOT.PBP> -Notices <txt> -Out <exe> -Stage <new folder>
param([Parameter(Mandatory)][string]$Pack, [Parameter(Mandatory)][string]$Eboot, [Parameter(Mandatory)][string]$Notices, [Parameter(Mandatory)][string]$Out, [Parameter(Mandatory)][string]$Stage)
$ErrorActionPreference = 'Stop'
$repo = Split-Path $PSScriptRoot -Parent; $src = Join-Path $PSScriptRoot 'stilwater-psp'
if (Test-Path $Stage) { throw "$Stage exists: give a new folder" }
New-Item -ItemType Directory -Force "$Stage\payload" | Out-Null
Copy-Item -LiteralPath $Pack "$Stage\payload\psp-pack.exe"; Copy-Item -LiteralPath $Eboot "$Stage\payload\EBOOT.PBP"
Copy-Item -LiteralPath (Join-Path (Split-Path $repo -Parent) 'stilwater-psp\tools\psp-pack\ffmpeg\stilwater-ffmpeg.dll') "$Stage\payload"
$vs = & "${env:ProgramFiles(x86)}\Microsoft Visual Studio\Installer\vswhere.exe" -products * -latest -property installationPath
$crt = Get-ChildItem "$vs\VC\Redist\MSVC\*\x64\Microsoft.VC143.CRT\vcruntime140.dll" | Sort-Object FullName | Select-Object -Last 1
if (-not $crt) { throw 'vcruntime140.dll not found' }
Copy-Item -LiteralPath $crt.FullName "$Stage\payload"
Copy-Item -LiteralPath (Join-Path $src 'Read me.txt') "$Stage\payload"; Copy-Item -LiteralPath $Notices "$Stage\payload\Third-party notices.txt"
$bad = '(?i)Users[\\/]+' + [regex]::Escape($env:USERNAME)
Get-ChildItem "$Stage\payload" | ForEach-Object { if ([Text.Encoding]::GetEncoding(28591).GetString([IO.File]::ReadAllBytes($_.FullName)) -match $bad) { throw "$($_.Name) contains your Windows user name (run scrub.py first)" } }
# the disc reader is the PC setup's own (one copy of that code)
$pc = [IO.File]::ReadAllText((Join-Path $PSScriptRoot 'stilwater\StilwaterSetup.cs')); $a = $pc.IndexOf('sealed class Disc : IDisposable'); $b = $pc.IndexOf('static class Sr2 {')
if ($a -lt 0 -or $b -lt $a) { throw 'class Disc not found in StilwaterSetup.cs' }
$code = [IO.File]::ReadAllText((Join-Path $src 'StilwaterPspSetup.cs')).Replace('/// DISC ///', $pc.Substring($a, $b - $a))
[IO.File]::WriteAllText("$Stage\Setup.cs", $code, (New-Object Text.UTF8Encoding $true))
Compress-Archive -Path "$Stage\payload\*" -DestinationPath "$Stage\payload.zip"
& "$env:WINDIR\Microsoft.NET\Framework64\v4.0.30319\csc.exe" /nologo /target:winexe /platform:x64 /optimize+ /reference:System.Windows.Forms.dll /reference:System.Drawing.dll /reference:System.IO.Compression.dll /reference:System.IO.Compression.FileSystem.dll "/resource:$Stage\payload.zip,payload.zip" "/out:$Out" "$Stage\Setup.cs"
if ($LASTEXITCODE) { throw 'Setup build failed' }
Get-FileHash $Out | Format-List Hash, Path; (Get-Item $Out).Length
