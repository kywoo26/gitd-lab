# Count gitd's direct children. Zero direct starts also rules out new child trees.
$ErrorActionPreference = 'Stop'
auditpol /set /subcategory:"Process Creation" /success:enable
if ($LASTEXITCODE) { throw 'Could not enable process auditing' }
reg add HKLM\SOFTWARE\Microsoft\Windows\CurrentVersion\Policies\System\Audit /v ProcessCreationIncludeCmdLine_Enabled /t REG_DWORD /d 1 /f
if ($LASTEXITCODE) { throw 'Could not enable command line auditing' }
$start = Get-Date
python bench/windows/request-children.py target/debug/gitd.exe .scratch/children.json
if ($LASTEXITCODE) { throw 'Request driver failed' }
Start-Sleep -Seconds 3
$sessions = Get-Content .scratch/children.json -Raw | ConvertFrom-Json
$events = Get-WinEvent -FilterHashtable @{LogName='Security'; Id=4688; StartTime=$start}
foreach ($s in $sessions) {
    $counts = @{startup=0; first=0; repeat=0; other=0}
    $versionSeen = $false
    foreach ($event in $events) {
        $creator = $event.Properties[7].Value
        if ($creator -is [string]) { $creator = [Convert]::ToInt64($creator, 16) }
        if ($creator -ne $s.pid) { continue }
        $time = ([DateTimeOffset]$event.TimeCreated).ToUnixTimeMilliseconds()
        $phase = 'startup'
        foreach ($boundary in $s.phases) {
            if ($time -ge $boundary[1]) { $phase = $boundary[0] }
        }
        $counts[$phase]++
        $command = $event.Properties[8].Value
        Write-Host "$($s.layout) $($s.transport) $phase child: $command"
        if ($phase -eq 'startup' -and $command -match '--version') { $versionSeen = $true }
    }
    Write-Host "$($s.layout) $($s.transport): $($counts | ConvertTo-Json -Compress)"
    if (!$versionSeen) { throw 'Missing startup git --version control in 4688 records' }
    if ($counts.first + $counts.repeat + $counts.other -ne 0) {
        throw "Request-time child process in $($s.layout) $($s.transport)"
    }
}
