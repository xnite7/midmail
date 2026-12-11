<#
 Build + package on a Windows PC.
 Needs: rustup (https://rustup.rs) and "Visual Studio Build Tools" with the "Desktop development with C++" workload.
 Usage:  powershell -ExecutionPolicy Bypass -File scripts\build-windows.ps1 [-Install]
#>
param([switch]$Install)
$ErrorActionPreference = 'Stop'
Set-Location (Split-Path $PSScriptRoot -Parent)

cargo build --release -p midmail -p midmail-host   # rust-toolchain.toml selects the pinned nightly automatically

$out = 'dist\midmail'
Remove-Item $out -Recurse -Force -ErrorAction SilentlyContinue
New-Item -ItemType Directory -Force -Path $out | Out-Null
Copy-Item target\release\midmail.exe, target\release\midmail-host.exe $out
Copy-Item extension $out -Recurse
Copy-Item scripts\install.ps1, scripts\uninstall.ps1, README.md $out
Compress-Archive -Path "$out\*" -DestinationPath dist\midmail-windows-x64.zip -Force
Write-Host "Built dist\midmail-windows-x64.zip" -ForegroundColor Green
if ($Install) { & "$out\install.ps1" }
