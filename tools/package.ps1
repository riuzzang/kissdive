# Builds the release and packs what a user needs into dist\KissDive-<version>-windows-x64.zip:
# the program, the Visual C++ runtime DLLs it needs, the READMEs and the licence.
# Run from the project folder:  powershell -ExecutionPolicy Bypass -File tools\package.ps1
$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent $PSScriptRoot
Set-Location $root

cargo build --release
if ($LASTEXITCODE -ne 0) { throw 'build failed' }

$meta = cargo metadata --format-version 1 --no-deps | ConvertFrom-Json
$version = ($meta.packages | Where-Object { $_.name -eq 'kissdive' }).version
$exe = Join-Path $meta.target_directory 'release\kissdive.exe'

# The runtime DLLs ship with Visual Studio for exactly this: putting them next to the program.
$crt = Get-ChildItem "${env:ProgramFiles(x86)}\Microsoft Visual Studio\2022\*\VC\Redist\MSVC\*\x64\Microsoft.VC143.CRT" -Directory |
    Sort-Object FullName | Select-Object -Last 1
if (-not $crt) { throw 'Visual C++ runtime DLLs not found (VC\Redist\MSVC\...\x64\Microsoft.VC143.CRT)' }

$name = "KissDive-$version-windows-x64"
# Put together in a fresh temporary folder, so that a copy someone is running out of dist\ is never in the way.
$work = Join-Path ([IO.Path]::GetTempPath()) ("kissdive-package-" + [Guid]::NewGuid().ToString('N'))
$stage = Join-Path $work $name
New-Item -ItemType Directory -Force $stage | Out-Null
New-Item -ItemType Directory -Force (Join-Path $root 'dist') | Out-Null

Copy-Item $exe (Join-Path $stage 'KissDive.exe')
foreach ($dll in 'msvcp140.dll', 'vcruntime140.dll', 'vcruntime140_1.dll') {
    Copy-Item (Join-Path $crt.FullName $dll) $stage
}
Copy-Item README.md, README.ko.md, LICENSE $stage

$zip = Join-Path $root "dist\$name.zip"
if (Test-Path $zip) { Remove-Item $zip -Force }
# Windows' own tar (not one from Git or MSYS) writes a zip with forward slashes, which every unzip tool reads; Compress-Archive on
# Windows PowerShell 5 writes backslashes.
& "$env:SystemRoot\System32\tar.exe" -a -c -f $zip -C $work $name
if ($LASTEXITCODE -ne 0) { throw 'zip failed' }
Remove-Item $work -Recurse -Force
"{0}  ({1:N1} MB)" -f $zip, ((Get-Item $zip).Length / 1MB)
