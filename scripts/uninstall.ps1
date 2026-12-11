$ErrorActionPreference = 'SilentlyContinue'
Get-Process midmail | Stop-Process -Force
Remove-ItemProperty -Path 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Run' -Name 'midmail'
foreach ($k in 'HKCU:\Software\Google\Chrome\NativeMessagingHosts\com.midmail.host','HKCU:\Software\Microsoft\Edge\NativeMessagingHosts\com.midmail.host','HKCU:\Software\BraveSoftware\Brave-Browser\NativeMessagingHosts\com.midmail.host') { Remove-Item -Path $k -Force }
Remove-Item (Join-Path ([Environment]::GetFolderPath('Programs')) 'midmail.lnk') -Force
Remove-Item (Join-Path $env:LOCALAPPDATA 'midmail') -Recurse -Force
Write-Host 'midmail removed. Your mail cache and settings are still in %APPDATA%\midmail (delete that folder to wipe them).'
