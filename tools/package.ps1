# Builds the release and packs what a user needs into dist\KissDive-<version>-windows-x64.zip:
# the program, the READMEs and the licence. The program is linked with the C runtime inside it
# (see .cargo/config.toml), so it needs no Visual C++ runtime DLLs beside it.
# Run from the project folder:  powershell -ExecutionPolicy Bypass -File tools\package.ps1
$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent $PSScriptRoot
Set-Location $root

cargo build --release
if ($LASTEXITCODE -ne 0) { throw 'build failed' }

$meta = cargo metadata --format-version 1 --no-deps | ConvertFrom-Json
$version = ($meta.packages | Where-Object { $_.name -eq 'kissdive' }).version
$exe = Join-Path $meta.target_directory 'release\kissdive.exe'

$name = "KissDive-$version-windows-x64"
# Put together in a fresh temporary folder, so that a copy someone is running out of dist\ is never in the way.
$work = Join-Path ([IO.Path]::GetTempPath()) ("kissdive-package-" + [Guid]::NewGuid().ToString('N'))
$stage = Join-Path $work $name
New-Item -ItemType Directory -Force $stage | Out-Null
New-Item -ItemType Directory -Force (Join-Path $root 'dist') | Out-Null

Copy-Item $exe (Join-Path $stage 'KissDive.exe')
Copy-Item README.md, README.ko.md, LICENSE $stage

$zip = Join-Path $root "dist\$name.zip"
if (Test-Path $zip) { Remove-Item $zip -Force }
# Windows' own tar (not one from Git or MSYS) writes a zip with forward slashes, which every unzip tool reads; Compress-Archive on
# Windows PowerShell 5 writes backslashes.
& "$env:SystemRoot\System32\tar.exe" -a -c -f $zip -C $work $name
if ($LASTEXITCODE -ne 0) { throw 'zip failed' }
Remove-Item $work -Recurse -Force
"{0}  ({1:N1} MB)" -f $zip, ((Get-Item $zip).Length / 1MB)
