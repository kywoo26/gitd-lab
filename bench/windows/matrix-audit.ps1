param([switch]$Read)
$ErrorActionPreference = 'Stop'
if (!$Read) {
  auditpol /set /subcategory:"Process Creation" /success:enable
  if ($LASTEXITCODE) { throw 'Could not enable 4688 audit' }
  "MATRIX_AUDIT_START=$([DateTimeOffset]::UtcNow.ToString('o'))" >> $env:GITHUB_ENV
  $wantOn = $env:MATRIX_DEFENDER -eq 'on'
  if ($wantOn) {
    Set-MpPreference -DisableRealtimeMonitoring $false
    $exclusions = (Get-MpPreference).ExclusionPath
    if ($exclusions) { Remove-MpPreference -ExclusionPath $exclusions }
  }
  for ($attempt = 0; $attempt -lt 6; $attempt++) {
    $status = Get-MpComputerStatus
    $exclusions = @((Get-MpPreference).ExclusionPath | Where-Object { $_ })
    $active = $status.RealTimeProtectionEnabled -and $exclusions.Count -eq 0
    if (!$wantOn -or $active) { break }
    Start-Sleep 5
  }
  $verified = if ($wantOn) { $active } else { !$status.RealTimeProtectionEnabled }
  @{ platform = $status.AMProductVersion; realtime = $status.RealTimeProtectionEnabled
     exclusions = $exclusions; verified = $verified } |
    ConvertTo-Json | Set-Content out/protection.json
  if (!$verified) { throw "Defender condition could not be verified: $env:MATRIX_DEFENDER" }
  return
}
Start-Sleep 3
$start = [DateTimeOffset]::Parse($env:MATRIX_AUDIT_START).LocalDateTime
$collected = $false
$rows = @()
try {
  $rows = @(Get-WinEvent -Oldest -FilterHashtable @{ LogName='Security'; Id=4688; StartTime=$start } -ErrorAction Stop |
    ForEach-Object {
      $fields = @{}
      foreach ($field in ([xml]$_.ToXml()).Event.EventData.Data) { $fields[$field.Name] = $field.'#text' }
      [pscustomobject]@{
        pid = [Convert]::ToInt64($fields.NewProcessId,16); parent = [Convert]::ToInt64($fields.ProcessId,16)
        time = ([DateTimeOffset]$_.TimeCreated).ToUnixTimeMilliseconds()
        image = [IO.Path]::GetFileNameWithoutExtension($fields.NewProcessName).ToLowerInvariant()
      }
    })
  $collected = $rows.Count -gt 0
} catch {
  Write-Warning "4688 collection failed: $_"
}
@{ collected = $collected; events = $rows } | ConvertTo-Json -Depth 4 -Compress | Set-Content out/audit-4688.json
