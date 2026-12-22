# Installs UseComputer for this user only, no administrator needed: the program, a start menu entry, and the MCP entry in Claude Code.
$ErrorActionPreference = 'Stop'
$folder = Join-Path $env:LOCALAPPDATA 'Programs\UseComputer'
$program = Join-Path $folder 'usecomputer.exe'
Get-Process usecomputer -ErrorAction SilentlyContinue | Stop-Process -Force
Start-Sleep -Milliseconds 500
New-Item -ItemType Directory -Force $folder | Out-Null
Copy-Item (Join-Path $PSScriptRoot 'usecomputer.exe') $program -Force
Unblock-File $program
$link = (New-Object -ComObject WScript.Shell).CreateShortcut((Join-Path ([Environment]::GetFolderPath('Programs')) 'UseComputer.lnk'))
$link.TargetPath = $program
$link.Description = 'Lets Claude use this computer'
$link.Save()
Write-Host "Installed: $program"
# Installs Claude Code if it is missing and connects UseComputer to it. The pipe makes PowerShell wait for a program without a console.
$ErrorActionPreference = 'Continue'
& $program setup 2>&1 | ForEach-Object { "$_" } | Write-Host
if ($LASTEXITCODE) { Write-Host 'Open UseComputer to try again.' }
