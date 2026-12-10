# E3 / E6 and the gitd-probe runs: image trust and executable launch cost.
param([string]$Probe, [string]$Out = 'out/exec', [int]$N3 = 31, [int]$N6 = 100)
. "$PSScriptRoot/lib.ps1"
New-Item -ItemType Directory -Force $Out | Out-Null
$base = Join-Path $env:RUNNER_TEMP 'exec'; New-Item -ItemType Directory -Force $base | Out-Null
$git = Get-RealGit
$conds = 'off', 'L1', 'L3', 'L6'
$result = [ordered]@{ experiment = 'E3/E6/probe'; state = Get-DefState; git = $git; probe_exe = $Probe }
$sig = Get-AuthenticodeSignature $git
$result.git_signature = [string]$sig.Status
$psig = Get-AuthenticodeSignature $Probe
$result.probe_signature = [string]$psig.Status

function Time-Run([string]$exe, [string[]]$a) {
  $o = $null
  $r = [Bench]::Run($exe, $a, $base, $null, [ref]$o)
  if ($r[1] -ne 0) { throw "$exe exit $($r[1])" }
  [double]$r[0]
}
# A copy with 8 extra bytes so that its hash has never been seen. The copy itself is timed too.
function New-Changed([string]$name) {
  $path = Join-Path $base $name
  $t0 = [Diagnostics.Stopwatch]::GetTimestamp()
  Copy-Item $Probe $path
  $fs = [IO.File]::Open($path, 'Append'); $b = [byte[]]::new(8); [Random]::Shared.NextBytes($b); $fs.Write($b, 0, 8); $fs.Dispose()
  $t1 = [Diagnostics.Stopwatch]::GetTimestamp()
  $path, ([double]($t1 - $t0) * 1e9 / [Diagnostics.Stopwatch]::Frequency)
}

# ---- E3 -----------------------------------------------------------------------
$e3 = @{}
foreach ($c in $conds) { $e3[$c] = [ordered]@{ signed = @(); fresh_first_now = @(); fresh_first_after2s = @(); fresh_repeat = @(); copy = @() } }
$seq = 0
for ($round = 1; $round -le 2; $round++) {
  foreach ($cond in (Rotate $conds $round)) {
    Require-Level $cond
    for ($i = 0; $i -lt [Math]::Ceiling($N3 / 2); $i++) {
      $e3[$cond].signed += Time-Run $git @('--version')
      $seq++
      $path, $copyNs = New-Changed "e3-$seq.exe"
      $e3[$cond].copy += $copyNs
      $delayed = ($i % 2) -eq 1
      if ($delayed) { Start-Sleep -Seconds 2; $e3[$cond].fresh_first_after2s += Time-Run $path @('--noop') }
      else { $e3[$cond].fresh_first_now += Time-Run $path @('--noop') }
      1..4 | ForEach-Object { $e3[$cond].fresh_repeat += Time-Run $path @('--noop') }
      Remove-Item $path
    }
  }
}
Require-Level 'off'
$result.e3 = foreach ($c in $conds) {
  $d = $e3[$c]
  [ordered]@{ cond = $c; signed_git_version = Summarize $d.signed; unsigned_fresh_first_immediate = Summarize $d.fresh_first_now
    unsigned_fresh_first_after_2s = Summarize $d.fresh_first_after2s; unsigned_repeat_runs_2_to_5 = Summarize $d.fresh_repeat; copy_write = Summarize $d.copy }
}
$md = "### E3: launch wall time (ms). 'fresh' = copy with 8 changed bytes, unsigned (signature: $($result.probe_signature))`n`n| cond | signed git --version median (n) | fresh first, immediate median (n) | fresh first, after 2 s median (n) | repeats of same copy median (n) | copy+write median |`n| --- | --- | --- | --- | --- | ---: |`n"
foreach ($c in $result.e3) {
  $md += "| $($c.cond) | $(Fmt $c.signed_git_version.all_median_ms) ($($c.signed_git_version.n)) | $(Fmt $c.unsigned_fresh_first_immediate.all_median_ms) ($($c.unsigned_fresh_first_immediate.n)) | $(Fmt $c.unsigned_fresh_first_after_2s.all_median_ms) ($($c.unsigned_fresh_first_after_2s.n)) | $(Fmt $c.unsigned_repeat_runs_2_to_5.all_median_ms) ($($c.unsigned_repeat_runs_2_to_5.n)) | $(Fmt $c.copy_write.all_median_ms) |`n"
}
Add-Summary $md

# ---- E6: a cached small exe, wall time and MsMpEng CPU --------------------------
$warm = Join-Path $base 'warm.exe'
Copy-Item $Probe $warm
1..5 | ForEach-Object { [void](Time-Run $warm @('--noop')) }
$e6 = @{}
foreach ($c in $conds) { $e6[$c] = [ordered]@{ ns = @(); cpu100ns = 0L; launches = 0; wall_ms = 0.0 } }
for ($round = 1; $round -le 2; $round++) {
  foreach ($cond in (Rotate $conds $round)) {
    Require-Level $cond
    1..3 | ForEach-Object { [void](Time-Run $warm @('--noop')) }
    $c0 = Get-MsMpEngCpu
    $w0 = [Diagnostics.Stopwatch]::StartNew()
    for ($i = 0; $i -lt $N6; $i++) { $e6[$cond].ns += Time-Run $warm @('--noop') }
    $w0.Stop()
    $c1 = Get-MsMpEngCpu
    $e6[$cond].cpu100ns += ($c1 - $c0); $e6[$cond].launches += $N6; $e6[$cond].wall_ms += $w0.Elapsed.TotalMilliseconds
  }
}
Require-Level 'off'
$offMed = Get-Median @($e6['off'].ns | ForEach-Object { $_ / 1e6 })
$result.e6 = foreach ($c in $conds) {
  $d = $e6[$c]; $med = Get-Median @($d.ns | ForEach-Object { $_ / 1e6 })
  [ordered]@{ cond = $c; launches = $d.launches; wall = Summarize $d.ns; wall_minus_off_median_ms = [Math]::Round($med - $offMed, 3)
    msmpeng_cpu_ms_total = [Math]::Round($d.cpu100ns / 1e4, 1); msmpeng_cpu_ms_per_launch = [Math]::Round($d.cpu100ns / 1e4 / $d.launches, 3)
    elapsed_wall_s = [Math]::Round($d.wall_ms / 1000, 2) }
}
$md = "### E6: cached exe, $($N6*2) launches per condition`n`n| cond | median ms | first ms | p90 ms | median minus off | MsMpEng CPU ms per launch (all CPU on the machine's MsMpEng, includes background) |`n| --- | ---: | ---: | ---: | ---: | ---: |`n"
foreach ($c in $result.e6) { $md += "| $($c.cond) | $(Fmt $c.wall.all_median_ms) | $(Fmt $c.wall.first_ms) | $(Fmt $c.wall.p90_ms) | $(Fmt $c.wall_minus_off_median_ms) | $(Fmt $c.msmpeng_cpu_ms_per_launch) |`n" }
Add-Summary $md

# ---- recorded pass: scans of the exe launches (E3/E6) ---------------------------
Require-Level 'L1'
$etl = Join-Path $base 'mp.etl'
$job = Start-Recorder $etl 45
Start-Sleep -Seconds 8
for ($i = 0; $i -lt 8; $i++) {
  $path, $_n = New-Changed "rec-$i.exe"
  1..3 | ForEach-Object { [void](Time-Run $path @('--noop')) }
}
1..50 | ForEach-Object { [void](Time-Run $warm @('--noop')) }
1..10 | ForEach-Object { [void](Time-Run $git @('--version')) }
$r = Stop-Recorder $job $etl "$Out/exec-report.json"
$result.recorded = [ordered]@{ recorder = $r }
if ($r.ok) {
  $result.recorded.scans = Get-ScanSummary "$Out/exec-report.json" "$base*"
  Add-Summary ("### E3/E6 recorded pass (L1): 8 fresh exe x 4 launches, 50 warm launches, 10 git --version`n`n" +
    "scans on files below the test dir: $($result.recorded.scans.path_match.n); " + (($result.recorded.scans.path_match.by_reason | ForEach-Object { "$($_.reason) n=$($_.n) median=$($_.median_ms) ms" }) -join '; '))
} else { Add-Summary "### E3/E6 recorded pass`n`nNot measured: $($r.error)" }
Require-Level 'off'

# ---- gitd-probe on and off --------------------------------------------------------
$result.probe_runs = @()
foreach ($c in 'off', 'L1', 'L3', 'off', 'L1') {
  Require-Level $c
  $dir = Join-Path $base "probe-$c"; New-Item -ItemType Directory -Force $dir | Out-Null
  $json = "$Out/gitd-probe-$c-$($result.probe_runs.Count).json"
  $sw = [Diagnostics.Stopwatch]::StartNew()
  & $Probe --dir $dir --out $json
  $sw.Stop()
  $result.probe_runs += [ordered]@{ cond = $c; file = (Split-Path $json -Leaf); exit = $LASTEXITCODE; seconds = [Math]::Round($sw.Elapsed.TotalSeconds, 1) }
  Remove-Item -Recurse -Force $dir
}
Require-Level 'off'
Add-Summary ("### gitd-probe runs`n`n" + (($result.probe_runs | ForEach-Object { "$($_.cond): exit $($_.exit), $($_.seconds) s ($($_.file))" }) -join "`n`n"))
$result.unverified_levels = $script:Unverified
Save-Json $result "$Out/exec.json"
