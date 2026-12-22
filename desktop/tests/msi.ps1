# Installs the .msi on this machine with the mouse path a person takes, waits for the first start of the app, removes it,
# and repeats the installation silently. The machine must not have Claude Code yet. Pictures go to shots.
$ErrorActionPreference = 'Stop'
Set-Location (Join-Path $PSScriptRoot '..')
Add-Type -AssemblyName UIAutomationClient, UIAutomationTypes, System.Windows.Forms, System.Drawing
$package = (Get-Item out/usecomputer-*.msi).FullName
$program = "$env:ProgramFiles\UseComputer\usecomputer.exe"
$menu = "$env:ProgramData\Microsoft\Windows\Start Menu\Programs\UseComputer.lnk"

function Picture($name) {
    $area = [Windows.Forms.Screen]::PrimaryScreen.Bounds
    $image = New-Object Drawing.Bitmap $area.Width, $area.Height
    [Drawing.Graphics]::FromImage($image).CopyFromScreen($area.Location, [Drawing.Point]::Empty, $area.Size)
    $image.Save((Join-Path (Get-Location) "shots\msi-$name.png"))
}
function Check($name, $passed) {
    if ($passed) { return Write-Host "PASS  $name" }
    Write-Host "FAIL  $name"; Picture 'failed'; Get-Content -Tail 60 msi.log -ErrorAction SilentlyContinue; exit 1
}
function Silently($arguments) { (Start-Process msiexec -ArgumentList "$arguments /qn /norestart /l*v msi.log" -Wait -PassThru).ExitCode }
function Wait-For($seconds, $condition) {
    for ($n = 0; $n -lt $seconds * 2; $n++) { if (& $condition) { return $true }; Start-Sleep -Milliseconds 500 }
    return $false
}
# Presses the enabled button or check box of the installer whose name matches.
function Press($name) {
    $window = [Windows.Automation.AutomationElement]::RootElement.FindAll('Children', [Windows.Automation.Condition]::TrueCondition) | Where-Object { $_.Current.ClassName -eq 'MsiDialogCloseClass' } | Select-Object -First 1
    if (-not $window) { return $false }
    $control = $window.FindAll('Descendants', [Windows.Automation.Condition]::TrueCondition) | Where-Object { $_.Current.Name -match $name -and $_.Current.IsEnabled -and $_.Current.ControlType.ProgrammaticName -match 'Button|CheckBox' } | Select-Object -First 1
    if (-not $control) { return $false }
    $control.SetFocus(); [Windows.Forms.SendKeys]::SendWait(' ')
    return $true
}

Check 'no Claude Code before' (-not (Get-Command claude -ErrorAction SilentlyContinue))
Start-Process msiexec -ArgumentList "/i `"$package`" /l*v msi.log"
Check 'the installer asks for the license' (Wait-For 30 { Press 'kabul|accept' })
Picture 'license'
Check 'the install button works' (Wait-For 10 { Press '^&?(Y.kle|Kur|Install)' })
Check 'it finishes' (Wait-For 60 { (Test-Path $menu) -and (Press '^&?(Son|Bitir|Finish)') })
Picture 'finished'
Check 'the app opens by itself' (Wait-For 15 { Get-Process usecomputer -ErrorAction SilentlyContinue })
Check 'the first start connects to Claude Code' (Wait-For 180 { Test-Path "$env:LOCALAPPDATA\UseComputer\connected.txt" })
Check 'and installed it' (Test-Path "$env:USERPROFILE\.local\bin\claude.exe")
$settings = Get-Content "$env:USERPROFILE\.claude.json" -Raw | ConvertFrom-Json
Check 'the entry has the right path' ($settings.mcpServers.usecomputer.command -eq $program)
Start-Sleep 5; Picture 'first-start'
Check 'removes itself, also while it runs' ((Silently "/x `"$package`"") -eq 0)
Check 'nothing stays behind' (-not (Test-Path $program) -and -not (Test-Path $menu))
Check 'installs silently' ((Silently "/i `"$package`"") -eq 0)
Check 'the program runs' ((& $program --version | Out-String) -match 'usecomputer \d')
Check 'removes itself again' ((Silently "/x `"$package`"") -eq 0)
