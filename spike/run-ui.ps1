<#
  Phase 0 / parts C and D: measure a desktop window the same way for both apps.

    pwsh spike/run-ui.ps1 -App gpui  -View page
    pwsh spike/run-ui.ps1 -App gpui  -View table
    pwsh spike/run-ui.ps1 -App tauri -View page  -Url http://localhost:4173/w/<ws>/p/<page>
    pwsh spike/run-ui.ps1 -App tauri -View table -Url http://localhost:4173/w/<ws>/db/<db>

  Phases (whole process tree: app + WebView2 children for Tauri):
    1. settle   10 s after launch (not measured)
    2. idle     60 s
    3. typing   60 s, page view only: ~8 chars/s into the second block
    4. idle     30 s
  No OS keystrokes: each app types through its own text-input path (GPUI: the input's
  replace_text_in_range, which platform typing and IME use; Tauri: document.execCommand
  'insertText', which fires the same beforeinput/input events as typing). Nothing can reach
  another window, and the app does not need to be in the foreground.
  Writes spike/results/ui-<app>-<view>.json.
#>
param(
  [ValidateSet('gpui', 'tauri')] [string]$App = 'gpui',
  [ValidateSet('page', 'table')] [string]$View = 'page',
  [string]$Url = '',
  [int]$SettleSeconds = 10,
  [int]$IdleSeconds = 60,
  [int]$TypeSeconds = 60,
  [int]$AfterSeconds = 30
)
$ErrorActionPreference = 'Stop'
$spike = $PSScriptRoot
. (Join-Path $spike 'measure.ps1')
$results = Join-Path $spike 'results'
$data = Join-Path $spike '.data'
New-Item -ItemType Directory -Force $results, $data | Out-Null

$typing = $View -eq 'page'
$typeAfter = $SettleSeconds + $IdleSeconds
$dump = Join-Path $data "gpui-$View-dump.json"
if ($App -eq 'gpui') {
  $exe = Join-Path $spike 'gpui-editor\target\release\gpui-editor.exe'
  Remove-Item $dump -ErrorAction SilentlyContinue
  $argv = @('--view', $View)
  if ($typing) { $argv += @('--dump', $dump, '--autotype-after', $typeAfter, '--autotype-for', $TypeSeconds) }
  $proc = Start-Process -FilePath $exe -ArgumentList $argv -PassThru
} else {
  $exe = Join-Path $spike 'tauri-baseline\target\release\tauri-baseline.exe'
  if (-not $Url) { throw 'pass -Url for tauri' }
  $env:LEYRA_START_URL = $Url
  $env:LEYRA_FOCUS_EDITOR = if ($typing) { '1' } else { '' }
  $env:LEYRA_AUTOTYPE_AFTER = if ($typing) { "$typeAfter" } else { '' }
  $env:LEYRA_AUTOTYPE_FOR = if ($typing) { "$TypeSeconds" } else { '' }
  # dev seed account from packages/db/seeds/seed.ts (local backend only)
  $env:LEYRA_LOGIN_EMAIL = 'demo@leyra.dev'
  $env:LEYRA_LOGIN_PASSWORD = 'leyra-demo'
  $proc = Start-Process -FilePath $exe -PassThru
}
$started = Get-Date
Write-Host "$App ($View) pid $($proc.Id); settling $SettleSeconds s..."
Start-Sleep -Seconds $SettleSeconds

Write-Host "idle $IdleSeconds s..."
$idle = Measure-Tree -RootPid $proc.Id -Seconds $IdleSeconds

$typingStats = $null
if ($typing) {
  # wait for the app's own schedule to start typing, then measure exactly that window
  $wait = $typeAfter - ((Get-Date) - $started).TotalSeconds
  if ($wait -gt 0) { Start-Sleep -Milliseconds ([int]($wait * 1000)) }
  Write-Host "typing $TypeSeconds s..."
  $typingStats = Measure-Tree -RootPid $proc.Id -Seconds $TypeSeconds
}

Write-Host "idle after $AfterSeconds s..."
$after = Measure-Tree -RootPid $proc.Id -Seconds $AfterSeconds

$summary = [ordered]@{
  app        = $App
  view       = $View
  measuredAt = (Get-Date).ToString('s')
  idle       = $idle
  typing     = $typingStats
  idleAfter  = $after
  exeMB      = [Math]::Round((Get-Item $exe).Length / 1MB, 2)
}
Stop-Process -Id $proc.Id -ErrorAction SilentlyContinue
$needle = 'leyra typing test leyra typing test'
if ($typing -and $App -eq 'gpui' -and (Test-Path $dump)) {
  $d = Get-Content $dump -Raw | ConvertFrom-Json
  $summary.typedTextLanded = (($d.blocks | ForEach-Object { $_.props.text }) -join "`n").Contains($needle)
}
if ($typing -and $App -eq 'tauri') {
  # what the SvelteKit app actually synced to the backend
  Start-Sleep -Seconds 4
  $pageId = ($Url -split '/p/')[1]
  $login = Invoke-RestMethod -Method Post -Uri 'http://localhost:3000/api/v1/auth/login' -ContentType 'application/json' `
    -Headers @{ 'x-leyra-client' = 'spike' } -Body (@{ email = 'demo@leyra.dev'; password = 'leyra-demo' } | ConvertTo-Json)
  $blocks = Invoke-RestMethod -Uri "http://localhost:3000/api/v1/pages/$pageId/blocks" -Headers @{ Authorization = "Bearer $($login.token)" }
  # the endpoint returns a bare array of blocks (or {blocks}); avoid PowerShell member enumeration
  $list = if ($blocks -is [array]) { $blocks } else { $blocks.blocks }
  $summary.typedTextLanded = (($list | ForEach-Object { $_.props.text }) -join "`n").Contains($needle)
}
$json = $summary | ConvertTo-Json -Depth 6
$json | Set-Content (Join-Path $results "ui-$App-$View.json")
$json
