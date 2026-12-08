$ErrorActionPreference = "Stop"

$InstallDir = Join-Path $env:LOCALAPPDATA "WoWForge"
New-Item -ItemType Directory -Force -Path $InstallDir | Out-Null

$SrcDir = $PSScriptRoot
foreach ($bin in @("wowforge-ui.exe", "wowforge-tray.exe", "wowforge-cli.exe")) {
    $src = Join-Path $SrcDir $bin
    if (-not (Test-Path $src)) {
        $src = Join-Path $SrcDir "target\release\$bin"
    }
    if (-not (Test-Path $src)) {
        throw "Could not find $bin next to install-windows.ps1 or in target\release"
    }
    Copy-Item -Force $src (Join-Path $InstallDir $bin)
}

# Add Start Menu shortcut
$StartMenu = Join-Path $env:APPDATA "Microsoft\Windows\Start Menu\Programs"
$ShortcutPath = Join-Path $StartMenu "WoWForge.lnk"
$WshShell = New-Object -ComObject WScript.Shell
$Shortcut = $WshShell.CreateShortcut($ShortcutPath)
$Shortcut.TargetPath = Join-Path $InstallDir "wowforge-ui.exe"
$Shortcut.WorkingDirectory = $InstallDir
$Shortcut.Description = "WoWForge - Lightweight Native Rust WoW Addon Manager"
$Shortcut.Save()

# Add WoWForge to user PATH so wowforge-cli works in any terminal
$UserPath = [Environment]::GetEnvironmentVariable("Path", "User")
if (-not $UserPath) { $UserPath = "" }
if ($UserPath.Split(';') -notcontains $InstallDir) {
    $NewPath = if ($UserPath) { "$UserPath;$InstallDir" } else { $InstallDir }
    [Environment]::SetEnvironmentVariable("Path", $NewPath, "User")
}

# Register WoWForge to handle curseforge:// browser install links (HKCU, no admin needed)
$UiExe = Join-Path $InstallDir "wowforge-ui.exe"
$UriBase = "HKCU:\Software\Classes\curseforge"
New-Item -Path "$UriBase\DefaultIcon" -Force | Out-Null
New-Item -Path "$UriBase\shell\open\command" -Force | Out-Null
Set-ItemProperty -Path $UriBase -Name "(Default)" -Value "URL:CurseForge Protocol"
Set-ItemProperty -Path $UriBase -Name "URL Protocol" -Value ""
Set-ItemProperty -Path "$UriBase\DefaultIcon" -Name "(Default)" -Value "`"$UiExe`",0"
Set-ItemProperty -Path "$UriBase\shell\open\command" -Name "(Default)" -Value "`"$UiExe`" `"%1`""

# Register WoWForge Tray on Windows sign-in and launch it now
$TrayExe = Join-Path $InstallDir "wowforge-tray.exe"
Set-ItemProperty -Path "HKCU:\Software\Microsoft\Windows\CurrentVersion\Run" -Name "WoWForgeTray" -Value "`"$TrayExe`""
Start-Process -FilePath $TrayExe

Write-Host "==> Installed WoWForge to $InstallDir" -ForegroundColor Green
Write-Host "==> Created Start Menu shortcut: WoWForge" -ForegroundColor Green
Write-Host "==> Registered curseforge:// browser install link handler" -ForegroundColor Green
Write-Host "==> Started WoWForge Tray and enabled sign-in autostart" -ForegroundColor Green
