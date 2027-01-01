[CmdletBinding()]
param([Parameter(Mandatory)][string]$Gui, [Parameter(Mandatory)][string]$Cli,
      [Parameter(Mandatory)][string]$State)
. (Join-Path $PSScriptRoot 'support/mixed-tab-layout.ps1')
. (Join-Path $PSScriptRoot 'support/ssh-log-follow.ps1')
. (Join-Path $PSScriptRoot 'support/storage-analysis.ps1')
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
    # The SSH fixture can be appending a channel ID during this poll.
    # Share the file with the writer and count only newline-terminated IDs.
    @(Read-LiveLogTrace $trace).Count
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

function Save-StorageHistory([string]$Path) {
    Click-Inspector ('Save storage history' + [char]0x2026)
    $dialog = Wait-OwnedDialog 'Save process storage I/O history'
    $null = Wait-Until 'enter the storage history destination' {
        [FixtureDialog]::SetCommonDialogFilename($dialog, $Path) -or
            [FixtureDialog]::SetTimestampedFilename($dialog, $Path, 'ssh-process-storage-42.json')
    }
    $null = Wait-Until 'save the history' { [FixtureDialog]::ClickButton($dialog, 1) }
    $null = Wait-Until 'the history file is published' { [IO.File]::Exists($Path) }
    [IO.File]::ReadAllText($Path) | ConvertFrom-Json
}

function Test-StorageInspection {
    Click-Inspector 'Inspect storage history' 'Return to SSH Health'
    $paused = Watch-Requests
    $menu = 'Journal around storage peak' + [char]0x2026
    $null = Wait-Until 'recent I/O shows the measured intervals and their gaps' {
        $labels = @(Get-NativeTextLabels)
        (Find-Element 'Recent process storage I/O') -and (Find-Element 'Storage history paused') -and
            (Find-Element "PID 42${dot}Start time 7 ticks") -and (Find-Element $menu $button) -and
            ($labels -clike "*$firstRate") -and ($labels -clike "*$recoveredRate") -and
            ($labels -clike "*$resumedRate") -and ($labels -ceq 'No measured interval')
    }
    if (Find-OwnedDialog 'Save process storage I/O history') { throw 'Inspect opened a save dialog' }
    $snapshot = Save-StorageHistory (Join-Path $State 'inspected-process-storage.json')
    $samples = @($snapshot.buckets | Where-Object { $null -ne $_ })
    if ($snapshot.status -cne 'paused' -or $snapshot.process.pid -ne 42 -or
        $snapshot.process.start_time_ticks -ne 7 -or $samples.Count -ne 3 -or
        $samples[0].read_bytes_per_second -ne 1024 -or $samples[-1].write_bytes_per_second -ne 3072) {
        throw 'The inspection did not export the paused watch'
    }
    # Only accept a five-minute window centered on the earlier read peak.
    $peak = [DateTimeOffset]::Parse($samples[0].sampled_at, [cultureinfo]::InvariantCulture).ToUnixTimeSeconds()
    $range = "--since=@$($peak - 150) --until=@$($peak + 149).999999 --system"
    [IO.File]::WriteAllText((Join-Path $fixture 'log-history-mode'), 'journal-windows')
    [IO.File]::WriteAllText((Join-Path $fixture 'log-history-trace'), '')
    [IO.File]::WriteAllText((Join-Path $fixture 'log-history-journal-windows'), $range)
    [IO.File]::WriteAllText((Join-Path $fixture 'log-history-journal-window-0'), "read peak event`n")
    Invoke-Button (Get-NativeMenuAction $menu "Read peak${dot}System journal" -VisibleItem)
    $null = Wait-Until 'journal around the measured read peak' {
        (Find-Element "System journal${dot}historical range") -and
            ((Read-DisplayedHealthLog $window) -like '*read peak event*')
    }
    Click-Inspector 'Back to storage history' 'Return to SSH Health'
    $null = Wait-Until 'the original I/O inspection and its peaks return' {
        (Find-Element $readPeak) -and (Find-Element $writePeak) -and (Find-Element $menu $button)
    }
    Click-Inspector 'Go back in active view' 'Resume storage history'
    $null = Wait-Until 'the paused watch and original manual snapshot return' {
        (Find-Element $manual) -and (Find-Element $readPeak) -and (Find-Element $writePeak) -and
            (Find-Element "Latest${dot}$resumedRate")
    }
    if ((Watch-Requests) -ne $paused) { throw 'Journal inspection restarted the storage watch' }
}

Write-Counters 100 4096 8192
$app = Start-Process -FilePath $Gui -ArgumentList @('--profiles',('"' + $profiles + '"'),'--profile','palette-ssh') -WindowStyle Hidden -PassThru -RedirectStandardError (Join-Path $State 'gui.log')
try {
    $window = Wait-AnalysisWindow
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
    $firstRate = "Read 1.0 KiB/s${dot}Write 2.0 KiB/s over 5.00 s"
    $null = Wait-Until 'the two storage histories show the five-second rates' {
        (Find-Element $readPeak) -and (Find-Element "Storage write rate history${dot}Peak 2.0 KiB/s") -and
            (Find-Element "Latest${dot}$firstRate")
    }
    if (!(Find-Element $manual)) { throw 'The live charts replaced the manual snapshot' }

    # The fixture reads the counters before logging each request. Advance them on
    # those acknowledgments so the first reply after a timeout is a new baseline.
    [IO.File]::WriteAllText((Join-Path $fixture 'skip-storage-watch'), '')
    $null = Wait-Until 'the SSH fixture withholds one storage reply' {
        Test-Path -LiteralPath (Join-Path $fixture 'skipped-storage-watch')
    }
    $missed = Watch-Requests
    Write-Counters 115 409600 819200
    $null = Wait-Until 'the watch requests a fresh baseline without manual intervention' {
        (Watch-Requests) -gt $missed
    }
    Write-Counters 120 412160 824320
    $recoveredRate = "Read 512 B/s${dot}Write 1.0 KiB/s over 5.00 s"
    $null = Wait-Until 'the watch recovers without a spike from the missing interval' {
        (Find-Element "Latest${dot}$recoveredRate") -and (Find-Element $readPeak) -and
            (Find-Element "Storage write rate history${dot}Peak 2.0 KiB/s") -and (Find-Element $manual)
    }

    Click-Inspector 'Pause storage history' 'Resume storage history'
    $paused = Watch-Requests
    Write-Counters 130 819200 1638400
    Start-Sleep -Seconds 6
    if ((Watch-Requests) -ne $paused -or !(Find-Element $readPeak)) {
        throw 'Pause continued sampling or discarded the recent rates'
    }
    Click-Inspector 'Resume storage history' 'Pause storage history'
    $null = Wait-Until 'resume reads a fresh baseline' { (Watch-Requests) -gt $paused }
    Write-Counters 135 819200 1653760
    $writePeak = "Storage write rate history${dot}Peak 3.0 KiB/s"
    $resumedRate = "Read 0 B/s${dot}Write 3.0 KiB/s over 5.00 s"
    $null = Wait-Until 'resume leaves out I/O while paused and retains the read peak' {
        (Find-Element $readPeak) -and (Find-Element $writePeak) -and
            (Find-Element "Latest${dot}$resumedRate")
    }
    Test-StorageInspection
    $prior = Watch-Requests
    Click-Inspector 'Trace file I/O' 'Review syscall capture'
    $null = Wait-Until 'the I/O trace targets this PID and starts with Files and descriptors' {
        $preset = Find-Element 'Syscall preset' ([System.Windows.Automation.ControlType]::ComboBox)
        if (!$preset) { return }
        $selected = @($preset.GetCurrentPattern([System.Windows.Automation.SelectionPattern]::Pattern).Current.GetSelection())
        $selected.Count -eq 1 -and $selected[0].Current.Name -ceq 'Files and descriptors' -and
            (Find-Element 'Linux process ID: 42') -and !(Find-Element 'Syscall capture SSH pane') -and
            !(Find-Element 'Syscall capture target') -and !(Find-Element ('Trace and save' + [char]0x2026) $button)
    }
    Click-Inspector 'Go back in active view' 'Resume storage history'
    $null = Wait-Until 'Back keeps the manually sampled rates and paused watch' {
        (Find-Element $manual) -and (Find-Element $readPeak) -and (Find-Element $writePeak) -and
            (Find-Element "Latest${dot}$resumedRate") -and (Find-Element 'Trace file I/O' $button)
    }
    if ((Watch-Requests) -ne $prior -or (Test-Path -LiteralPath (Join-Path $fixture 'syscall-started'))) {
        throw 'The file I/O trace draft reactivated the watch or began tracing before approval'
    }
    [IO.File]::WriteAllText($counters, 'changed')
    Click-Inspector 'Resume storage history'
    $null = Wait-Until 'a reused PID stops collection and leaves the chart visible' {
        !(Find-Element 'Trace file I/O' $button) -and
        (Find-Element 'Resume storage history' $button) -and (Find-Element $writePeak) -and
            (Get-NativeTextLabels | Where-Object {
                $_.StartsWith("Storage history stopped${dot}") -and $_.Contains('different process')
            })
    }
    $reportFile = Join-Path $State 'saved-process-storage.json'
    $report = Save-StorageHistory $reportFile
    $last = $report.buckets[-1]
    $slots = @(0..($report.buckets.Count - 1) | Where-Object { $null -ne $report.buckets[$_] })
    if ($slots.Count -ne 3 -or ($slots[1] - $slots[0]) -lt 3 -or ($slots[2] - $slots[1]) -lt 2) {
        throw "Expected three rates separated by timeout, baseline and pause gaps. Measured slots: $slots"
    }
    $first = $report.buckets[$slots[0]]
    $recovered = $report.buckets[$slots[1]]
    $when = [DateTimeOffset]::Parse($last.sampled_at, [Globalization.CultureInfo]::InvariantCulture)
    if ($report.kind -cne 'w11term-ssh-process-storage-history' -or $report.schema_version -ne 1 -or
        $report.process.pid -ne 42 -or $report.process.start_time_ticks -ne 7 -or $report.status -cne 'stopped' -or
        $report.bucket_seconds -ne 5 -or $report.buckets.Count -ne 24 -or
        $first.read_bytes_per_second -ne 1024 -or $first.write_bytes_per_second -ne 2048 -or
        $recovered.read_bytes_per_second -ne 512 -or $recovered.write_bytes_per_second -ne 1024 -or
        $first.interval_seconds -ne 5 -or $recovered.interval_seconds -ne 5 -or
        $null -eq $last.read_bytes_per_second -or $last.read_bytes_per_second -ne 0 -or
        $last.write_bytes_per_second -ne 3072 -or $last.interval_seconds -ne 5 -or
        $when.Offset -ne [TimeZoneInfo]::Local.GetUtcOffset($when.UtcDateTime)) {
        throw 'The history file did not preserve its identity, rates and local offset'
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
        $labels = @(Get-NativeTextLabels)
        (Find-Element 'Saved process storage I/O history') -and
            (Find-Element "PID 42${dot}Start time 7 ticks") -and
            (Find-Element 'Stopped when saved') -and (Find-Element $readPeak) -and (Find-Element $writePeak) -and
            @($labels -ceq 'No measured interval').Count -eq 21 -and
            ($labels -clike "*$firstRate") -and ($labels -clike "*$recoveredRate") -and
            ($labels -clike "*$localSampleTime*$resumedRate")
    }
    Click-Inspector ('Review storage history with OpenRouter' + [char]0x2026)
    $text = Read-AnalysisField 'OpenRouter request preview'
    if (!$text.Contains('Read peak 1024 B/s') -or !$text.Contains('Write peak 3072 B/s') -or
        !$text.Contains('Measured read intervals 3 of 24') -or !$text.Contains('No measured interval') -or
        !$text.Contains('| 5 | 0 | 3072') -or $text -match '127\.0\.0\.1|\.json|PID 42|\d{4}-\d\d-\d\d' -or
        (Find-Element 'Send reviewed request' $button)) {
        throw 'The offline evidence lost measured rates or gaps, exposed local identifiers, or skipped review'
    }
    Submit-StorageReview 1
    Assert-StorageCitation 'storage sample 24' "Read 0 B/s${dot}Write 3072 B/s" ($localSampleTime.Substring(0, 19))
    if (Find-Element 'Inspect storage sample 23' $button) { throw 'The gap before the last reading was linked' }
} catch {
    throw "$($_.Exception.Message)$([char]10)$($_.ScriptStackTrace)"
} finally {
    Close-FixtureApp $app
}
