[CmdletBinding()]
param([Parameter(Mandatory)][string]$Gui, [Parameter(Mandatory)][string]$Cli,
      [Parameter(Mandatory)][string]$State)
. (Join-Path $PSScriptRoot 'support/mixed-tab-layout.ps1')
Add-Type -Path (Join-Path $PSScriptRoot 'support/save-dialog.cs')
$env:W11TERM_EXPORT_SMOKE_DIR = $State

$fixture = [IO.File]::ReadAllText((Join-Path $State 'fixture-root'))
$counters = Join-Path $fixture 'process-storage-watch'
$trace = Join-Path $fixture 'process-storage-watch-trace'
$dot = ' ' + [char]0xb7 + ' '
$appearance = Get-Content -Raw -LiteralPath $env:W11TERM_SETTINGS_PATH | ConvertFrom-Json
$appearance | Add-Member -NotePropertyName ssh_health_width -NotePropertyValue 272
[IO.File]::WriteAllText($env:W11TERM_SETTINGS_PATH, ($appearance | ConvertTo-Json -Depth 8))

function Write-Counters([int]$Uptime, [int]$Read, [int]$Write) {
    [IO.File]::WriteAllText($counters, "w11term-health-process-io-v1`nsample`twatch`t$Uptime`nread_bytes`t$Read`nwrite_bytes`t$Write`nsample-end`nend`n")
}

function Watch-Requests {
    @([IO.File]::ReadAllLines($trace)).Count
}

function Click-Inspector([string]$Name, [string]$Next) {
    $search = @{ scroll = $null; retryAt = [DateTime]::MinValue }
    $description = if ($Next) { "'$Name' changes to '$Next'" } else { "available '$Name'" }
    $null = Wait-Until $description {
        try {
            if ($Next -and (Find-Element $Next $button)) { return $true }
            if ([DateTime]::UtcNow -lt $search.retryAt) { return }
            $control = Find-Element $Name $button
            if (!$control -or !$control.Current.IsEnabled) { return }
            if ($control.Current.IsOffscreen) {
                Move-NativeControlIntoView $control $search
                return
            }
            Invoke-Button $control
            if (!$Next) { return $true }
            # A Health refresh can replace the toolbar before a queued UI Automation click.
            $search.retryAt = [DateTime]::UtcNow.AddMilliseconds(750)
        } catch {
            if (!(Test-RetiredNativeProvider $_)) { throw }
        }
    }
}

Write-Counters 100 4096 8192
$app = Start-Process -FilePath $Gui -ArgumentList @('--profiles',('"' + $profiles + '"'),'--profile','palette-ssh') -WindowStyle Hidden -PassThru -RedirectStandardError (Join-Path $State 'gui.log')
try {
    $window = Wait-InputWindow
    $null = Wait-Until 'control pipe' { Test-Path -LiteralPath (Get-ControlManifestPath $app.Id) }
    $remote = (Control @('list')).sessions[0].id
    $null = Control @('wait-ssh-connected','--pane',"$remote",'--timeout','15')
    Run-Palette 'SSH Health'
    Click-Inspector 'Processes'
    Click-Inspector 'Inspect PID 42'
    Click-Inspector 'Inspect process I/O'
    $manual = "16.0 KiB/s${dot}24.0 KiB total"
    $null = Wait-Until 'the manual I/O snapshot is visible' { Find-Element $manual }
    if ((Watch-Requests) -ne 0) { throw 'The inspector started sampling before Watch was selected' }

    Click-Inspector 'Watch storage I/O' 'Pause storage history'
    $null = Wait-Until 'the active watch sends its first SSH sample request' {
        if ((Watch-Requests) -ge 1) { return $true }
        $failure = Get-NativeTextLabels | Where-Object { $_.StartsWith("Storage history stopped${dot}") }
        if ($failure) { throw "Watch stopped before its first SSH request: $failure" }
    }
    Write-Counters 105 9216 18432
    $crlf = [string][char]13 + [char]10
    $marker = 'shell-live-while-watching-storage/'
    $payload = [Convert]::ToBase64String([Text.Encoding]::ASCII.GetBytes("$crlf$marker$crlf"))
    $null = Control @('send-text','--pane',"$remote",'--no-paste','--base64',$payload)
    $null = Control @('wait-for-text','--pane',"$remote",'--timeout','3',$marker)
    $readPeak = "Storage read rate history${dot}Peak 1.0 KiB/s"
    $null = Wait-Until 'the two storage histories show the five-second rates' {
        (Find-Element $readPeak) -and (Find-Element "Storage write rate history${dot}Peak 2.0 KiB/s") -and
            (Find-Element "Latest${dot}Read 1.0 KiB/s${dot}Write 2.0 KiB/s over 5.00 s")
    }
    if (!(Find-Element $manual)) { throw 'The live charts replaced the manual snapshot' }

    Click-Inspector 'Pause storage history' 'Resume storage history'
    $paused = Watch-Requests
    Write-Counters 115 409600 819200
    Start-Sleep -Seconds 6
    if ((Watch-Requests) -ne $paused -or !(Find-Element $readPeak)) {
        throw 'Pause continued sampling or discarded the recent rates'
    }
    Click-Inspector 'Resume storage history' 'Pause storage history'
    $null = Wait-Until 'resume reads a fresh baseline' { (Watch-Requests) -gt $paused }
    Write-Counters 120 409600 834560
    $writePeak = "Storage write rate history${dot}Peak 3.0 KiB/s"
    $null = Wait-Until 'resume leaves out I/O while paused and retains the read peak' {
        (Find-Element $readPeak) -and (Find-Element $writePeak) -and
            (Find-Element "Latest${dot}Read 0 B/s${dot}Write 3.0 KiB/s over 5.00 s")
    }
    [IO.File]::WriteAllText($counters, 'changed')
    $null = Wait-Until 'a reused PID stops collection and leaves the chart visible' {
        (Find-Element 'Resume storage history' $button) -and (Find-Element $writePeak) -and
            (Get-NativeTextLabels | Where-Object {
                $_.StartsWith("Storage history stopped${dot}") -and $_.Contains('different process')
            })
    }
    $reportFile = Join-Path $State 'saved-process-storage.json'
    Click-Inspector ('Save storage history' + [char]0x2026)
    $dialog = Wait-OwnedDialog 'Save process storage I/O history'
    $null = Wait-Until 'enter the storage history destination' {
        [FixtureDialog]::SetCommonDialogFilename($dialog, $reportFile) -or
            [FixtureDialog]::SetFilename($dialog, $reportFile, 'ssh-process-storage-42.json')
    }
    $null = Wait-Until 'save the history' { [FixtureDialog]::ClickButton($dialog, 1) }
    $null = Wait-Until 'the history file is published' { [IO.File]::Exists($reportFile) }
    $report = [IO.File]::ReadAllText($reportFile) | ConvertFrom-Json
    $last = $report.buckets[-1]
    $samples = @($report.buckets | Where-Object { $null -ne $_ })
    $when = [DateTimeOffset]::Parse($last.sampled_at, [Globalization.CultureInfo]::InvariantCulture)
    if ($report.kind -cne 'w11term-ssh-process-storage-history' -or $report.schema_version -ne 1 -or
        $report.process.pid -ne 42 -or $report.process.start_time_ticks -ne 7 -or $report.status -cne 'stopped' -or
        $report.bucket_seconds -ne 5 -or $report.buckets.Count -ne 24 -or $samples.Count -lt 2 -or
        $samples[0].read_bytes_per_second -ne 1024 -or $report.buckets[-2] -ne $null -or
        $null -eq $last.read_bytes_per_second -or $last.read_bytes_per_second -ne 0 -or
        $last.write_bytes_per_second -ne 3072 -or $last.interval_seconds -ne 5 -or
        $when.Offset -ne [TimeZoneInfo]::Local.GetUtcOffset($when.UtcDateTime)) {
        throw 'The history file did not preserve its identity, rates, pause gap and local offset'
    }

    Click-Inspector 'Back to process details'
    $null = Wait-Until 'leaving the inspector removes the watch' {
        (Find-Element 'Inspect process I/O' $button) -and !(Find-Element $writePeak)
    }
    $null = Control @('open','--profile','Palette PowerShell','--activate')
    $null = Control @('close-pane','--pane',"$remote")
    $null = Wait-Until 'the source pane is closed' { !(Sessions | Where-Object id -eq $remote) }
    $windowId = ((Control @('list-windows')).windows | Select-Object -First 1).window_id
    $opened = Control @('open-diagnostic','--window',"$windowId",'--kind','health-process-storage-history','--file',$reportFile)
    if ($opened.kind -cne 'health-process-storage-history') { throw 'Control did not open the storage history' }
    $localSampleTime = $when.ToLocalTime().ToString('yyyy-MM-dd HH:mm:ss zzz', [cultureinfo]::InvariantCulture)
    $null = Wait-Until 'the offline viewer restores the history and exact sample rows' {
        (Find-Element 'Saved process storage I/O history') -and
            (Find-Element "PID 42${dot}Start time 7 ticks") -and
            (Find-Element 'Stopped when saved') -and (Find-Element $readPeak) -and (Find-Element $writePeak) -and
            (Find-Element 'No measured interval') -and
            (Get-NativeTextLabels | Where-Object {
                $_.Contains($localSampleTime) -and $_.Contains("Read 0 B/s${dot}Write 3.0 KiB/s over 5.00 s")
            })
    }
} catch {
    throw "$($_.Exception.Message)$([char]10)$($_.ScriptStackTrace)"
} finally {
    Close-FixtureApp $app
}
