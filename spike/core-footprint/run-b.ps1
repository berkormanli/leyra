<#
  Phase 0 / part B measurement: idle -> load -> idle, on one server process (and its children).

  Rust spike server (started here, fresh database):
    pwsh spike/core-footprint/run-b.ps1 -Target rust
  Current Bun backend (already running; pass its pid):
    pwsh spike/core-footprint/run-b.ps1 -Target bun -ServerPid <pid> -Base http://localhost:3000

  Writes spike/results/b-<target>.json.
#>
param(
  [ValidateSet('rust', 'bun')] [string]$Target = 'rust',
  [int]$ServerPid = 0,
  [string]$Base = '',
  [int]$IdleSeconds = 30,
  [int]$LoadSeconds = 60,
  [int]$Pages = 10,
  [int]$Rate = 10
)
$ErrorActionPreference = 'Stop'
$spike = Split-Path -Parent $PSScriptRoot
. (Join-Path $spike 'measure.ps1')
$results = Join-Path $spike 'results'
$data = Join-Path $spike '.data'
New-Item -ItemType Directory -Force $results, $data | Out-Null
$bun = Join-Path $HOME '.bun\bin\bun.exe'

$server = $null
if ($Target -eq 'rust') {
  $exe = Join-Path $spike 'target\release\core-footprint.exe'
  $db = Join-Path $data 'footprint.db'
  Remove-Item "$db*" -ErrorAction SilentlyContinue
  $server = Start-Process -FilePath $exe -ArgumentList '--port', '3100', '--db', $db -PassThru -WindowStyle Hidden `
    -RedirectStandardOutput (Join-Path $data 'footprint.log') -RedirectStandardError (Join-Path $data 'footprint.err')
  $ServerPid = $server.Id
  if (-not $Base) { $Base = 'http://127.0.0.1:3100' }
  Start-Sleep -Seconds 2
}
if ($ServerPid -le 0) { throw 'pass -ServerPid for the bun target' }

Write-Host "idle $IdleSeconds s..."
$idle = Measure-Tree -RootPid $ServerPid -Seconds $IdleSeconds

Write-Host "load: $Pages pages x 2 clients, $Rate keystrokes/s per page, $LoadSeconds s..."
$loadOut = Join-Path $data "load-$Target.out"
$load = Start-Process -FilePath $bun -WorkingDirectory $spike -PassThru -WindowStyle Hidden `
  -ArgumentList 'core-footprint/load.ts', '--target', $Target, '--base', $Base, '--pages', $Pages, '--seconds', $LoadSeconds, '--rate', $Rate `
  -RedirectStandardOutput $loadOut -RedirectStandardError (Join-Path $data "load-$Target.err")
$busy = Measure-Tree -RootPid $ServerPid -Until { $load.HasExited }

Write-Host "idle after $IdleSeconds s..."
$after = Measure-Tree -RootPid $ServerPid -Seconds $IdleSeconds

$loadResult = Get-Content $loadOut -Raw -ErrorAction SilentlyContinue
$summary = [ordered]@{
  target     = $Target
  measuredAt = (Get-Date).ToString('s')
  idle       = $idle
  underLoad  = $busy
  idleAfter  = $after
  load       = if ($loadResult) { $loadResult | ConvertFrom-Json } else { $null }
}
if ($Target -eq 'rust') {
  $summary.binaryMB = [Math]::Round((Get-Item (Join-Path $spike 'target\release\core-footprint.exe')).Length / 1MB, 2)
  Stop-Process -Id $ServerPid -ErrorAction SilentlyContinue
  Start-Sleep -Milliseconds 500
  $summary.databaseKB = [Math]::Round(((Get-ChildItem "$db*" | Measure-Object Length -Sum).Sum) / 1KB, 1)
}
$json = $summary | ConvertTo-Json -Depth 6
$json | Set-Content (Join-Path $results "b-$Target.json")
$json
