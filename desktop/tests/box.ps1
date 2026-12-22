# Pastes a long prompt into the chat box on Windows and measures the window: box.ps1 <usecomputer.exe>. Pictures go to shots.
param([string]$Program)
$ErrorActionPreference = 'Stop'
Add-Type -AssemblyName System.Windows.Forms, System.Drawing
Add-Type -Namespace Native -Name User -MemberDefinition @'
[StructLayout(LayoutKind.Sequential)] public struct Rect { public int Left, Top, Right, Bottom; }
[DllImport("user32.dll", CharSet = CharSet.Unicode)] public static extern IntPtr FindWindow(IntPtr type, string title);
[DllImport("user32.dll")] public static extern bool GetWindowRect(IntPtr window, out Rect rect);
[DllImport("user32.dll")] public static extern bool SetCursorPos(int x, int y);
[DllImport("user32.dll")] public static extern void mouse_event(uint flags, uint x, uint y, uint data, UIntPtr extra);
'@
$env:USECOMPUTER_HOME = Join-Path ([IO.Path]::GetTempPath()) "usecomputer-box-$PID"
New-Item -ItemType Directory -Force $env:USECOMPUTER_HOME, shots | Out-Null
$app = Start-Process $Program -PassThru

function Box { $rect = New-Object Native.User+Rect; [void][Native.User]::GetWindowRect([Native.User]::FindWindow([IntPtr]::Zero, 'UseComputer'), [ref]$rect); $rect }
function Height { $rect = Box; $rect.Bottom - $rect.Top }
function Picture($name) {
    $area = [Windows.Forms.Screen]::PrimaryScreen.Bounds
    $image = New-Object Drawing.Bitmap $area.Width, $area.Height
    [Drawing.Graphics]::FromImage($image).CopyFromScreen($area.Location, [Drawing.Point]::Empty, $area.Size)
    $image.Save((Join-Path (Get-Location) "shots\box-$name.png"))
}
function Check($name, $passed) {
    if ($passed) { return Write-Host "PASS  $name" }
    Write-Host "FAIL  $name"; Picture 'failed'; Stop-Process $app; exit 1
}
function Keys($keys) { [Windows.Forms.SendKeys]::SendWait($keys); Start-Sleep 1 }

Start-Sleep 6
$short = Height; $before = Box
Check "the box is open ($short)" ($short -gt 60)
[void][Native.User]::SetCursorPos($before.Right - 200, $before.Bottom - 32)
foreach ($flag in 2, 4) { [Native.User]::mouse_event($flag, 0, 0, 0, [UIntPtr]::Zero) }
Start-Sleep 1
[Windows.Forms.Clipboard]::SetText('uzun bir istek yaziyorum ' * 60)
Keys '^v'; Picture 'long'
$long = Height; $after = Box
Check "a long prompt grows the box a little and then scrolls ($short, $long)" ($long - $short -gt 30 -and $long - $short -lt 100)
Check 'the box keeps its corner' ([Math]::Abs($after.Right - $before.Right) -le 3 -and [Math]::Abs($after.Top - $before.Top) -le 3)
Keys '^a'; Keys '{DEL}'; Picture 'empty'
Check "it is small again when the text is gone ($(Height))" ([Math]::Abs((Height) - $short) -le 2)
Keys '^v'; Keys '{ENTER}'; Start-Sleep 2; Picture 'sent'
Check "the sent prompt wraps in its bubble ($(Height))" ((Height) -gt 330 -and (Height) -lt 480)
Stop-Process $app
