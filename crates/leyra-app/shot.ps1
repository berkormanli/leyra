<#
  Runs `leyra --selftest` and saves a PNG of the app window at each point the self-test marks
  (it writes "<out>.shot" with a name and pauses). Captures with PrintWindow(PW_RENDERFULLCONTENT),
  which renders the window off-screen: it never activates, raises or focuses the window, so the
  desktop is left alone. Optionally measures idle memory afterwards (the app stays open with --stay).

  pwsh crates/leyra-app/shot.ps1 -Exe target/release/leyra.exe -OutDir <dir> [-MeasureSeconds 30]
#>
param(
  [Parameter(Mandatory)] [string]$Exe,
  [Parameter(Mandatory)] [string]$OutDir,
  [int]$MeasureSeconds = 0
)

Add-Type -AssemblyName System.Drawing
Add-Type @"
using System;
using System.Runtime.InteropServices;
public static class Cap {
  [DllImport("user32.dll")] public static extern bool PrintWindow(IntPtr hwnd, IntPtr hdc, uint flags);
  [DllImport("user32.dll")] public static extern bool GetWindowRect(IntPtr hwnd, out RECT r);
  [DllImport("user32.dll")] public static extern bool EnumWindows(EnumProc cb, IntPtr lp);
  [DllImport("user32.dll")] public static extern uint GetWindowThreadProcessId(IntPtr hwnd, out uint pid);
  [DllImport("user32.dll")] public static extern bool IsWindowVisible(IntPtr hwnd);
  [DllImport("user32.dll")] public static extern bool GetClientRect(IntPtr hwnd, out RECT r);
  [DllImport("user32.dll")] public static extern bool ClientToScreen(IntPtr hwnd, ref POINT p);
  [DllImport("user32.dll")] public static extern uint GetDpiForWindow(IntPtr hwnd);
  [DllImport("user32.dll")] public static extern IntPtr SendMessage(IntPtr hwnd, uint msg, IntPtr w, IntPtr l);
  [StructLayout(LayoutKind.Sequential)] public struct POINT { public int X, Y; }
  public static IntPtr Lp(int x, int y) { return (IntPtr)(((y & 0xFFFF) << 16) | (x & 0xFFFF)); }
  public delegate bool EnumProc(IntPtr hwnd, IntPtr lp);
  [StructLayout(LayoutKind.Sequential)] public struct RECT { public int L, T, R, B; }
  public static IntPtr Find(uint pid) {
    IntPtr found = IntPtr.Zero;
    EnumWindows((h, l) => { uint p; GetWindowThreadProcessId(h, out p);
      if (p == pid && IsWindowVisible(h)) { found = h; return false; } return true; }, IntPtr.Zero);
    return found;
  }
}
"@

function Save-Window([int]$ProcessId, [string]$Path) {
  $h = [Cap]::Find([uint32]$ProcessId)
  if ($h -eq [IntPtr]::Zero) { Write-Warning "no window for $ProcessId"; return }
  $r = New-Object Cap+RECT
  [void][Cap]::GetWindowRect($h, [ref]$r)
  $bmp = New-Object System.Drawing.Bitmap ($r.R - $r.L), ($r.B - $r.T)
  $g = [System.Drawing.Graphics]::FromImage($bmp)
  $hdc = $g.GetHdc()
  [void][Cap]::PrintWindow($h, $hdc, 2)  # PW_RENDERFULLCONTENT
  $g.ReleaseHdc($hdc); $g.Dispose()
  $bmp.Save($Path, [System.Drawing.Imaging.ImageFormat]::Png); $bmp.Dispose()
}

<#
  Checks the window chrome without input or focus: for each point (logical px in the client area)
  it sends our window a WM_MOUSEMOVE (GPUI updates its hit test) and then asks WM_NCHITTEST what
  the OS would do there. Codes: 1 client, 2 caption (drag, Snap, double-click maximize),
  8 minimize, 9 maximize (Snap Layouts), 20 close, 12 top resize edge.
#>
function Test-Chrome([int]$ProcessId, [string]$Name, [bool]$Sidebar) {
  $h = [Cap]::Find([uint32]$ProcessId)
  $s = [Cap]::GetDpiForWindow($h) / 96.0
  $wr = New-Object Cap+RECT; [void][Cap]::GetWindowRect($h, [ref]$wr)
  $c = New-Object Cap+RECT; [void][Cap]::GetClientRect($h, [ref]$c)
  $o = New-Object Cap+POINT; [void][Cap]::ClientToScreen($h, [ref]$o)
  $cw = $c.R / $s
  $points = [ordered]@{
    "title area drags (caption)"        = @(($cw / 2), 17, 2)
    "minimize button"                   = @(($cw - 115), 17, 8)
    "maximize button (Snap Layouts)"    = @(($cw - 69), 17, 9)
    "close button"                      = @(($cw - 23), 17, 20)
    "top edge resizes"                  = @(($cw / 2), 1, 12)
    "page content is client"            = @(($cw / 2), 300, 1)
  }
  if ($Sidebar) {
    $points["bar over the sidebar drags"] = @(150, 17, 2)
    $points["search button takes the click"] = @(($cw - 138 - 8 - 110), 17, 1)
  }
  $results = @()
  # No native caption: the client area starts at the window's top (a native one is ~30 px).
  $captionPx = $o.Y - $wr.T
  $results += [pscustomobject]@{ check = "no native caption bar"; ok = ($captionPx -le [Math]::Ceiling(2 * $s)); detail = "client top - window top = $captionPx px (window $($wr.L),$($wr.T)-$($wr.R),$($wr.B), client origin $($o.X),$($o.Y), client $($c.R)x$($c.B), scale $s)" }
  foreach ($k in $points.Keys) {
    $x, $y, $want = $points[$k]
    $cx = [int]($x * $s); $cy = [int]($y * $s)
    [void][Cap]::SendMessage($h, 0x0200, [IntPtr]::Zero, [Cap]::Lp($cx, $cy))            # WM_MOUSEMOVE
    $got = [int][Cap]::SendMessage($h, 0x0084, [IntPtr]::Zero, [Cap]::Lp($o.X + $cx, $o.Y + $cy))  # WM_NCHITTEST
    $results += [pscustomobject]@{ check = $k; ok = ($got -eq $want); detail = "hit test $got, want $want" }
  }
  [void][Cap]::SendMessage($h, 0x0200, [IntPtr]::Zero, [Cap]::Lp([int](($cw / 2) * $s), [int](400 * $s)))  # leave the bar
  foreach ($r in $results) { "{0} chrome[{1}] {2} ({3})" -f ($(if ($r.ok) { "PASS" } else { "FAIL" }), $Name, $r.check, $r.detail) }
  $results | ConvertTo-Json | Set-Content (Join-Path $OutDir "chrome-$Name.json")
}

New-Item -ItemType Directory -Force $OutDir | Out-Null
$report = Join-Path $OutDir "selftest.json"
$marker = "$report.shot"
$argList = @("--selftest", $report)
if ($MeasureSeconds -gt 0) { $argList += "--stay" }
$p = Start-Process -FilePath $Exe -ArgumentList $argList -PassThru -RedirectStandardOutput (Join-Path $OutDir "stdout.txt")
$taken = @{}
while (-not $p.HasExited -and -not (Test-Path $report)) {
  if (Test-Path $marker) {
    $name = (Get-Content $marker -Raw -ErrorAction SilentlyContinue)
    if ($name -and -not $taken.ContainsKey($name)) {
      Start-Sleep -Milliseconds 700  # let the frame settle
      Save-Window $p.Id (Join-Path $OutDir "$name.png")
      if ($name -eq "login") { Test-Chrome $p.Id "login" $false }
      if ($name -eq "page") { Test-Chrome $p.Id "workspace" $true }
      $taken[$name] = $true
    }
  }
  Start-Sleep -Milliseconds 100
}
if ($MeasureSeconds -gt 0 -and -not $p.HasExited) {
  . (Join-Path $PSScriptRoot "..\..\spike\measure.ps1")
  Start-Sleep -Seconds 5  # settle after the last step
  Save-Window $p.Id (Join-Path $OutDir "idle.png")
  $m = Measure-Tree -RootPid $p.Id -Seconds $MeasureSeconds
  $m | Format-List | Out-String | Set-Content (Join-Path $OutDir "memory.txt")
  $m | Format-List
  Stop-Process -Id $p.Id
}
Get-Content (Join-Path $OutDir "stdout.txt")
