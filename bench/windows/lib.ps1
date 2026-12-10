# Shared helpers for the Defender calibration scripts. Dot-source this file.
$ErrorActionPreference = 'Stop'
$script:Here = $PSScriptRoot
Add-Type -Path (Join-Path $script:Here 'Bench.cs')

# --- statistics -------------------------------------------------------------
function Get-Median([double[]]$v) {
  if (-not $v -or $v.Count -eq 0) { return $null }
  $s = $v | Sort-Object
  $n = $s.Count
  if ($n % 2) { $s[($n - 1) / 2] } else { ($s[$n / 2 - 1] + $s[$n / 2]) / 2 }
}
function Get-P90([double[]]$v) {
  if (-not $v -or $v.Count -eq 0) { return $null }
  $s = $v | Sort-Object
  $s[[Math]::Min($s.Count - 1, [int][Math]::Ceiling(0.9 * $s.Count) - 1)]
}
# Samples are in ns. The summary is in ms: first sample, then the rest (repeats).
function Summarize([double[]]$ns) {
  if (-not $ns -or $ns.Count -eq 0) { return $null }
  $ms = $ns | ForEach-Object { $_ / 1e6 }
  $rest = @($ms | Select-Object -Skip 1)
  [ordered]@{
    n = $ms.Count; first_ms = [Math]::Round($ms[0], 3); rep_n = $rest.Count
    rep_median_ms = if ($rest.Count) { [Math]::Round((Get-Median $rest), 3) } else { $null }
    all_median_ms = [Math]::Round((Get-Median $ms), 3)
    p90_ms = [Math]::Round((Get-P90 $ms), 3)
    min_ms = [Math]::Round(($ms | Measure-Object -Minimum).Minimum, 3)
    max_ms = [Math]::Round(($ms | Measure-Object -Maximum).Maximum, 3)
  }
}

# --- output -----------------------------------------------------------------
function Save-Json($obj, [string]$path) {
  New-Item -ItemType Directory -Force (Split-Path $path) | Out-Null
  $obj | ConvertTo-Json -Depth 10 | Set-Content -Encoding utf8 $path
}
function Add-Summary([string]$text) {
  Write-Host $text
  if ($env:GITHUB_STEP_SUMMARY) { Add-Content -Encoding utf8 $env:GITHUB_STEP_SUMMARY $text }
}
function Fmt($v) { if ($null -eq $v) { '-' } else { '{0:N2}' -f $v } }

# --- Defender state and levels ----------------------------------------------
# Only Defender's own on/off and scan-level switches are touched (R11 6.1 L1-L3, L6).
# Cloud settings (MAPS, sample consent, BAFS, ASR) are never set.
function Get-DefState {
  $st = Get-MpComputerStatus
  $pf = Get-MpPreference
  [ordered]@{
    AMRunningMode = $st.AMRunningMode
    RealTimeProtectionEnabled = $st.RealTimeProtectionEnabled
    OnAccessProtectionEnabled = $st.OnAccessProtectionEnabled
    BehaviorMonitorEnabled = $st.BehaviorMonitorEnabled
    IoavProtectionEnabled = $st.IoavProtectionEnabled
    IsTamperProtected = $st.IsTamperProtected
    AMEngineVersion = $st.AMEngineVersion
    AMProductVersion = $st.AMProductVersion
    AntivirusSignatureVersion = $st.AntivirusSignatureVersion
    DisableRealtimeMonitoring = $pf.DisableRealtimeMonitoring
    DisableBehaviorMonitoring = $pf.DisableBehaviorMonitoring
    DisableIOAVProtection = $pf.DisableIOAVProtection
    DisableScriptScanning = $pf.DisableScriptScanning
    DisableArchiveScanning = $pf.DisableArchiveScanning
    RealTimeScanDirection = [string]$pf.RealTimeScanDirection
    EnableFileHashComputation = $pf.EnableFileHashComputation
    MAPSReporting = [string]$pf.MAPSReporting
    SubmitSamplesConsent = [string]$pf.SubmitSamplesConsent
    DisableBlockAtFirstSeen = $pf.DisableBlockAtFirstSeen
    ExclusionPath = @($pf.ExclusionPath)
    ImageVersion = $env:ImageVersion
    ImageOS = $env:ImageOS
    Cpus = [Environment]::ProcessorCount
  }
}

# Cumulative levels. 'off' is the runner image's state (realtime off).
$script:Levels = @{
  off = @{ rtm = $true;  bm = $true;  hash = $false }
  L1  = @{ rtm = $false; bm = $true;  hash = $false }
  L3  = @{ rtm = $false; bm = $false; hash = $false }
  L6  = @{ rtm = $false; bm = $false; hash = $true }
}
$script:ExclusionsRemoved = $false
function Set-Level([string]$name) {
  $l = $script:Levels[$name]
  if (-not $script:ExclusionsRemoved) {
    $ex = @((Get-MpPreference).ExclusionPath)
    if ($ex.Count) { Remove-MpPreference -ExclusionPath $ex }
    $script:ExclusionsRemoved = $true
  }
  Set-MpPreference -DisableRealtimeMonitoring $l.rtm -DisableBehaviorMonitoring $l.bm `
    -EnableFileHashComputation $l.hash -RealTimeScanDirection Both
  # Tamper Protection can make a set fail silently, so read it back.
  $ok = $false
  for ($i = 0; $i -lt 10 -and -not $ok; $i++) {
    Start-Sleep -Milliseconds 500
    $st = Get-MpComputerStatus
    $ok = ($st.RealTimeProtectionEnabled -eq (-not $l.rtm))
    if ($ok -and -not $l.rtm) { $ok = ($st.BehaviorMonitorEnabled -eq (-not $l.bm)) }
  }
  if (-not $ok) { Write-Host "::warning::level $name not verified" }
  Start-Sleep -Seconds 1
  $ok
}

# --- performance recorder ---------------------------------------------------
# Timed mode in a background job (R11 6.2). Returns the job; Stop-Recorder collects it.
function Start-Recorder([string]$etl, [int]$seconds) {
  Remove-Item $etl -ErrorAction SilentlyContinue
  Start-Job -ArgumentList $etl, $seconds -ScriptBlock {
    param($etl, $seconds)
    New-MpPerformanceRecording -RecordTo $etl -Seconds $seconds
  }
}
function Stop-Recorder($job, [string]$etl, [string]$jsonOut) {
  $res = [ordered]@{ ok = $false; error = $null }
  try {
    $job | Wait-Job | Out-Null
    $out = $job | Receive-Job -ErrorAction Continue 2>&1 | Out-String
    $res.job_state = $job.State; $res.job_output = $out
    if (-not (Test-Path $etl)) { throw "no etl produced (job $($job.State)): $out" }
    $r = Get-MpPerformanceReport -Path $etl -TopScans 200000 -TopFiles 200 -TopExtensions 50 -TopProcesses 50 -Overview -Raw
    $r | ConvertTo-Json -Depth 8 -Compress | Set-Content -Encoding utf8 $jsonOut
    $res.ok = $true
  } catch { $res.error = "$_" }
  Remove-Job $job -Force -ErrorAction SilentlyContinue
  $res
}

# MsMpEng CPU (100 ns units) via WMI, because the process itself is protected.
function Get-MsMpEngCpu {
  $p = Get-CimInstance Win32_Process -Filter "Name='MsMpEng.exe'"
  if ($p) { [int64]$p.KernelModeTime + [int64]$p.UserModeTime }
}

# --- helpers shared by the experiments ----------------------------------------
function Get-RealGit {
  $execPath = (git --exec-path).Trim()
  [IO.Path]::GetFullPath((Join-Path $execPath '..\..\bin\git.exe'))
}
# Rotate a list by n so that conditions and variants do not always run in the same order.
function Rotate($list, [int]$n) {
  $a = @($list); if ($a.Count -le 1) { return $a }
  $k = $n % $a.Count
  @($a[$k..($a.Count - 1)]) + @($a[0..($k - 1)] | Where-Object { $k -gt 0 })
}
# Least squares y = a + b x. Returns a, b and the sample count.
function Fit-Line([double[]]$x, [double[]]$y) {
  $n = $x.Count
  if ($n -lt 3) { return $null }
  $mx = ($x | Measure-Object -Average).Average; $my = ($y | Measure-Object -Average).Average
  $sxx = 0.0; $sxy = 0.0
  for ($i = 0; $i -lt $n; $i++) { $sxx += ($x[$i] - $mx) * ($x[$i] - $mx); $sxy += ($x[$i] - $mx) * ($y[$i] - $my) }
  if ($sxx -eq 0) { return $null }
  $b = $sxy / $sxx
  [ordered]@{ n = $n; intercept = [Math]::Round($my - $b * $mx, 4); slope = [Math]::Round($b, 6) }
}
# Group Get-MpPerformanceReport -Raw scans by image, reason, skip reason and extension.
# Durations are 100 ns units in the report; the table is in ms.
function Get-ScanSummary([string]$json, [string]$pathLike = '') {
  $r = Get-Content $json -Raw | ConvertFrom-Json
  $scans = @($r.TopScans)
  $rows = $scans | Group-Object { "$($_.Image)|$($_.Reason)|$($_.SkipReason)|$([IO.Path]::GetExtension($_.Path))" } | ForEach-Object {
    $d = @($_.Group | ForEach-Object { $_.Duration / 1e4 })
    $f = $_.Name -split '\|'
    [ordered]@{ image = $f[0]; reason = $f[1]; skip = $f[2]; ext = $f[3]; n = $d.Count
      median_ms = [Math]::Round((Get-Median $d), 3); sum_ms = [Math]::Round(($d | Measure-Object -Sum).Sum, 2) }
  } | Sort-Object { -$_.sum_ms }
  $special = $null
  if ($pathLike) {
    $m = @($scans | Where-Object { $_.Path -like $pathLike })
    $special = [ordered]@{ pattern = $pathLike; n = $m.Count
      by_reason = @($m | Group-Object Reason | ForEach-Object { $d = @($_.Group | ForEach-Object { $_.Duration / 1e4 })
        [ordered]@{ reason = $_.Name; n = $d.Count; median_ms = [Math]::Round((Get-Median $d), 3) } }) }
  }
  [ordered]@{ total_scans = $scans.Count; overview = $r.Overview; groups = @($rows | Select-Object -First 40); path_match = $special }
}
function Require-Level([string]$name) {
  if (-not (Set-Level $name)) { $script:Unverified += $name }
}
$script:Unverified = @()
