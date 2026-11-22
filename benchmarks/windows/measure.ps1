<#
.SYNOPSIS
  Measures memory, CPU and disk use of one or more launcher builds on Windows.

.DESCRIPTION
  Each build is launched against a throwaway profile (ASYAR_LIGHT_PROFILE=bench), its whole
  process tree is sampled every half second for -Seconds, and the median of -Runs runs is
  printed. Builds are alternated between runs so background noise is shared. One warm-up run
  per build is discarded.

.EXAMPLE
  ./measure.ps1 -Build @{ light = '..\..\asyar-launcher\target\release\asyar.exe' }
  ./measure.ps1 -Build @{ before = 'C:\old\asyar.exe'; after = 'C:\new\asyar.exe' } -Runs 5
#>
param(
  [Parameter(Mandatory)] [hashtable]$Build,
  [int]$Runs = 3,
  [int]$Seconds = 90,
  [string]$OutDir = (Join-Path $PSScriptRoot 'results')
)
$ErrorActionPreference = 'Stop'
New-Item -ItemType Directory -Force $OutDir | Out-Null
foreach ($name in $Build.Keys) {
  if (-not (Test-Path $Build[$name])) { throw "missing build '$name': $($Build[$name])" }
}

$env:ASYAR_LIGHT_PROFILE = 'bench'
$benchProfile = Join-Path $env:APPDATA 'org.asyar.light.bench'
if (Test-Path $benchProfile) { Remove-Item -Recurse -Force $benchProfile }

$sampler = Join-Path $PSScriptRoot 'sample-process-tree.ps1'
$names = @($Build.Keys | Sort-Object)
foreach ($name in $names) {
  & $sampler -Exe $Build[$name] -Variant $name -OutFile (Join-Path $OutDir "warmup-$name.json") -Seconds 30 | Out-Null
}
for ($i = 1; $i -le $Runs; $i++) {
  # Rotate which build goes first on each run.
  $k = ($i - 1) % $names.Count
  $order = @($names[$k..($names.Count - 1)])
  if ($k -gt 0) { $order += @($names[0..($k - 1)]) }
  foreach ($name in $order) {
    & $sampler -Exe $Build[$name] -Variant $name -OutFile (Join-Path $OutDir "run$i-$name.json") -Seconds $Seconds
  }
}

function Get-Median([double[]]$values) {
  $sorted = $values | Sort-Object
  $n = $sorted.Count
  if ($n % 2) { $sorted[($n - 1) / 2] } else { ($sorted[$n / 2 - 1] + $sorted[$n / 2]) / 2 }
}

$rows = foreach ($name in $names) {
  $runData = Get-ChildItem $OutDir -Filter "run*-$name.json" | ForEach-Object {
    $s = (Get-Content $_.FullName -Raw | ConvertFrom-Json).samples
    $last = $s[-1]
    # Startup: the first 30 s (or first third of a shorter run). Idle: the last third.
    $startupEnd = [math]::Min(30, $last.t / 3)
    $at30 = $s | Sort-Object { [math]::Abs($_.t - $startupEnd) } | Select-Object -First 1
    $at60 = $s | Sort-Object { [math]::Abs($_.t - $last.t * 2 / 3) } | Select-Object -First 1
    [pscustomobject]@{
      startupCpu = $at30.cpuSeconds
      idleCpuPct = 100 * ($last.cpuSeconds - $at60.cpuSeconds) / ($last.t - $at60.t)
      privateMB  = $last.privateMB
      workingMB  = $last.workingSetMB
      readMB     = $last.readMB
      processes  = $last.processes
    }
  }
  [pscustomobject]@{
    Build             = $name
    'Startup CPU (s)' = [math]::Round((Get-Median $runData.startupCpu), 2)
    'Idle CPU (%)'    = [math]::Round((Get-Median $runData.idleCpuPct), 3)
    'Private MB'      = [math]::Round((Get-Median $runData.privateMB), 1)
    'Working set MB'  = [math]::Round((Get-Median $runData.workingMB), 1)
    'Disk read MB'    = [math]::Round((Get-Median $runData.readMB), 2)
    Processes         = Get-Median $runData.processes
  }
}
$rows | Format-Table -AutoSize
$rows | ConvertTo-Json | Out-File (Join-Path $OutDir 'summary.json') -Encoding utf8
