<#
  Phase 0 measurement helper: samples a process and all its descendants once a second.

  . .\spike\measure.ps1
  $s = Measure-Tree -RootPid 1234 -Seconds 30                    # fixed duration
  $s = Measure-Tree -RootPid 1234 -Until { $load.HasExited }     # until a condition holds

  Returns: samples, avg/peak working set and private bytes (MB, summed over the tree),
  CPU as % of one core over the window, and the number of processes in the tree.
  Private bytes is the number to compare: memory the app itself owns. Working set includes
  shared pages (DLLs, the shared WebView2 runtime) and moves with Windows trimming.
#>

function Get-TreePids([int]$RootPid) {
  # conhost.exe is the console window Windows attaches to console programs, not part of the app.
  $all = Get-CimInstance Win32_Process -Property ProcessId, ParentProcessId, Name | Where-Object { $_.Name -ne 'conhost.exe' }
  $children = @{}
  foreach ($p in $all) {
    $key = [int]$p.ParentProcessId
    if (-not $children.ContainsKey($key)) { $children[$key] = New-Object System.Collections.Generic.List[int] }
    $children[$key].Add([int]$p.ProcessId)
  }
  $result = New-Object System.Collections.Generic.List[int]
  $queue = New-Object System.Collections.Generic.Queue[int]
  $queue.Enqueue($RootPid)
  while ($queue.Count -gt 0) {
    $id = $queue.Dequeue()
    $result.Add($id)
    if ($children.ContainsKey($id)) { foreach ($c in $children[$id]) { $queue.Enqueue($c) } }
  }
  return $result
}

function Measure-Tree {
  param(
    [Parameter(Mandatory)] [int]$RootPid,
    [int]$Seconds = 0,
    [scriptblock]$Until = $null,
    [int[]]$ExtraPids = @()
  )
  $samples = @()
  $start = Get-Date
  $cpuStart = $null
  $cpuLast = 0.0
  $maxProcs = 0
  while ($true) {
    $pids = @(Get-TreePids $RootPid) + $ExtraPids
    $procs = @(foreach ($id in $pids) { Get-Process -Id $id -ErrorAction SilentlyContinue })
    if ($procs.Count -eq 0) { break }
    $maxProcs = [Math]::Max($maxProcs, $procs.Count)
    $ws = ($procs | Measure-Object -Property WorkingSet64 -Sum).Sum / 1MB
    $priv = ($procs | Measure-Object -Property PrivateMemorySize64 -Sum).Sum / 1MB
    $cpu = ($procs | ForEach-Object { $_.TotalProcessorTime.TotalSeconds } | Measure-Object -Sum).Sum
    if ($null -eq $cpuStart) { $cpuStart = $cpu }
    $cpuLast = $cpu
    $samples += [pscustomobject]@{ WorkingSetMB = $ws; PrivateMB = $priv }
    $elapsed = ((Get-Date) - $start).TotalSeconds
    if ($Seconds -gt 0 -and $elapsed -ge $Seconds) { break }
    if ($null -ne $Until -and (& $Until)) { break }
    Start-Sleep -Milliseconds 1000
  }
  $wall = ((Get-Date) - $start).TotalSeconds
  [pscustomobject]@{
    Samples        = $samples.Count
    WallSeconds    = [Math]::Round($wall, 1)
    Processes      = $maxProcs
    AvgPrivateMB   = [Math]::Round(($samples | Measure-Object PrivateMB -Average).Average, 1)
    PeakPrivateMB  = [Math]::Round(($samples | Measure-Object PrivateMB -Maximum).Maximum, 1)
    AvgWorkingSetMB  = [Math]::Round(($samples | Measure-Object WorkingSetMB -Average).Average, 1)
    PeakWorkingSetMB = [Math]::Round(($samples | Measure-Object WorkingSetMB -Maximum).Maximum, 1)
    CpuPctOneCore  = if ($wall -gt 0) { [Math]::Round(100 * ($cpuLast - $cpuStart) / $wall, 2) } else { 0 }
  }
}
