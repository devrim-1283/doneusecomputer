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
if (Get-Command claude -ErrorAction SilentlyContinue) {
    $ErrorActionPreference = 'Continue'
    claude mcp remove --scope user usecomputer 2>$null | Out-Null
    claude mcp add --scope user usecomputer -- $program mcp
} else {
    Write-Host "Claude Code was not found. Install it, then run: claude mcp add --scope user usecomputer -- `"$program`" mcp"
}
