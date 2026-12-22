# Installs the .msi on this machine, starts the app as a new user would, and removes it. The machine must not have Claude Code yet.
$ErrorActionPreference = 'Stop'
Set-Location (Join-Path $PSScriptRoot '..')
function Check($name, $passed) { if ($passed) { Write-Host "PASS  $name" } else { Write-Host "FAIL  $name"; Get-Content -Tail 60 msi.log; exit 1 } }
function Install($arguments) { (Start-Process msiexec -ArgumentList "$arguments /qn /norestart /l*v msi.log" -Wait -PassThru).ExitCode }
$package = (Get-Item out/usecomputer-*.msi).FullName
$program = "$env:ProgramFiles\UseComputer\usecomputer.exe"
$menu = "$env:ProgramData\Microsoft\Windows\Start Menu\Programs\UseComputer.lnk"

Check 'no Claude Code before' (-not (Get-Command claude -ErrorAction SilentlyContinue))
Check 'installs silently' ((Install "/i `"$package`"") -eq 0)
Check 'the program runs' ((& $program --version | Out-String) -match 'usecomputer \d')
Check 'is in the start menu' (Test-Path $menu)
$app = Start-Process $program -PassThru
$mark = "$env:LOCALAPPDATA\UseComputer\connected.txt"
for ($n = 0; $n -lt 180 -and -not (Test-Path $mark); $n++) { Start-Sleep 1 }
Check 'the first start installs Claude Code' (Test-Path "$env:USERPROFILE\.local\bin\claude.exe")
$settings = Get-Content "$env:USERPROFILE\.claude.json" -Raw | ConvertFrom-Json
Check 'and connects to it' ($settings.mcpServers.usecomputer.command -eq $program)
Check 'removes itself, also while it runs' ((Install "/x `"$package`"") -eq 0)
Check 'nothing stays behind' (-not (Test-Path $program) -and -not (Test-Path $menu))
Get-Process usecomputer -ErrorAction SilentlyContinue | Stop-Process -Force
