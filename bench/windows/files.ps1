# E2 / E4 / E5: file scan cost by size and extension, when the scan happens, and concurrency.
param([string]$Out = 'out/files', [int]$RoundsE2 = 2)
. "$PSScriptRoot/lib.ps1"
New-Item -ItemType Directory -Force $Out | Out-Null
$base = Join-Path $env:RUNNER_TEMP 'files'
New-Item -ItemType Directory -Force $base | Out-Null
[Bench]::InitData(66)
$result = [ordered]@{ experiment = 'E2/E4/E5'; state = Get-DefState }

# ---- E2 + E4 ---------------------------------------------------------------
# Cells. A: Defender off throughout (control). B: on while writing; open right after close (OnClose or next-open question).
# C: written with Defender off, then turned on, so the first open is the first time the engine sees the file.
$sizes = @(1KB, 4KB, 16KB, 64KB, 256KB, 1MB, 4MB, 16MB, 64MB)
$exts = @('.pack', '.idx', '', '.exe')
# Files per round for each size. Sizes of 16 MB and up only use .pack to keep the data volume down.
$perRound = @(6, 6, 6, 6, 6, 3, 3, 2, 1)   # parallel to $sizes
$plan = for ($k = 0; $k -lt $sizes.Count; $k++) { foreach ($e in $exts) {
    if ($sizes[$k] -ge 16MB -and $e -ne '.pack') { continue }
    foreach ($i in 1..$perRound[$k]) { [pscustomobject]@{ size = $sizes[$k]; ext = $e } } } }
$rows = [Collections.Generic.List[object]]::new()
$slice = 0
function Invoke-Cell([string]$cell, [int]$round) {
  $dir = Join-Path $base "$cell-$round"
  New-Item -ItemType Directory -Force $dir | Out-Null
  $files = @()
  $n = 0
  foreach ($p in $plan) {
    $path = Join-Path $dir ("f{0}{1}" -f $n++, $p.ext)
    $script:slice++
    $w = [Bench]::WriteFile($path, $p.size, $script:slice)
    $o1 = $null; $o2 = $null
    if ($cell -ne 'C') { $o1 = [Bench]::OpenFile($path, $true); $o2 = [Bench]::OpenFile($path, $true) }
    $files += [pscustomobject]@{ path = $path; p = $p; w = $w; o1 = $o1; o2 = $o2; seq = $n }
  }
  if ($cell -eq 'C') {
    Require-Level 'L1'
    foreach ($f in $files) { $f.o1 = [Bench]::OpenFile($f.path, $true); $f.o2 = [Bench]::OpenFile($f.path, $true) }
  }
  foreach ($f in $files) {
    $rows.Add([pscustomobject]@{ cell = $cell; round = $round; seq = $f.seq; size = $f.p.size; ext = $f.p.ext
        write_ns = $f.w[0]; close_ns = $f.w[1]; open1_ns = $f.o1[0]; read1_ns = $f.o1[1]; open2_ns = $f.o2[0]; read2_ns = $f.o2[1] })
  }
  Remove-Item -Recurse -Force $dir
}
function Enter-Cell([string]$cell) {
  # A and C write with Defender off; B writes with it on.
  if ($cell -eq 'B') { Require-Level 'L1' } else { Require-Level 'off' }
}
$cellOrder = 'A', 'B', 'C'
for ($round = 1; $round -le $RoundsE2; $round++) {
  $order = if ($round % 2) { $cellOrder } else { $cellOrder[2..0] }
  foreach ($cell in $order) { Enter-Cell $cell; Invoke-Cell $cell $round }
}
Require-Level 'off'

$e2 = @()
foreach ($cell in 'A', 'B', 'C') {
  foreach ($s in $sizes) {
    foreach ($e in $exts) {
      $r = @($rows | Where-Object { $_.cell -eq $cell -and $_.size -eq $s -and $_.ext -eq $e } | Sort-Object round, seq)
      if (-not $r.Count) { continue }
      $e2 += [ordered]@{ cell = $cell; size = $s; ext = $e
        write = Summarize @($r | ForEach-Object { [double]$_.write_ns })
        close = Summarize @($r | ForEach-Object { [double]$_.close_ns })
        open1 = Summarize @($r | ForEach-Object { [double]$_.open1_ns })
        read1 = Summarize @($r | ForEach-Object { [double]$_.read1_ns })
        open2 = Summarize @($r | ForEach-Object { [double]$_.open2_ns }) }
    }
  }
}
$result.e2_cells = $e2

# Regressions: time_ms = a + MB * slope. C open1 is a first scan with no OnClose; B close is the scan on close.
function Fit-Cell([string]$cell, [string]$col, $filter) {
  $r = @($rows | Where-Object { $_.cell -eq $cell } | Where-Object $filter)
  if ($r.Count -lt 3) { return $null }
  $x = @($r | ForEach-Object { [double]$_.size / 1MB })
  $y = @($r | ForEach-Object { [double]$_."$col" / 1e6 })
  $f = Fit-Line $x $y
  if ($f) { $f.mbps = if ($f.slope -gt 0) { [Math]::Round(1000 / $f.slope, 1) } else { $null } }
  $f
}
$result.fits = [ordered]@{
  C_open1_all = Fit-Cell 'C' 'open1_ns' { $true }
  C_open1_by_ext = [ordered]@{}
  B_close_all = Fit-Cell 'B' 'close_ns' { $true }
  B_close_by_ext = [ordered]@{}
  A_open1_all = Fit-Cell 'A' 'open1_ns' { $true }
  A_close_all = Fit-Cell 'A' 'close_ns' { $true }
  C_read1_all = Fit-Cell 'C' 'read1_ns' { $true }
  B_open1_all = Fit-Cell 'B' 'open1_ns' { $true }
}
foreach ($e in $exts) {
  $f = { $_.ext -eq $e }.GetNewClosure()
  $result.fits.C_open1_by_ext[$(if ($e) { $e } else { 'none' })] = Fit-Cell 'C' 'open1_ns' $f
  $result.fits.B_close_by_ext[$(if ($e) { $e } else { 'none' })] = Fit-Cell 'B' 'close_ns' $f
}
# Re-open (second open) medians: req_fixed_us when every earlier scan is cached.
$result.reopen_us = [ordered]@{}
foreach ($cell in 'A', 'B', 'C') {
  $v = @($rows | Where-Object { $_.cell -eq $cell -and $_.size -le 64KB } | ForEach-Object { [double]$_.open2_ns / 1e3 })
  $result.reopen_us[$cell] = [ordered]@{ n = $v.Count; median_us = [Math]::Round((Get-Median $v), 1); p90_us = [Math]::Round((Get-P90 $v), 1) }
}

$md = "### E2/E4: per-size medians (ms), cells A=off, B=on written with Defender on, C=on first seen at open`n`n| size | ext | cell | n | write | close (first / median) | open1 first / median | open2 median |`n| ---: | --- | --- | ---: | ---: | --- | --- | ---: |`n"
foreach ($c in $e2 | Where-Object { $_.ext -in '.pack', '.exe' -and $_.size -in 1KB, 64KB, 4MB, 64MB }) {
  $md += "| $($c.size) | $($c.ext) | $($c.cell) | $($c.close.n) | $(Fmt $c.write.all_median_ms) | $(Fmt $c.close.first_ms) / $(Fmt $c.close.all_median_ms) | $(Fmt $c.open1.first_ms) / $(Fmt $c.open1.all_median_ms) | $(Fmt $c.open2.all_median_ms) |`n"
}
$md += "`nFits (time_ms = a + MB x slope): C open1 a=$($result.fits.C_open1_all.intercept) ms, $($result.fits.C_open1_all.mbps) MB/s (n=$($result.fits.C_open1_all.n)); B close a=$($result.fits.B_close_all.intercept) ms, $($result.fits.B_close_all.mbps) MB/s`n"
Add-Summary $md

# ---- E2/E4 recorded pass: what does the engine log for B and C? ---------------
$rec = [ordered]@{}
$etl = Join-Path $base 'mp.etl'
$plan = @($plan | Where-Object { $_.size -le 4MB })   # keep the pass short
Require-Level 'L1'
$job = Start-Recorder $etl 60
Start-Sleep -Seconds 8
$rows.Clear()
Invoke-Cell 'B' 90
Require-Level 'off'; Invoke-Cell 'C' 91   # Invoke-Cell turns Defender on again for the opens
$r = Stop-Recorder $job $etl "$Out/e2-report.json"
$rec.recorder = $r
if ($r.ok) {
  $rec.scans = Get-ScanSummary "$Out/e2-report.json" "$base*"
  Add-Summary ("### E2/E4 recorded pass (sizes up to 4 MB; B-90 = written on, C-91 = written off then on)`n`n" +
    "scans on files below the test dir: $($rec.scans.path_match.n); " + (($rec.scans.path_match.by_reason | ForEach-Object { "$($_.reason) n=$($_.n) median=$($_.median_ms) ms" }) -join '; '))
} else { Add-Summary "### E2/E4 recorded pass`n`nNot measured: $($r.error)" }
$result.recorded = $rec

# ---- E5: concurrency -------------------------------------------------------
# Files are written with Defender off. Set X is opened with it off, set Y after turning it on (first scans).
$concLevels = 1, 2, 4, 8, 16
$e5 = @()
$nFiles = 64
for ($rep = 1; $rep -le 3; $rep++) {
  foreach ($c in (Rotate $concLevels $rep)) {
    Require-Level 'off'
    $dir = Join-Path $base "e5-$c-$rep"; New-Item -ItemType Directory -Force $dir | Out-Null
    $x = @(); $y = @()
    for ($i = 0; $i -lt $nFiles; $i++) {
      $script:slice++
      $px = Join-Path $dir "x$i.pack"; $py = Join-Path $dir "y$i.pack"
      [void][Bench]::WriteFile($px, 256KB, $script:slice); $script:slice++
      [void][Bench]::WriteFile($py, 256KB, $script:slice)
      $x += $px; $y += $py
    }
    $ox = [Bench]::OpenMany([string[]]$x, $c)
    Require-Level 'L1'
    $oy = [Bench]::OpenMany([string[]]$y, $c)
    $e5 += [pscustomobject]@{ threads = $c; rep = $rep
      off_wall_ms = $ox[-1] / 1e6; on_wall_ms = $oy[-1] / 1e6
      off_open_median_ms = (Get-Median @($ox[0..($nFiles - 1)] | ForEach-Object { [double]$_ / 1e6 }))
      on_open_median_ms = (Get-Median @($oy[0..($nFiles - 1)] | ForEach-Object { [double]$_ / 1e6 })) }
    Remove-Item -Recurse -Force $dir
  }
}
Require-Level 'off'
$e5s = foreach ($c in $concLevels) {
  $r = @($e5 | Where-Object { $_.threads -eq $c })
  [ordered]@{ threads = $c; reps = $r.Count; files_per_rep = $nFiles; file_kb = 256
    off_wall_median_ms = [Math]::Round((Get-Median @($r.off_wall_ms)), 2); on_wall_median_ms = [Math]::Round((Get-Median @($r.on_wall_ms)), 2)
    on_files_per_s = [Math]::Round($nFiles / ((Get-Median @($r.on_wall_ms)) / 1000), 1)
    off_open_median_ms = [Math]::Round((Get-Median @($r.off_open_median_ms)), 3); on_open_median_ms = [Math]::Round((Get-Median @($r.on_open_median_ms)), 3) }
}
$result.e5 = @($e5s); $result.e5_raw = $e5
$md = "### E5: concurrent first opens of 64 new 256 KB files (3 reps each)`n`n| threads | wall off ms | wall on ms | files/s on | per-open median off ms | per-open median on ms |`n| ---: | ---: | ---: | ---: | ---: | ---: |`n"
foreach ($s in $e5s) { $md += "| $($s.threads) | $(Fmt $s.off_wall_median_ms) | $(Fmt $s.on_wall_median_ms) | $(Fmt $s.on_files_per_s) | $(Fmt $s.off_open_median_ms) | $(Fmt $s.on_open_median_ms) |`n" }
Add-Summary $md
$result.unverified_levels = $script:Unverified
$result.rows = $rows
Save-Json $result "$Out/files.json"
