[CmdletBinding()]
param([Parameter(Mandatory)][string]$Gui, [Parameter(Mandatory)][string]$Cli,
      [Parameter(Mandatory)][string]$State)
. (Join-Path $PSScriptRoot 'support/mixed-tab-layout.ps1')

$fixture = [IO.File]::ReadAllText((Join-Path $State 'fixture-root'))
$counters = Join-Path $fixture 'process-storage-watch'
$trace = Join-Path $fixture 'process-storage-watch-trace'
$record = $null

function Write-Counters([int]$Uptime, [int]$Read, [int]$Write) {
    [IO.File]::WriteAllText($counters, "w11term-health-process-io-v1`nsample`twatch`t$Uptime`nread_bytes`t$Read`nwrite_bytes`t$Write`nsample-end`nend`n")
}

function Wait-Samples([int]$Count) {
    $null = Wait-Until "$Count process storage probe requests" {
        $found = @(Get-Content -LiteralPath $trace)
        $found.Count -ge $Count
    }
}

function Start-Recording([int]$Seconds, [string]$File) {
    $start = [Diagnostics.ProcessStartInfo]::new($Cli)
    $start.Arguments = (@('--pid', "$($app.Id)") + $request + @(
        '--seconds', "$Seconds", '--output-file', ('"' + $File + '"')
    )) -join ' '
    $start.UseShellExecute = $false
    $start.CreateNoWindow = $true
    $start.RedirectStandardOutput = $true
    $start.RedirectStandardError = $true
    $process = [Diagnostics.Process]::Start($start)
    return @{
        process = $process
        response = $process.StandardOutput.ReadToEndAsync()
        error = $process.StandardError.ReadToEndAsync()
    }
}

function Read-Recording($Job, [int]$ExpectedExit) {
    $null = Wait-Until 'the recording CLI finishes' {
        $Job.process.HasExited -and $Job.response.IsCompleted -and $Job.error.IsCompleted
    } 25
    $response = $Job.response.GetAwaiter().GetResult()
    if ($Job.process.ExitCode -ne $ExpectedExit) {
        throw "Unexpected recording exit $($Job.process.ExitCode): $response $($Job.error.GetAwaiter().GetResult())"
    }
    return $response | ConvertFrom-Json
}

function Close-Recording($Job) {
    if (!$Job) { return }
    if (!$Job.process.HasExited) { $Job.process.Kill(); $Job.process.WaitForExit() }
    $Job.process.Dispose()
}

Write-Counters 100 4096 8192
$app = Start-Process -FilePath $Gui -ArgumentList @('--profiles',('"' + $profiles + '"'),'--profile','palette-ssh') -WindowStyle Hidden -PassThru -RedirectStandardError (Join-Path $State 'gui.log')
try {
    $window = Wait-InputWindow
    $null = Wait-Until 'control pipe' { Test-Path -LiteralPath (Get-ControlManifestPath $app.Id) }
    $pane = (Control @('list')).sessions[0].id
    $generation = (Control @('wait-ssh-connected','--pane',"$pane",'--timeout','15')).connection_generation
    $process = @('--pane',"$pane",'--process-pid','42','--process-start-ticks','7')
    $request = @('ssh-process-storage-record','--connection-generation',"$generation") + $process
    $stale = & $Cli --pid $app.Id ssh-process-storage-record --connection-generation ($generation + 1) @process --seconds 5 | ConvertFrom-Json
    if ($LASTEXITCODE -eq 0 -or $stale.ok) { throw 'The recorder accepted a replacement connection generation' }

    $history = Join-Path $State 'recorded storage.json'
    $record = Start-Recording 10 $history
    Wait-Samples 1
    Write-Counters 105 9216 18432
    $busy = & $Cli --pid $app.Id ssh-health-record --pane $pane --seconds 5 | ConvertFrom-Json
    if ($LASTEXITCODE -eq 0 -or $busy.ok -or $busy.error -notmatch 'already recording') {
        throw 'A second timed recorder started on the same SSH transport'
    }
    $marker = 'shell-live-during-process-storage-recording'
    $null = Control @('send-text','--pane',"$pane",'--no-paste',$marker)
    $null = Control @('wait-for-text','--pane',"$pane",'--timeout','3',$marker)
    Wait-Samples 2
    Write-Counters 110 9216 33792
    $receipt = Read-Recording $record 0
    Close-Recording $record
    $record = $null
    if (!$receipt.ok -or $receipt.result.pane -ne $pane -or
        $receipt.result.connection_generation -ne $generation -or $receipt.result.report_path -cne $history) {
        throw 'The recording receipt did not identify its original session or saved file'
    }
    if (Find-Element 'SSH Health panel') { throw 'Recording opened the sidebar' }
    $report = [IO.File]::ReadAllText($history) | ConvertFrom-Json
    $before, $last = $report.buckets[-2], $report.buckets[-1]
    $when = [DateTimeOffset]::Parse($last.sampled_at, [Globalization.CultureInfo]::InvariantCulture)
    if ($report.kind -cne 'w11term-ssh-process-storage-history' -or $report.recording_seconds -ne 10 -or
        $report.process.pid -ne 42 -or $report.process.start_time_ticks -ne 7 -or $report.status -cne 'stopped' -or
        $report.buckets.Count -ne 24 -or $null -ne $report.buckets[-3] -or
        $before.read_bytes_per_second -ne 1024 -or $before.write_bytes_per_second -ne 2048 -or
        $null -eq $last.read_bytes_per_second -or $last.read_bytes_per_second -ne 0 -or
        $last.write_bytes_per_second -ne 3072 -or $last.interval_seconds -ne 5 -or
        $when.Offset -ne [TimeZoneInfo]::Local.GetUtcOffset($when.UtcDateTime)) {
        throw 'The timed history did not preserve its two measured intervals, identity, or Windows offset'
    }
    $check = & $Cli check-ssh-process-storage-history $history $history --max-read-peak-increase-bps 0 --max-write-peak-increase-bps 0 | ConvertFrom-Json
    if ($LASTEXITCODE -ne 0 -or $check.outcome -cne 'passed' -or
        $check.before.recording_seconds -ne 10 -or $check.checks[1].after.peak.bytes_per_second -ne 3072) {
        throw 'The recorded history did not work with the offline budget check'
    }
    $exists = & $Cli --pid $app.Id @request --seconds 5 --output-file $history | ConvertFrom-Json
    if ($LASTEXITCODE -eq 0 -or $exists.ok) { throw 'Recording accepted an existing output path' }

    $replaced = Join-Path $State 'reused-pid.json'
    $record = Start-Recording 5 $replaced
    Wait-Samples 4
    [IO.File]::WriteAllText($counters, 'changed')
    $failed = Read-Recording $record 1
    Close-Recording $record
    $record = $null
    if ($failed.ok -or $failed.error -notmatch 'different process' -or (Test-Path -LiteralPath $replaced)) {
        throw 'A changed PID did not abort without publishing a file'
    }

    Write-Counters 115 9216 33792
    $abandoned = Join-Path $State 'abandoned.json'
    $record = Start-Recording 115 $abandoned
    Wait-Samples 6
    Close-Recording $record
    $record = $null
    [IO.File]::WriteAllText($counters, 'changed')
    $null = Wait-Until 'closing the CLI releases the recorder' {
        $reply = & $Cli --pid $app.Id @request --seconds 5 | ConvertFrom-Json
        if ($reply.error -match 'already recording') { return }
        if ($LASTEXITCODE -eq 0 -or $reply.ok -or $reply.error -notmatch 'different process') {
            throw "Unexpected reply after recording cancellation: $($reply.error)"
        }
        return $true
    }
    if (Test-Path -LiteralPath $abandoned) { throw 'The abandoned recording published a file' }

    $windowId = ((Control @('list-windows')).windows | Select-Object -First 1).window_id
    $null = Control @('open-diagnostic','--window',"$windowId",'--kind','health-process-storage-history','--file',$history)
    $dot = ' ' + [char]0xb7 + ' '
    $null = Wait-Until 'Diagnostics reopens the completed recording' {
        (Find-Element 'Completed 10-second recording') -and
            (Find-Element "Storage write rate history${dot}Peak 3.0 KiB/s")
    }
} catch {
    throw "$($_.Exception.Message)$([char]10)$($_.ScriptStackTrace)"
} finally {
    Close-Recording $record
    Close-FixtureApp $app
}
