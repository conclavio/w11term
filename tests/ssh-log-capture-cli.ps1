[CmdletBinding()]
param([Parameter(Mandatory)][string]$Gui, [Parameter(Mandatory)][string]$Cli,
      [Parameter(Mandatory)][string]$State)
. (Join-Path $PSScriptRoot 'support/mixed-tab-layout.ps1')
. (Join-Path $PSScriptRoot 'support/ssh-log-follow.ps1')
# The CLI emits UTF-8 JSON even on Windows desktops with an OEM console code page.
[Console]::OutputEncoding = [Text.UTF8Encoding]::new($false)
$button = [System.Windows.Automation.ControlType]::Button
$logsMenu = 'Logs around command' + [char]0x2026

function Click-LogControl([string]$Name) {
    $scroll = @{ scroll = $null }
    Invoke-Button (Wait-Until "'$Name' control" {
        $item = Find-Element $Name $button
        if (!$item -or !$item.Current.IsEnabled) { return }
        if ($item.Current.IsOffscreen) { Move-NativeControlIntoView $item $scroll } else { $item }
    })
}

function Open-CommandLog([string]$Name) {
    $scroll = @{ scroll = $null }
    $trigger = $logsMenu
    $type = $button
    $reveal = {
        Move-NativeControlIntoView (Find-Element $trigger $type) $scroll
    }.GetNewClosure()
    Invoke-Button (Get-NativeMenuAction $logsMenu $Name -VisibleItem -Reveal $reveal)
}

function Capture([string]$Path, [string[]]$Options) {
    $reply = Control (@('ssh-health-log','--pane',"$remote",'--connection-generation',"$generation",
        '--output-file',$Path) + $Options)
    if ($reply.pane -ne $remote -or $reply.connection_generation -ne $generation -or
        $reply.snapshot_path -ne $Path -or $reply.endpoint -notlike '*@*') {
        throw "Wrong capture receipt: $($reply | ConvertTo-Json -Compress)"
    }
    $reply
}

function Expect-CaptureFailure([string]$Path, [long]$Generation, [string]$Message, [string[]]$Options = @()) {
    $reply = & $Cli --pid $app.Id ssh-health-log --pane $remote --connection-generation $Generation --output-file $Path @Options | ConvertFrom-Json
    if ($LASTEXITCODE -ne 1 -or $reply.ok -or $reply.error -notlike "*$Message*") {
        throw "Expected '$Message', got $($reply | ConvertTo-Json -Compress)"
    }
}

$app = Start-Process -FilePath $Gui -ArgumentList @('--profiles',('"' + $profiles + '"'),'--profile','palette-ssh') -WindowStyle Hidden -PassThru -RedirectStandardError (Join-Path $State 'gui.log')
try {
    $window = Wait-InputWindow
    $null = Wait-Until 'control pipe' { Test-Path -LiteralPath (Get-ControlManifestPath $app.Id) }
    $remote = (Control @('list')).sessions[0].id
    $generation = (Control @('wait-ssh-connected','--pane',"$remote",'--timeout','15')).connection_generation
    $null = Control @('wait-for-text','--pane',"$remote",'--timeout','10','fixture-deploy-running')
    $journal = Join-Path $State 'journal snapshot.txt'
    $null = Capture $journal @('--journal','--severity','warning')
    $saved = [IO.File]::ReadAllText($journal)
    $expected = @(
        'w11term SSH log snapshot'
        'System journal'
        'Recent entries'
        'Log timestamps in Windows local time'
        "$(Local-LogTimestamp '2026-01-01T00:05:00Z') winter warning"
        "$(Local-LogTimestamp '2026-07-01T00:05:00Z') summer warning"
        "$(Local-LogTimestamp '2026-11-01T08:30:00Z') first 01:30 Pacific"
        "$(Local-LogTimestamp '2026-11-01T09:30:00Z') second 01:30 Pacific"
    )
    foreach ($entry in $expected) {
        if (($saved -split '\r?\n') -cnotcontains $entry) { throw "Missing journal line '$entry'" }
    }

    $stale = Join-Path $State 'stale.txt'
    Expect-CaptureFailure $stale ($generation + 1) 'no longer has that authenticated SSH connection'
    Expect-CaptureFailure $journal $generation 'destination already exists'
    if ((Test-Path -LiteralPath $stale) -or [IO.File]::ReadAllText($journal) -cne $saved) {
        throw 'Failed captures changed the output files'
    }

    $service = Join-Path $State 'service.txt'
    $null = Capture $service @('--service','worker@demo.service',
        '--from','2026-11-01 01:30:00 -07:00','--before','2026-11-01 01:30:00 -08:00',
        '--original-timestamps')
    $serviceText = [IO.File]::ReadAllText($service)
    $dot = ' ' + [char]0xb7 + ' '
    $from = Local-LogTimestamp '2026-11-01T08:30:00Z'
    $before = Local-LogTimestamp '2026-11-01T09:30:00Z'
    foreach ($entry in 'Systemd journal for worker@demo.service', "From $from${dot}Before $before",
        'Original log timestamps','2026-11-01T08:50:00+0000 historical service event') {
        if (($serviceText -split '\r?\n') -cnotcontains $entry) { throw "Missing service line '$entry'" }
    }

    $boot = '9bad41f738254cc5b7e928eba53a1615'
    $recent = Join-Path $State 'pinned recent.txt'
    $null = Capture $recent @('--boot',$boot,'--service','worker@demo.service','--original-timestamps')
    $recentLines = [IO.File]::ReadAllLines($recent)
    if ($recentLines -cnotcontains "Journal boot${dot}$boot" -or $recentLines -cnotcontains 'Recent entries' -or
        $recentLines -cnotcontains '2026-11-01T08:55:00+0000 recent boot-scoped service event') {
        throw 'The recent service snapshot lost its captured boot or log data'
    }
    $pinnedRange = Join-Path $State 'pinned range.txt'
    $null = Capture $pinnedRange @('--service','worker@demo.service','--boot','9BAD41F7-3825-4CC5-B7E9-28EBA53A1615',
        '--severity','error','--from','2026-11-01 01:30:00 -07:00','--before','2026-11-01 01:30:00 -08:00','--original-timestamps')
    $pinnedLines = [IO.File]::ReadAllLines($pinnedRange)
    if ($pinnedLines -cnotcontains "Journal boot${dot}$boot" -or
        $pinnedLines -cnotcontains "Journal severity${dot}Errors and above" -or
        $pinnedLines -cnotcontains "From $from${dot}Before $before" -or
        $pinnedLines -cnotcontains '2026-11-01T08:50:00+0000 historical service event') {
        throw 'The ranged service snapshot lost its captured boot, severity, range, or log data'
    }

    $timer = 'cache-refresh.timer'
    $timerSource = "Systemd journal for $timer"
    $timerPath = Join-Path $State 'recent timer journal.txt'
    $timerReceipt = Capture $timerPath @('--timer',$timer,'--boot',$boot,'--severity','warning')
    $timerText = [IO.File]::ReadAllLines($timerPath)
    if ($timerReceipt.source -cne $timerSource -or $timerText -cnotcontains $timerSource -or
        $timerText -cnotcontains "Journal boot${dot}$boot" -or
        $timerText -cnotcontains "Journal severity${dot}Warnings and above" -or
        $timerText -cnotcontains "$(Local-LogTimestamp '2026-11-01T08:55:00Z') timer entered waiting state") {
        throw 'The recent timer journal lost its identity, filters, or local timestamp'
    }
    $timerRange = Join-Path $State 'ranged timer journal.txt'
    $null = Capture $timerRange @('--timer',$timer,'--boot',$boot,'--severity','error',
        '--from','2026-11-01 01:30:00 -07:00','--before','2026-11-01 01:30:00 -08:00','--original-timestamps')
    $timerRangeText = [IO.File]::ReadAllLines($timerRange)
    if ($timerRangeText -cnotcontains $timerSource -or $timerRangeText -cnotcontains "Journal boot${dot}$boot" -or
        $timerRangeText -cnotcontains "Journal severity${dot}Errors and above" -or
        $timerRangeText -cnotcontains "From $from${dot}Before $before" -or
        $timerRangeText -cnotcontains '2026-11-01T08:50:00+0000 timer failed to schedule') {
        throw 'The timer journal range lost its scope, boot, severity, or original timestamp'
    }

    $docker = Join-Path $State 'docker.txt'
    $id = 'a' * 64
    $invariant = [Globalization.CultureInfo]::InvariantCulture
    $localFrom = [DateTimeOffset]::Parse('2026-01-01T00:05:00Z', $invariant).ToLocalTime().ToString('yyyy-MM-dd HH:mm:ss', $invariant)
    $localBefore = [DateTimeOffset]::Parse('2026-01-01T00:10:00Z', $invariant).ToLocalTime().ToString('yyyy-MM-dd HH:mm:ss', $invariant)
    $null = Capture $docker @('--container',$id,'--from',$localFrom,'--before',$localBefore)
    $dockerLines = [IO.File]::ReadAllLines($docker)
    foreach ($entry in "Container ID $id",
        "$(Local-LogTimestamp '2026-01-01T00:05:00Z' '.000000000') historical docker stdout",
        "$(Local-LogTimestamp '2026-01-01T00:09:59Z' '.999999999') historical docker stderr") {
        if ($dockerLines -cnotcontains $entry) { throw "Missing Docker line '$entry'" }
    }

    $fixture = [IO.File]::ReadAllText((Join-Path $State 'fixture-root'))
    [IO.File]::WriteAllText((Join-Path $fixture 'log-history-mode'), 'presets')
    Remove-Item -LiteralPath (Join-Path $fixture 'hold-shell-output')
    $null = Control @('wait-for-text','--pane',"$remote",'--timeout','10','fixture-deploy-finished')
    $history = Control @('list-commands','--pane',"$remote")
    $command = $history.commands | Where-Object command -CEQ 'fixture deploy'
    if ($history.connection_generation -ne $generation -or !$command.started_unix_ms -or $command.exit_code -ne 17) {
        throw 'The SSH fixture did not retain the failed command and its timing'
    }

    $local = (Control @('open','--profile','Palette PowerShell','--activate')).pane
    $null = Control @('wait-for-text','--pane',"$local",'--timeout','15','PS ')
    $unit = 'worker@canonical.service'
    $discoveryArgs = @('ssh-health-service-runs','--pane',"$remote",'--service',$unit)
    $discoveryJson = & $Cli --pid $app.Id @discoveryArgs --connection-generation $generation
    $discovery = $discoveryJson | ConvertFrom-Json
    $observed = $discovery.result
    if ($LASTEXITCODE -ne 0 -or !$discovery.ok -or $observed.pane -ne $remote -or
        $observed.connection_generation -ne $generation -or $observed.unit -cne $unit -or
        $observed.scanned_records -ne 3 -or $observed.limited -or $observed.runs.Count -ne 2) {
        throw "Unexpected service run metadata: $discoveryJson"
    }
    $firstInvocation = $observed.runs[1].invocation_id
    $secondInvocation = $observed.runs[0].invocation_id
    if ($firstInvocation -cne 'ffffffffffffffffffffffffffffffff' -or
        $secondInvocation -cne '0123456789abcdef0123456789abcdef') {
        throw "Service runs are missing or out of order: $discoveryJson"
    }
    foreach ($bound in @(
        @{ Field = 'first_entry'; Second = 1793521800 },
        @{ Field = 'first_entry'; Second = 1793525400 },
        @{ Field = 'last_entry'; Second = 1793525410 }
    )) {
        $localTime = [DateTimeOffset]::FromUnixTimeSeconds($bound.Second).AddTicks(1234560).ToLocalTime()
        $label = $localTime.ToString("yyyy-MM-dd'T'HH:mm:ss.ffffffzzz", [Globalization.CultureInfo]::InvariantCulture)
        $expectedField = '"' + $bound.Field + '"\s*:\s*"' + [regex]::Escape($label) + '"'
        if (($discoveryJson -join "`n") -cnotmatch $expectedField) {
            throw "Service run metadata lost the Windows offset or fractional timestamp for $label"
        }
    }
    $runsPath = Join-Path $fixture 'service-runs-output'
    $nativeRuns = @(
        @{ invocation_id = $secondInvocation; first_entry = 1793525400123456L; last_entry = 1793525410123456L }
        @{ invocation_id = $firstInvocation; first_entry = 1793521800123456L; last_entry = 1793521800123456L }
        foreach ($index in 1..19) {
            $timestamp = 1767225900000000L - $index * 1000000
            @{ invocation_id = $index.ToString('x32'); first_entry = $timestamp; last_entry = $timestamp }
        }
    )
    [IO.File]::WriteAllText($runsPath, "invocations`n" + (ConvertTo-Json -InputObject $nativeRuns -Compress))
    $indexed = Control $discoveryArgs
    if ($indexed.connection_generation -ne $generation -or !$indexed.limited -or
        $null -ne $indexed.scanned_records -or $indexed.runs.Count -ne 20 -or
        $indexed.runs[0].invocation_id -cne $secondInvocation -or
        $indexed.runs[1].invocation_id -cne $firstInvocation) {
        throw 'Unexpected native systemd invocation list or overflow status'
    }
    $stale = & $Cli --pid $app.Id @discoveryArgs --connection-generation ($generation + 1) | ConvertFrom-Json
    if ($LASTEXITCODE -ne 1 -or $stale.ok -or $stale.error -notlike '*no longer has that authenticated SSH connection*') {
        throw 'Service run discovery accepted a stale connection generation'
    }
    $shell = & $Cli --pid $app.Id ssh-health-service-runs --pane $local --service $unit | ConvertFrom-Json
    if ($LASTEXITCODE -ne 1 -or $shell.ok -or $shell.error -notlike '*requires a Linux SSH pane*') {
        throw 'Service run discovery accepted a local PowerShell pane'
    }
    $invocationSource = @('--service',$unit,'--severity','warning')
    $beforeRun = Join-Path $State 'before invocation.txt'
    $afterRun = Join-Path $State 'after invocation.txt'
    $historyMode = Join-Path $fixture 'log-history-mode'
    [IO.File]::WriteAllText($historyMode, 'journal-windows')
    try {
        $beforeReceipt = Capture $beforeRun ($invocationSource + @('--invocation',$firstInvocation.ToUpperInvariant(),
            '--boot',$boot,'--from','2026-11-01T08:30:00Z','--before','2026-11-01T09:30:00Z'))
        $afterReceipt = Capture $afterRun ($invocationSource + @('--invocation',$secondInvocation))
    } finally {
        [IO.File]::WriteAllText($historyMode, 'presets')
    }
    $beforeName = "Systemd journal for worker@canonical.service${dot}Invocation $firstInvocation"
    $afterName = "Systemd journal for worker@canonical.service${dot}Invocation $secondInvocation"
    $report = & $Cli compare-ssh-logs $beforeRun $afterRun --category all | ConvertFrom-Json
    $metadata = $report.metadata
    if ($LASTEXITCODE -ne 0 -or $beforeReceipt.source -cne $beforeName -or $afterReceipt.source -cne $afterName -or
        $metadata.before.source -cne $beforeName -or $metadata.after.source -cne $afterName -or
        $metadata.before.scope.kind -cne 'time_range' -or $metadata.after.scope.kind -cne 'recent' -or
        $metadata.before.journal_boot -cne $boot -or
        $metadata.before.journal_minimum_severity -cne 'warning' -or $metadata.after.journal_minimum_severity -cne 'warning' -or
        @($report.rows | Where-Object { $_.message -eq 'earlier invocation warning' -or $_.message -eq 'later invocation warning' }).Count -ne 2) {
        throw 'Comparing the CLI captures lost an invocation, filter, or message'
    }
    $compareArgs = @('compare-ssh-service-runs','--pane',"$remote",'--service',$unit,'--severity','warning')
    $selection = @('--before',$firstInvocation.ToUpperInvariant(),'--after',$secondInvocation)
    $bundle = Join-Path $State 'live service runs.w11log'
    $receipt = Control ($compareArgs + $selection + @('--connection-generation',"$generation",'--output-file',$bundle))
    if ($receipt.pane -ne $remote -or $receipt.connection_generation -ne $generation -or
        $receipt.unit -cne $unit -or $receipt.before -cne $firstInvocation -or
        $receipt.after -cne $secondInvocation -or $receipt.severity -cne 'warning' -or $receipt.path -ne $bundle) {
        throw 'The live comparison receipt did not pin both runs to the selected connection'
    }
    $archive = & $Cli compare-ssh-logs $bundle --category all | ConvertFrom-Json
    if ($LASTEXITCODE -ne 0 -or $archive.metadata.before.source -cne $beforeName -or
        $archive.metadata.after.source -cne $afterName -or $archive.metadata.before.scope.kind -cne 'recent' -or
        $archive.metadata.after.scope.kind -cne 'recent' -or
        $archive.metadata.before.journal_minimum_severity -cne 'warning' -or
        $archive.metadata.after.journal_minimum_severity -cne 'warning' -or
        $archive.rows.Count -ne 2 -or
        ($archive.rows | Where-Object category -CEQ 'missing').message -cne 'earlier invocation warning' -or
        ($archive.rows | Where-Object category -CEQ 'new').message -cne 'later invocation warning') {
        throw 'The saved live comparison did not reopen with the requested Before and After logs'
    }
    $originalBundle = [IO.File]::ReadAllBytes($bundle)
    $exists = & $Cli --pid $app.Id @compareArgs @selection --output-file $bundle | ConvertFrom-Json
    $sameBundle = [Collections.StructuralComparisons]::StructuralEqualityComparer.Equals(
        $originalBundle, [IO.File]::ReadAllBytes($bundle))
    if ($LASTEXITCODE -ne 1 -or $exists.ok -or $exists.error -notlike '*destination already exists*' -or !$sameBundle) {
        throw 'A second comparison could not preserve the existing bundle'
    }
    $failedBundle = Join-Path $State 'failed live comparison.w11log'
    $stale = & $Cli --pid $app.Id @compareArgs @selection --connection-generation ($generation + 1) --output-file $failedBundle | ConvertFrom-Json
    if ($LASTEXITCODE -ne 1 -or $stale.ok -or $stale.error -notlike '*no longer has that authenticated SSH connection*') {
        throw 'The live comparison accepted a stale connection generation'
    }
    Remove-Item -LiteralPath (Join-Path $fixture 'older-invocation-warning-output')
    $failed = & $Cli --pid $app.Id @compareArgs --before $secondInvocation --after $firstInvocation --output-file $failedBundle | ConvertFrom-Json
    if ($LASTEXITCODE -ne 1 -or $failed.ok -or $failed.error -notlike '*Capturing the After service run journal*' -or
        (Test-Path -LiteralPath $failedBundle)) {
        throw 'A failed After capture left a live comparison bundle or hid the failing side'
    }
    if (((Control @('list')).sessions | Where-Object active).id -ne $local) {
        throw 'Capturing or comparing the invocation journals changed the active pane'
    }
    $commandPath = Join-Path $State 'command window.txt'
    $source = @('--service','worker@demo.service')
    $reply = Capture $commandPath ($source + @('--command-id',"$($command.id)"))
    $startSecond = [long][Math]::Floor($command.started_unix_ms / 1000)
    $endSecond = [long][Math]::Floor($command.finished_unix_ms / 1000)
    $from = [DateTimeOffset]::FromUnixTimeSeconds($startSecond).ToLocalTime().ToString('yyyy-MM-ddTHH:mm:sszzz', $invariant)
    $before = [DateTimeOffset]::FromUnixTimeSeconds($endSecond + 1).ToLocalTime().ToString('yyyy-MM-ddTHH:mm:sszzz', $invariant)
    $lines = [IO.File]::ReadAllLines($commandPath)
    $trace = @(Read-LiveLogTrace (Join-Path $fixture 'log-history-trace'))
    if ($reply.command_id -ne $command.id -or $lines -cnotcontains "From $from${dot}Before $before" -or
        $lines -cnotcontains 'preset journal result' -or
        !$trace[-1].EndsWith(" --since=@$startSecond --until=@$endSecond.999999 --unit='worker@demo.service'")) {
        throw "The snapshot used the wrong command window: $($trace[-1])"
    }
    if (((Control @('list')).sessions | Where-Object active).id -ne $local) {
        throw 'Capturing the command window changed the active pane'
    }
    $missing = Join-Path $State 'missing command.txt'
    Expect-CaptureFailure $missing $generation 'is not retained' ($source + @('--command-id',"$($command.id + 1)"))
    Expect-CaptureFailure $missing ($generation + 1) 'connection generation changed' ($source + @('--command-id',"$($command.id)"))
    if (Test-Path -LiteralPath $missing) { throw 'A missing or stale command produced a capture' }

    # The repeated Windows hour resolves differently on each side of the
    # offset change. The CLI must send the resolved --since/--until pair.
    foreach ($center in @(
        @{ At = '2026-11-01 01:30:00 -07:00'; Options = @(); From = 1793521650; Before = 1793521950 },
        @{ At = '2026-11-01T01:30:00.9-08:00'; Options = @('--window','7s'); From = 1793525397; Before = 1793525404 }
    )) {
        $path = Join-Path $State "around-$($center.From).txt"
        $null = Capture $path ($source + @('--around', $center.At) + $center.Options)
        $wire = @(Read-LiveLogTrace (Join-Path $fixture 'log-history-trace'))
        $last = $center.Before - 1
        $stamp = 'yyyy-MM-ddTHH:mm:sszzz'
        $startLabel = [DateTimeOffset]::FromUnixTimeSeconds($center.From).ToLocalTime().ToString($stamp, $invariant)
        $endLabel = [DateTimeOffset]::FromUnixTimeSeconds($center.Before).ToLocalTime().ToString($stamp, $invariant)
        $snapshot = [IO.File]::ReadAllLines($path)
        if (!$wire[-1].EndsWith(" --since=@$($center.From) --until=@${last}.999999 --unit='worker@demo.service'") -or
            $snapshot -cnotcontains "From $startLabel${dot}Before $endLabel" -or $snapshot -cnotcontains 'preset journal result') {
            throw "Incorrect window around $($center.At)"
        }
    }

    foreach ($preset in @(
        @{ Options = @('--last','15m'); Label = 'elapsed' },
        @{ Options = @('--today'); Label = 'today' }
    )) {
        $startedAt = [DateTimeOffset]::UtcNow.ToUnixTimeSeconds()
        $relativePath = Join-Path $State "$($preset.Label) snapshot.txt"
        $null = Capture $relativePath ($source + $preset.Options)
        $finishedAt = [DateTimeOffset]::UtcNow.ToUnixTimeSeconds()
        $trace = @(Read-LiveLogTrace (Join-Path $fixture 'log-history-trace'))
        if ($trace[-1] -notmatch " --since=@(\d+) --until=@(\d+)\.999999 --unit='worker@demo.service'$") {
            throw "The relative capture did not use absolute bounds: $($trace[-1])"
        }
        $fromTime = [DateTimeOffset]::FromUnixTimeSeconds([long]$Matches[1])
        $current = [DateTimeOffset]::FromUnixTimeSeconds([long]$Matches[2])
        if ($current.ToUnixTimeSeconds() -lt $startedAt -or $current.ToUnixTimeSeconds() -gt $finishedAt) {
            throw 'The relative capture did not include the current Windows second'
        }
        if ($preset.Label -eq 'elapsed') {
            if (($current.AddSeconds(1) - $fromTime).TotalSeconds -ne 900) {
                throw 'The elapsed capture did not span exactly 15 minutes'
            }
        } else {
            $midnight = $current.ToLocalTime().Date
            $zone = [TimeZoneInfo]::Local
            if ($fromTime.ToLocalTime().Date -ne $midnight) {
                throw 'Today did not start on the Windows local date'
            }
            if (!$zone.IsInvalidTime($midnight) -and !$zone.IsAmbiguousTime($midnight) -and
                $fromTime.ToLocalTime().TimeOfDay -ne [TimeSpan]::Zero) {
                throw 'Today did not start at local midnight'
            }
        }
        $fromLabel = $fromTime.ToLocalTime().ToString('yyyy-MM-ddTHH:mm:sszzz', $invariant)
        $beforeLabel = $current.AddSeconds(1).ToLocalTime().ToString('yyyy-MM-ddTHH:mm:sszzz', $invariant)
        $relative = [IO.File]::ReadAllLines($relativePath)
        if ($relative -cnotcontains "From $fromLabel${dot}Before $beforeLabel" -or
            $relative -cnotcontains 'preset journal result') {
            throw 'The relative capture did not save its resolved Windows range and log data'
        }
    }

    if (Find-Element 'Back to Health' -Visible) { throw 'Capturing logs opened the inventory sidebar' }
    $null = Control @('send-text','--pane',"$remote",'--no-paste','cli-log-capture-shell-still-live')
    $null = Control @('wait-for-text','--pane',"$remote",'--timeout','4','cli-log-capture-shell-still-live')

    $start = [DateTimeOffset]::FromUnixTimeSeconds($startSecond)
    $end = [DateTimeOffset]::FromUnixTimeSeconds($endSecond)
    $dockerStart = $start.UtcDateTime.ToString("yyyy-MM-ddTHH:mm:ss'Z'", $invariant)
    $dockerEnd = $end.UtcDateTime.ToString("yyyy-MM-ddTHH:mm:ss'.999999999Z'", $invariant)
    $journalWindow = "--since=@$startSecond --until=@$endSecond.999999"
    $serviceScan = 'LC_ALL=C SYSTEMD_COLORS=0 SYSTEMD_URLIFY=0 journalctl --system --no-pager --quiet --reverse --output=json ' +
        '--output-fields=_SYSTEMD_UNIT,UNIT,OBJECT_SYSTEMD_UNIT,COREDUMP_UNIT,_PID,_UID,MESSAGE_ID --lines=2049'
    [IO.File]::WriteAllText((Join-Path $fixture 'journal-services-command'), "$serviceScan $journalWindow")
    [IO.File]::WriteAllLines((Join-Path $fixture 'log-history-command-windows'), [string[]]@(
        $journalWindow,
        "--since=$dockerStart --until=$dockerEnd"
    ))
    [IO.File]::WriteAllText((Join-Path $fixture 'log-history-mode'), 'command-window')
    $localStart = $start.ToLocalTime().ToString('yyyy-MM-dd HH:mm:ss zzz', $invariant)
    $localEnd = $end.AddSeconds(1).ToLocalTime().ToString('yyyy-MM-dd HH:mm:ss zzz', $invariant)
    $scope = "From $localStart${dot}Before $localEnd"
    $selectedDeploy = "Selected, fixture deploy${dot}exit 17"
    $null = Control @('focus-pane','--pane',"$remote")
    Run-Palette 'Command history'
    $null = Wait-Until 'the failed command is selected in history' { Find-Element $selectedDeploy $button }

    Open-CommandLog 'System journal'
    $null = Wait-Until 'the log sidebar shows the Windows local time range' { Find-Element $scope }
    $null = Wait-Until 'the command stays visible beside the log sidebar' { Find-Element $selectedDeploy $button -Visible }
    $null = Wait-Until 'the system journal shows the command window record' {
        (Read-DisplayedHealthLog $window) -like '*command window journal event*'
    }
    Click-LogControl 'Back to command history'
    $null = Wait-Until 'closing logs keeps the command selected' {
        (Find-Element $selectedDeploy $button -Visible) -and !(Find-Element 'Close SSH Health' $button)
    }

    Open-CommandLog 'Service journal'
    $retiredService = 'Journal for worker@demo.service'
    $currentService = 'Journal for worker@next.service'
    $null = Wait-Until 'the command interval includes the retired worker but excludes its replacement' {
        (Find-Element $scope) -and (Find-Element $retiredService $button) -and !(Find-Element $currentService $button)
    }
    Select-NativeComboItem 'Service list' 'Current services' -Close
    $null = Wait-Until 'the current service list shows the replacement worker' {
        (Find-Element $currentService $button) -and !(Find-Element $retiredService $button)
    }
    Select-NativeComboItem 'Service list' 'Services in interval' -Close
    Click-LogControl $retiredService
    $null = Wait-Until 'service journal uses the selected command range' {
        (Find-Element $scope) -and (Read-DisplayedHealthLog $window) -like '*command window journal event*'
    }
    Click-LogControl "earlier test${dot}exit 0"
    $null = Wait-Until 'changing the selected command closes the old log view' {
        (Find-Element "Selected, earlier test${dot}exit 0" $button) -and !(Find-Element 'Close SSH Health' $button)
    }

    Click-LogControl "fixture deploy${dot}exit 17"
    Open-CommandLog 'Docker logs'
    Click-LogControl 'Logs for web'
    $null = Wait-Until 'Docker logs use the command range and include stderr' {
        (Find-Element $scope) -and (Read-DisplayedHealthLog $window) -like '*command window docker stderr*'
    }
    $null = Control @('focus-pane','--pane',"$local")
    $null = Wait-Until 'changing tabs closes the command-scoped log view' {
        !(Find-Element 'Close SSH Health' $button)
    }
} catch {
    $labels = Get-NativeTextLabels | Select-Object -First 35
    $events = if ($fixture) {
        @(
            Read-LiveLogTrace (Join-Path $fixture 'log-history-trace')
            Read-LiveLogTrace (Join-Path $fixture 'journal-services-trace')
        ) -join "`n"
    }
    throw "$_`nScope: $scope`nLabels: $($labels -join ' | ')`nSSH trace:`n$events"
} finally {
    Close-FixtureApp $app
}
