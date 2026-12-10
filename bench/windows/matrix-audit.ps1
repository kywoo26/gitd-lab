param([switch]$Read)
$ErrorActionPreference = 'Stop'
if (!$Read) {
  auditpol /set /subcategory:"Process Creation" /success:enable
  if ($LASTEXITCODE) { throw 'Could not enable 4688 audit' }
  "MATRIX_AUDIT_START=$([DateTimeOffset]::UtcNow.ToString('o'))" >> $env:GITHUB_ENV
  if ($env:MATRIX_DEFENDER -eq 'on') {
    Set-MpPreference -DisableRealtimeMonitoring $false
    Remove-MpPreference -ExclusionPath 'C:\', 'D:\' -ErrorAction SilentlyContinue
  }
  $status = Get-MpComputerStatus
  $exclusions = @((Get-MpPreference).ExclusionPath | Where-Object { $_ })
  $active = $status.RealTimeProtectionEnabled -and $exclusions.Count -eq 0
  @{ platform = $status.AMProductVersion; realtime = $status.RealTimeProtectionEnabled
     exclusions = $exclusions; verified = ($active -eq ($env:MATRIX_DEFENDER -eq 'on')) } |
    ConvertTo-Json | Set-Content out/protection.json
  return
}
Start-Sleep 3
$start = [DateTimeOffset]::Parse($env:MATRIX_AUDIT_START).LocalDateTime
$rows = @(Get-WinEvent -Oldest -FilterHashtable @{ LogName='Security'; Id=4688; StartTime=$start } -ErrorAction SilentlyContinue |
  ForEach-Object {
    $fields = @{}
    foreach ($field in ([xml]$_.ToXml()).Event.EventData.Data) { $fields[$field.Name] = $field.'#text' }
    [pscustomobject]@{
      pid = [Convert]::ToInt64($fields.NewProcessId,16); parent = [Convert]::ToInt64($fields.ProcessId,16)
      time = ([DateTimeOffset]$_.TimeCreated).ToUnixTimeMilliseconds()
      image = [IO.Path]::GetFileNameWithoutExtension($fields.NewProcessName).ToLowerInvariant()
    }
  })
ConvertTo-Json -InputObject $rows -Compress | Set-Content out/audit-4688.json
