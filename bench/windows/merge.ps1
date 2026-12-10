# Merge the per-job results into one JSON for docs/research/data. Raw samples stay in the artifacts.
param([string]$In = 'in', [string]$Out = 'out/R11-defender-calibration.json')
$ErrorActionPreference = 'Stop'
$merged = [ordered]@{ runner_image = $env:ImageVersion; generated = (Get-Date -AsUTC -Format 'yyyy-MM-ddTHH:mm:ssZ'); run = $env:GITHUB_RUN_ID }
foreach ($name in 'probe', 'e1', 'files', 'exec') {
  $f = Get-ChildItem -Path $In -Recurse -Filter "$name.json" | Select-Object -First 1
  if (-not $f) { $merged[$name] = 'missing'; continue }
  $j = Get-Content $f.FullName -Raw | ConvertFrom-Json -AsHashtable
  foreach ($k in 'samples', 'rows', 'e5_raw') { $j.Remove($k) }
  $merged[$name] = $j
}
New-Item -ItemType Directory -Force (Split-Path $Out) | Out-Null
$merged | ConvertTo-Json -Depth 12 | Set-Content -Encoding utf8 $Out
"merged: $((Get-Item $Out).Length) bytes" | Write-Host
