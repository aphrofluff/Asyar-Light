param(
  [Parameter(Mandatory)] [string]$Exe,
  [Parameter(Mandatory)] [string]$Variant,
  [Parameter(Mandatory)] [string]$OutFile,
  [int]$Seconds = 90,
  [int]$IntervalMs = 500,
  [string]$ExeArgs = ''
)
$ErrorActionPreference = 'Stop'

function Get-Tree([int]$rootId) {
  $all = Get-CimInstance Win32_Process -Property ProcessId,ParentProcessId,Name,WorkingSetSize,PrivatePageCount,KernelModeTime,UserModeTime,ThreadCount,HandleCount,ReadTransferCount,WriteTransferCount
  $byParent = @{}
  foreach ($p in $all) {
    $k = [int]$p.ParentProcessId
    if (-not $byParent.ContainsKey($k)) { $byParent[$k] = New-Object System.Collections.ArrayList }
    [void]$byParent[$k].Add($p)
  }
  $result = New-Object System.Collections.ArrayList
  $root = $all | Where-Object { $_.ProcessId -eq $rootId }
  if (-not $root) { return $result }
  $queue = New-Object System.Collections.Queue
  $queue.Enqueue($root)
  while ($queue.Count -gt 0) {
    $cur = $queue.Dequeue()
    [void]$result.Add($cur)
    $kids = $byParent[[int]$cur.ProcessId]
    if ($kids) { foreach ($c in $kids) { if ($c.ProcessId -ne $cur.ProcessId) { $queue.Enqueue($c) } } }
  }
  return $result
}

if ($ExeArgs) { $proc = Start-Process -FilePath $Exe -ArgumentList $ExeArgs -PassThru } else { $proc = Start-Process -FilePath $Exe -PassThru }
$sw = [System.Diagnostics.Stopwatch]::StartNew()
# Highest cumulative counters seen per pid, so processes that exit mid-run still count.
$cpuByPid = @{}; $readByPid = @{}; $writeByPid = @{}
$samples = New-Object System.Collections.ArrayList
while ($sw.Elapsed.TotalSeconds -lt $Seconds) {
  $t = $sw.Elapsed.TotalSeconds
  # @() keeps a one-process tree an array so .Count works.
  $tree = @(Get-Tree $proc.Id)
  if ($tree.Count -eq 0) { break }
  $ws = 0; $priv = 0; $threads = 0; $handles = 0; $webviews = 0
  foreach ($p in $tree) {
    $ws += [double]$p.WorkingSetSize; $priv += [double]$p.PrivatePageCount
    $threads += [int]$p.ThreadCount; $handles += [int]$p.HandleCount
    if ($p.Name -like 'msedgewebview2*') { $webviews++ }
    $cpu = ([double]$p.KernelModeTime + [double]$p.UserModeTime) / 1e7
    $id = [int]$p.ProcessId
    if (-not $cpuByPid.ContainsKey($id) -or $cpuByPid[$id] -lt $cpu) { $cpuByPid[$id] = $cpu }
    $readByPid[$id] = [double]$p.ReadTransferCount; $writeByPid[$id] = [double]$p.WriteTransferCount
  }
  $cpuTotal = 0; foreach ($v in $cpuByPid.Values) { $cpuTotal += $v }
  $rd = 0; foreach ($v in $readByPid.Values) { $rd += $v }
  $wr = 0; foreach ($v in $writeByPid.Values) { $wr += $v }
  [void]$samples.Add([ordered]@{
    t = [math]::Round($t, 2); workingSetMB = [math]::Round($ws / 1MB, 1); privateMB = [math]::Round($priv / 1MB, 1)
    cpuSeconds = [math]::Round($cpuTotal, 3); threads = $threads; handles = $handles
    processes = $tree.Count; webviewProcesses = $webviews
    readMB = [math]::Round($rd / 1MB, 2); writeMB = [math]::Round($wr / 1MB, 2)
  })
  $sleep = $IntervalMs - (($sw.Elapsed.TotalSeconds - $t) * 1000)
  if ($sleep -gt 0) { Start-Sleep -Milliseconds ([int]$sleep) }
}
$alive = -not $proc.HasExited
if ($alive) { try { & taskkill.exe /PID $proc.Id /T /F 2>&1 | Out-Null } catch {} }
Start-Sleep -Seconds 3
[ordered]@{ variant = $Variant; exe = $Exe; aliveAtEnd = $alive; samples = $samples } |
  ConvertTo-Json -Depth 5 -Compress | Out-File -FilePath $OutFile -Encoding utf8
Write-Output "$Variant -> $OutFile ($($samples.Count) samples, alive=$alive)"
