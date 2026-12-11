<#
 midmail installer (per-user, no admin needed).
 Run from the folder that contains midmail.exe, midmail-host.exe and the extension\ folder:
   powershell -ExecutionPolicy Bypass -File .\install.ps1
 Options: -NoAutostart
#>
param([switch]$NoAutostart)
$ErrorActionPreference = 'Stop'

$src = $PSScriptRoot
foreach ($f in 'midmail.exe', 'midmail-host.exe', 'extension\manifest.json') {
    if (-not (Test-Path (Join-Path $src $f))) { throw "Missing $f next to install.ps1" }
}

$dst  = Join-Path $env:LOCALAPPDATA 'midmail'
$data = Join-Path $env:APPDATA 'midmail'
New-Item -ItemType Directory -Force -Path $dst, $data | Out-Null

# stop a running copy so files can be replaced
Get-Process midmail -ErrorAction SilentlyContinue | Stop-Process -Force
Start-Sleep -Milliseconds 400

Copy-Item (Join-Path $src 'midmail.exe')      $dst -Force
Copy-Item (Join-Path $src 'midmail-host.exe') $dst -Force
Copy-Item (Join-Path $src 'extension') $dst -Recurse -Force

# --- Chrome / Edge / Brave native messaging registration ---
$manifestPath = Join-Path $data 'native-host.json'
$manifest = [ordered]@{
    name            = 'com.midmail.host'
    description     = 'midmail OTP host'
    path            = (Join-Path $dst 'midmail-host.exe')
    type            = 'stdio'
    allowed_origins = @('chrome-extension://aandclnogjbacecgafhghfbkpheohjob/')
} | ConvertTo-Json
Set-Content -Path $manifestPath -Value $manifest -Encoding ASCII

$keys = @(
    'HKCU:\Software\Google\Chrome\NativeMessagingHosts\com.midmail.host',
    'HKCU:\Software\Microsoft\Edge\NativeMessagingHosts\com.midmail.host',
    'HKCU:\Software\BraveSoftware\Brave-Browser\NativeMessagingHosts\com.midmail.host'
)
foreach ($k in $keys) {
    New-Item -Path $k -Force | Out-Null
    Set-ItemProperty -Path $k -Name '(Default)' -Value $manifestPath
}

# --- autostart (widget only; main window stays closed until you open it) ---
$run = 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Run'
if ($NoAutostart) { Remove-ItemProperty -Path $run -Name 'midmail' -ErrorAction SilentlyContinue }
else { Set-ItemProperty -Path $run -Name 'midmail' -Value ('"{0}" --background' -f (Join-Path $dst 'midmail.exe')) }

# --- Start menu shortcut ---
$lnk = Join-Path ([Environment]::GetFolderPath('Programs')) 'midmail.lnk'
$sh = New-Object -ComObject WScript.Shell
$s = $sh.CreateShortcut($lnk)
$s.TargetPath = Join-Path $dst 'midmail.exe'
$s.WorkingDirectory = $dst
$s.Save()

Write-Host ''
Write-Host 'midmail installed.' -ForegroundColor Green
Write-Host "  App:        $dst\midmail.exe"
Write-Host "  Config:     $data\config.toml  (paste your Google / Microsoft client IDs here)"
Write-Host ''
Write-Host 'Last step for OTP fill (Chrome blocks silent extension installs):' -ForegroundColor Yellow
Write-Host '  1. Open chrome://extensions  (or edge://extensions)'
Write-Host '  2. Turn on Developer mode'
Write-Host '  3. Load unpacked  ->  ' -NoNewline; Write-Host "$dst\extension" -ForegroundColor Cyan
