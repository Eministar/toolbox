Add-Type -AssemblyName UIAutomationClient, UIAutomationTypes, System.Drawing, System.Windows.Forms
Add-Type @"
using System; using System.Runtime.InteropServices;
public static class W {
  [StructLayout(LayoutKind.Sequential)] public struct R { public int L, T, Ri, B; }
  [DllImport("user32.dll")] public static extern bool GetWindowRect(IntPtr h, out R r);
  [DllImport("user32.dll")] public static extern bool SetForegroundWindow(IntPtr h);
  [DllImport("user32.dll")] public static extern bool IsWindowVisible(IntPtr h);
  [DllImport("user32.dll")] public static extern bool SetProcessDPIAware();
}
"@
[W]::SetProcessDPIAware() | Out-Null
New-Item -ItemType Directory -Force shots | Out-Null
$p = Start-Process target\release\toolbox.exe -PassThru
for ($i = 0; $i -lt 60; $i++) { Start-Sleep 1; $p.Refresh(); if ($p.HasExited -or $p.MainWindowHandle -ne 0) { break } }
if ($p.HasExited) { throw "App beendet mit Code $($p.ExitCode)" }
Start-Sleep 5
$h = $p.MainWindowHandle
$root = [System.Windows.Automation.AutomationElement]::FromHandle($h)

function Find($property, $value) {
  $c = New-Object System.Windows.Automation.PropertyCondition($property, $value)
  $root.FindFirst([System.Windows.Automation.TreeScope]::Descendants, $c)
}
function Shot($name) {
  [W]::SetForegroundWindow($h) | Out-Null
  Start-Sleep 2
  $r = New-Object W+R
  [W]::GetWindowRect($h, [ref]$r) | Out-Null
  $bmp = New-Object System.Drawing.Bitmap(($r.Ri - $r.L), ($r.B - $r.T))
  $g = [System.Drawing.Graphics]::FromImage($bmp)
  $g.CopyFromScreen($r.L, $r.T, 0, 0, $bmp.Size)
  $bmp.Save("$PWD\shots\$name.png")
  $g.Dispose(); $bmp.Dispose()
}
function Open($name) {
  $item = Find ([System.Windows.Automation.AutomationElement]::NameProperty) $name
  if (-not $item) { Write-Host "NICHT GEFUNDEN: $name"; return }
  $item.GetCurrentPattern([System.Windows.Automation.SelectionItemPattern]::Pattern).Select()
  Start-Sleep 2
}
function Search($text) {
  $box = Find ([System.Windows.Automation.AutomationElement]::ControlTypeProperty) ([System.Windows.Automation.ControlType]::Edit)
  if (-not $box) { Write-Host "Kein Suchfeld"; return }
  $box.GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern).SetValue($text)
  Start-Sleep 3
}

Set-Clipboard "https://github.com"; Start-Sleep 1
Set-Clipboard "Hallo aus der Zwischenablage"; Start-Sleep 2
Shot "1-zwischenablage"
Open "Emojis"; Search "herz"; Shot "2-emojis"
Open "Unicode-Zeichen"; Search "pfeil"; Shot "3-unicode"
Open "Meine Sammlung"; Shot "4-sammlung"
Open "Textbausteine"; Shot "5-textbausteine"
Open "Einstellungen"; Shot "6-einstellungen"

Open "Audio-Rekorder"; Shot "7-rekorder"
function Press($name) {
  $b = Find ([System.Windows.Automation.AutomationElement]::NameProperty) $name
  if (-not $b) { Write-Host "NICHT GEFUNDEN: Knopf $name"; return }
  $b.GetCurrentPattern([System.Windows.Automation.InvokePattern]::Pattern).Invoke()
}
$aufnehmen = "$([char]0x25CF) Aufnehmen"
$stopp = "$([char]0x25A0) Stopp"
Press $aufnehmen; Start-Sleep 4; Shot "8-rekorder-laeuft"
if (Find ([System.Windows.Automation.AutomationElement]::NameProperty) $stopp) { Press $stopp; Start-Sleep 2; Shot "9-rekorder-fertig" }
Get-ChildItem "$env:USERPROFILE\Music\Toolbox" -ErrorAction SilentlyContinue | ForEach-Object { Write-Host "DATEI: $($_.Name) $($_.Length) Bytes" }
Get-CimInstance Win32_SoundDevice | ForEach-Object { Write-Host "AUDIOGERAET: $($_.Name)" }

$root.GetCurrentPattern([System.Windows.Automation.WindowPattern]::Pattern).Close()
Start-Sleep 3
$p.Refresh()
Write-Host "Nach X: Prozess laeuft = $(-not $p.HasExited), Fenster sichtbar = $([W]::IsWindowVisible($h))"
if (-not $p.HasExited) { Stop-Process -Id $p.Id }
