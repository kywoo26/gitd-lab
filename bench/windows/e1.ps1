# E1: does the harness's trace2 log file explain the +18..26 ms (R11 2.3)?
# git rev-parse / log / status (and a few submodule status) with trace2 (a) on, truncating the log first like
# gitd-bench, (b) off, (c) on, appending. Defender off / L1 / L3 take turns round by round.
param([string]$Repo, [string]$Out = 'out/e1', [int]$Rounds = 31, [int]$SubmoduleRounds = 11)
. "$PSScriptRoot/lib.ps1"
New-Item -ItemType Directory -Force $Out | Out-Null
$git = Get-RealGit
$tmp = Join-Path $env:RUNNER_TEMP 'e1'; New-Item -ItemType Directory -Force $tmp | Out-Null
$cfg = (New-Item -Force "$tmp\empty.gitconfig").FullName
$trace = "$tmp\trace.json"
$cmds = [ordered]@{
  'rev-parse' = @('rev-parse', 'HEAD')
  log = @('log', '-n', '20', '--format=%H%x09%s')
  status = @('status', '--porcelain=v2', '-b')
  submodule = @('submodule', 'status')
}
$variants = 'a_trace_truncate', 'b_no_trace', 'c_trace_append'
$conds = 'off', 'L1', 'L3'
$baseEnv = @("GIT_CONFIG_GLOBAL=$cfg", 'GIT_PAGER=cat', 'GIT_OPTIONAL_LOCKS=0', 'GIT_TRACE2_EVENT')
$sha = [Security.Cryptography.SHA256]::Create()

function Invoke-Git([string]$cmd, [string]$variant) {
  $e = @($baseEnv)
  if ($variant -ne 'b_no_trace') {
    $e += "GIT_TRACE2_EVENT=$trace"
    if ($variant -eq 'a_trace_truncate') { [IO.File]::WriteAllBytes($trace, [byte[]]@()) }
  }
  $o = $null
  $r = [Bench]::Run($git, [string[]]$cmds[$cmd], $Repo, [string[]]$e, [ref]$o)
  $h = [Convert]::ToHexString($sha.ComputeHash([Text.Encoding]::UTF8.GetBytes($o)))
  [pscustomobject]@{ ns = $r[0]; exit = $r[1]; hash = $h }
}

$st = Get-DefState
$samples = [Collections.Generic.List[object]]::new()
$Unverified = @()
for ($round = 1; $round -le $Rounds; $round++) {
  foreach ($cond in (Rotate $conds $round)) {
    Require-Level $cond
    foreach ($cmd in $cmds.Keys) {
      if ($cmd -eq 'submodule' -and $round -gt $SubmoduleRounds) { continue }
      foreach ($v in (Rotate $variants $round)) {
        $x = Invoke-Git $cmd $v
        $samples.Add([pscustomobject]@{ cmd = $cmd; cond = $cond; variant = $v; round = $round; ns = $x.ns; exit = $x.exit; hash = $x.hash })
      }
    }
  }
}

# Output must match across every variant and condition, otherwise that command's numbers are discarded.
$result = [ordered]@{ experiment = 'E1'; git = $git; repo = $Repo; rounds = $Rounds; state = $st; cells = @(); deltas = @(); invalid = @() }
foreach ($cmd in $cmds.Keys) {
  $c = @($samples | Where-Object { $_.cmd -eq $cmd })
  if (@($c.hash | Sort-Object -Unique).Count -ne 1 -or @($c | Where-Object { $_.exit -ne 0 }).Count) { $result.invalid += $cmd; continue }
  foreach ($cond in $conds) {
    $med = @{}
    foreach ($v in $variants) {
      $ns = @($c | Where-Object { $_.cond -eq $cond -and $_.variant -eq $v } | ForEach-Object { [double]$_.ns })
      $s = Summarize $ns
      $result.cells += [ordered]@{ cmd = $cmd; cond = $cond; variant = $v } + $s
      $med[$v] = $s.rep_median_ms
    }
    $result.deltas += [ordered]@{ cmd = $cmd; cond = $cond; a_minus_b_ms = [Math]::Round($med.a_trace_truncate - $med.b_no_trace, 3)
      c_minus_b_ms = [Math]::Round($med.c_trace_append - $med.b_no_trace, 3) }
  }
  # Defender cost without trace2: the P1 base for a process.
  foreach ($cond in 'L1', 'L3') {
    $on = Get-Median @($c | Where-Object { $_.cond -eq $cond -and $_.variant -eq 'b_no_trace' } | ForEach-Object { [double]$_.ns / 1e6 })
    $off = Get-Median @($c | Where-Object { $_.cond -eq 'off' -and $_.variant -eq 'b_no_trace' } | ForEach-Object { [double]$_.ns / 1e6 })
    $result.deltas += [ordered]@{ cmd = $cmd; cond = $cond; kind = 'defender_minus_off_without_trace_ms'; value = [Math]::Round($on - $off, 3) }
  }
}
$result.unverified_levels = $script:Unverified
$result.samples = $samples
Save-Json $result "$Out/e1.json"

$md = "### E1: trace2 log vs Defender (median ms of repeats, n=$Rounds rounds)`n`n| cmd | cond | a trace+truncate | b no trace | c trace+append | a-b | c-b | first a/b/c |`n| --- | --- | ---: | ---: | ---: | ---: | ---: | --- |`n"
foreach ($cmd in $cmds.Keys) {
  if ($result.invalid -contains $cmd) { $md += "| $cmd | | output mismatch, discarded | | | | | |`n"; continue }
  foreach ($cond in $conds) {
    $a = $result.cells | Where-Object { $_.cmd -eq $cmd -and $_.cond -eq $cond }
    $d = $result.deltas | Where-Object { $_.cmd -eq $cmd -and $_.cond -eq $cond -and $_.a_minus_b_ms -ne $null }
    $md += "| $cmd | $cond | $(Fmt $a[0].rep_median_ms) | $(Fmt $a[1].rep_median_ms) | $(Fmt $a[2].rep_median_ms) | $(Fmt $d.a_minus_b_ms) | $(Fmt $d.c_minus_b_ms) | $(Fmt $a[0].first_ms)/$(Fmt $a[1].first_ms)/$(Fmt $a[2].first_ms) |`n"
  }
}
Add-Summary $md

# Recorded pass: which files does the engine scan around a git run, and is the trace file among them?
Require-Level 'L1'
$rec = [ordered]@{}
$etl = Join-Path $tmp 'mp.etl'
$job = Start-Recorder $etl 50
Start-Sleep -Seconds 8
for ($i = 0; $i -lt 4; $i++) { foreach ($cmd in 'rev-parse', 'log', 'status') { foreach ($v in $variants) { [void](Invoke-Git $cmd $v) } } }
for ($i = 0; $i -lt 2; $i++) { foreach ($v in $variants) { [void](Invoke-Git 'submodule' $v) } }
$r = Stop-Recorder $job $etl "$Out/e1-report.json"
$rec.recorder = $r
if ($r.ok) {
  $rec.scans = Get-ScanSummary "$Out/e1-report.json" '*trace.json'
  $md2 = "### E1 recorded pass (L1, 4 rounds x 3 cmds x 3 variants, plus 2 rounds of submodule status): scans of the trace file`n`nrows matching trace.json: $($rec.scans.path_match.n) $(($rec.scans.path_match.by_reason | ForEach-Object { "$($_.reason) n=$($_.n) median=$($_.median_ms) ms" }) -join '; ')"
} else { $md2 = "### E1 recorded pass`n`nNot measured: $($r.error)" }
Add-Summary $md2
Save-Json $rec "$Out/e1-recorded.json"
