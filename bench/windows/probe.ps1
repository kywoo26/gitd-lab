# Step 1 and 3 of the issue: record state, then check that the performance recorder works non-interactively.
param([string]$Out = 'out')
. "$PSScriptRoot/lib.ps1"
New-Item -ItemType Directory -Force $Out | Out-Null
$res = [ordered]@{}
$res.state_before = Get-DefState
$res.wpr = [bool](Get-Command wpr.exe -ErrorAction SilentlyContinue)
$res.module = [bool](Get-Module -ListAvailable DefenderPerformance)
$res.pwsh = $PSVersionTable.PSVersion.ToString()
$res.level_L1_ok = Set-Level 'L1'
$res.state_L1 = Get-DefState
Add-Summary "### probe`nwpr=$($res.wpr) module=$($res.module) pwsh=$($res.pwsh) L1 verified=$($res.level_L1_ok)"

$dir = Join-Path $env:RUNNER_TEMP 'probe'; New-Item -ItemType Directory -Force $dir | Out-Null
$etl = Join-Path $dir 'mp.etl'
[Bench]::InitData(2)
$job = Start-Recorder $etl 25
Start-Sleep -Seconds 8   # let the session start
for ($i = 0; $i -lt 60; $i++) {
  $p = Join-Path $dir "f$i.pack"
  [void][Bench]::WriteFile($p, 100KB, $i)
  [void][Bench]::OpenFile($p, $true)
}
$res.recorder = Stop-Recorder $job $etl (Join-Path $Out 'probe-report.json')
Add-Summary "recorder ok=$($res.recorder.ok) error=$($res.recorder.error)"
if ($res.recorder.ok) {
  $r = Get-Content (Join-Path $Out 'probe-report.json') -Raw | ConvertFrom-Json
  $res.report_keys = @($r.PSObject.Properties.Name)
  if ($r.TopScans) { $res.scan_fields = @($r.TopScans[0].PSObject.Properties.Name); $res.scan_count = @($r.TopScans).Count }
}
$res.support_dir = @(Get-ChildItem 'C:\ProgramData\Microsoft\Windows Defender\Support' -ErrorAction SilentlyContinue | Select-Object Name, Length | ForEach-Object { "$($_.Name) $($_.Length)" })
$res.msmpeng_cpu = Get-MsMpEngCpu
Save-Json $res (Join-Path $Out 'probe.json')
$res | ConvertTo-Json -Depth 5 | Write-Host
