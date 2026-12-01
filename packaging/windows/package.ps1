# Package a Windows build: portable zip + Inno Setup installer.
# Usage: pwsh packaging/windows/package.ps1 -Exe <path> -Arch x64|arm64 -Version 0.1.0 -OutDir dist
param(
  [Parameter(Mandatory)][string]$Exe,
  [Parameter(Mandatory)][string]$Arch,
  [Parameter(Mandatory)][string]$Version,
  [Parameter(Mandatory)][string]$OutDir
)
$ErrorActionPreference = "Stop"
$root = Resolve-Path "$PSScriptRoot\..\.."
New-Item -ItemType Directory -Force -Path $OutDir | Out-Null
$OutDir = Resolve-Path $OutDir
$stage = Join-Path $env:RUNNER_TEMP "dezkvm-$Arch"
if (-not $env:RUNNER_TEMP) { $stage = Join-Path ([System.IO.Path]::GetTempPath()) "dezkvm-$Arch" }
Remove-Item -Recurse -Force $stage -ErrorAction SilentlyContinue
New-Item -ItemType Directory -Force -Path $stage | Out-Null
Copy-Item $Exe (Join-Path $stage "dezkvm-desktop.exe")
Copy-Item (Join-Path $root "..\LICENSE") (Join-Path $stage "LICENSE.txt")
Copy-Item (Join-Path $root "THIRD_PARTY_LICENSES.md") $stage
if (Test-Path (Join-Path $root "THIRD_PARTY_LICENSES_FULL.txt")) { Copy-Item (Join-Path $root "THIRD_PARTY_LICENSES_FULL.txt") $stage }
@"
DezKVM Desktop $Version ($Arch)

Portable: run dezkvm-desktop.exe. Settings are stored in %APPDATA%\DezKVM\DezKVM Desktop\config.
Connect the HDMI capture card and the CH9329 KVM cable; both are detected automatically.
CH340 cables need the WCH CH340 driver (installed automatically by Windows Update on most systems).

This build is not code-signed: Windows SmartScreen may ask you to confirm the first start.
Licence: GPL-3.0-or-later (LICENSE.txt). Third-party notices: THIRD_PARTY_LICENSES*.
"@ | Set-Content -Encoding UTF8 (Join-Path $stage "README.txt")
$zip = Join-Path $OutDir "DezKVM_Desktop-$Version-windows-$Arch-portable.zip"
Compress-Archive -Force -Path (Join-Path $stage "*") -DestinationPath $zip
$iscc = (Get-Command iscc.exe -ErrorAction SilentlyContinue).Source
if (-not $iscc) { $iscc = "${env:ProgramFiles(x86)}\Inno Setup 6\ISCC.exe" }
if (Test-Path $iscc) {
  & $iscc "/DAppVersion=$Version" "/DArch=$Arch" "/DSourceDir=$stage" "/DOutputDir=$OutDir" (Join-Path $PSScriptRoot "dezkvm-desktop.iss")
  if ($LASTEXITCODE -ne 0) { throw "ISCC failed" }
} else {
  Write-Warning "Inno Setup not found; only the portable zip was built."
}
