param([Parameter(Mandatory)][string]$Gui, [Parameter(Mandatory)][string]$Cli,
      [Parameter(Mandatory)][string]$State)
. (Join-Path $PSScriptRoot 'support/mixed-tab-layout.ps1')
. (Join-Path $PSScriptRoot 'support/ssh-docker.ps1')
. (Join-Path $PSScriptRoot 'support/ssh-log-follow.ps1')
. (Join-Path $PSScriptRoot 'support/analysis.ps1')
. (Join-Path $PSScriptRoot 'support/inspection-logs.ps1')
$edit = [System.Windows.Automation.ControlType]::Edit

$fixture = [IO.File]::ReadAllText((Join-Path $State 'fixture-root'))
$trace = Join-Path $fixture 'docker-trace'
$mode = Join-Path $fixture 'docker-usage-mode'
$value = [System.Windows.Automation.ValuePattern]::Pattern
$dot = ' ' + [char]0xb7 + ' '

function Get-UsageRequests {
    Read-LiveLogTrace $trace | Where-Object { $_ -like '*docker container stats *' }
}

function Wait-ContainerUsage([string]$Action) {
    $null = Wait-Until "$Action with the original peak readings" {
        (Find-Element $Action $button) -and (Find-Element $peak) -and
            (Find-Element "CPU history${dot}Peak 218.75%") -and
            (Find-Element "Memory limit usage history${dot}Peak 12.50%")
    }
}

$app = Start-Process -FilePath $Gui -ArgumentList @('--profiles',('"' + $profiles + '"'),'--profile','palette-ssh') -WindowStyle Hidden -PassThru -RedirectStandardError (Join-Path $State 'gui.log')
try {
    $window = Wait-InputWindow
    $null = Wait-Until 'control pipe' { Test-Path -LiteralPath (Get-ControlManifestPath $app.Id) }
    $first = (Control @('list')).sessions[0].id
    $generation = (Control @('wait-ssh-connected','--pane',"$first",'--timeout','15')).connection_generation
    Run-Palette 'SSH Health'
    Click-Docker 'Docker containers'
    $null = Wait-Until 'initial Docker list' { Find-Element '5 of 5 containers' }
    (Find-Element 'Filter Docker containers').GetCurrentPattern($value).SetValue('nginx restarting')
    $null = Wait-Until 'one filtered container' { Find-Element '1 of 5 containers' }
    Click-Docker 'Inspect container web'
    Click-Docker 'Start live usage'
    $peak = Wait-Until 'the initial CPU peak and its timestamp' {
        Get-NativeTextLabels | Where-Object { $_ -like "CPU peak${dot}218.75% at *" } | Select-Object -First 1
    }
    [IO.File]::WriteAllText($mode, 'hold')
    $held = Wait-Until 'automatic usage refresh' {
        $requests = @(Get-UsageRequests)
        if ($requests.Count -eq 2) { $requests[1].Split(' ')[0] }
    }

    $peer = (Control @('open-ssh-shell','--pane',"$first",'--connection-generation',"$generation",'--axis','columns','--activate')).pane
    $null = Control @('wait-ssh-connected','--pane',"$peer",'--timeout','15')
    Wait-Focus $peer
    [IO.File]::WriteAllText($mode, 'ok')
    Wait-ContainerUsage 'Pause live usage'
    $null = Wait-Until 'original poll canceled and a lower reading sampled on the sibling' {
        (Read-LiveLogTrace (Join-Path $fixture 'health-trace') | Where-Object { $_ -ceq "close $held" }) -and
            (Get-NativeTextLabels | Where-Object { $_.Contains("CPU${dot}23.75%") })
    }
    Click-Docker 'Pause live usage'
    Wait-ContainerUsage 'Resume live usage'
    $count = @(Get-UsageRequests).Count
    $null = Control @('focus-pane','--pane',"$first")
    Wait-Focus $first
    Wait-ContainerUsage 'Resume live usage'
    if (@(Get-UsageRequests).Count -ne $count) { throw 'Switching panes restarted a paused poll' }

    $checks = 'Review container checks in SSH scratchpad'
    $container = [IO.File]::ReadAllText((Join-Path $fixture 'docker-id'))
    Click-Docker ('Review container snapshot with OpenRouter' + [char]0x2026)
    $draft = Read-AnalysisField 'OpenRouter request preview'
    # The last paused sample belongs to the sibling, not the earlier peak.
    if (!$draft.Contains('Status=running') -or !$draft.Contains('CPU=23.75%') -or
            $draft.Contains('218.75%') -or !$draft.Contains('Processes and threads=7') -or
            !$draft.Contains('Memory usage=12.50%') -or $draft.Contains($container) -or
            $draft -match 'nginx|/web|palette-ssh' -or (Find-Element 'Attach latest command output' $button)) {
        throw 'The review omitted paused measurements or included container identifiers or a terminal'
    }
    Set-Field 'OpenRouter request preview' 'Edited Docker snapshot'
    $null = Wait-Until 'the Docker reading is editable' {
        (Read-AnalysisField 'OpenRouter request preview') -ceq 'Edited Docker snapshot'
    }
    Click 'Go back in active view'
    Wait-Focus $first
    Wait-ContainerUsage 'Resume live usage'
    Click-Docker 'Return to snapshot review'
    if ((Read-AnalysisField 'OpenRouter request preview') -cne 'Edited Docker snapshot') {
        throw 'Returning to the paused container lost the edited draft'
    }
    Click 'Go back in active view'
    Wait-Focus $first
    Wait-ContainerUsage 'Resume live usage'
    if (@(Get-UsageRequests).Count -ne $count) { throw 'Opening a review restarted the paused poll' }
    Click-Docker $checks
    $null = Wait-Until 'the two command drafts are scoped to the full container ID' {
        $stateCheck = Read-AnalysisField 'Scratchpad command'
        $usageCheck = Read-AnalysisField 'Scratchpad command 2'
        $stateCheck.Contains('docker container inspect') -and $stateCheck.EndsWith(" w11term-docker-check $container") -and
            $usageCheck.Contains('stats --no-stream --no-trunc') -and $usageCheck.EndsWith(" w11term-docker-check $container") -and
            (Find-Element 'Run 2 together' $button) -and !(Find-Element 'Fill check placeholders' $button)
    }
    $originalUsage = Read-AnalysisField 'Scratchpad command 2'
    Set-Field 'Scratchpad command' 'docker container port {{container}}'
    Click 'Fill check placeholders'
    Click 'Use inspected container ID'
    $null = Wait-Until 'the mixed preview distinguishes the untouched Docker script' {
        (Find-Element "docker container port $container") -and
            (Find-Element "Check 2${dot}Multiline script unchanged") -and
            !(Find-Element 'Value for .ID' $edit) -and !(Find-Element 'Run 2 together' $button)
    }
    Click 'Apply to checks'
    $null = Wait-Until 'only the first check changed' {
        (Read-AnalysisField 'Scratchpad command') -ceq "docker container port $container" -and
            (Read-AnalysisField 'Scratchpad command 2') -ceq $originalUsage
    }
    Click 'Undo replacement'
    $null = Wait-Until 'undo restores the single-line template without changing the script' {
        (Read-AnalysisField 'Scratchpad command') -ceq 'docker container port {{container}}' -and
            (Read-AnalysisField 'Scratchpad command 2') -ceq $originalUsage
    }
    Set-Field 'Scratchpad command 2' 'docker container top {{container}}'
    Click 'Fill check placeholders'
    Click 'Use inspected container ID'
    $null = Wait-Until 'both previews use the entire ID instead of the ambiguous prefix' {
        (Find-Element "docker container port $container`ndocker container top $container") -and
            !(Find-Element 'Run 2 together' $button)
    }
    Click 'Apply to checks'
    $null = Wait-Until 'the filled commands remain editable' {
        (Read-AnalysisField 'Scratchpad command') -ceq "docker container port $container" -and
            (Read-AnalysisField 'Scratchpad command 2') -ceq "docker container top $container"
    }
    Click 'Cancel'
    $null = Wait-Until 'the container drafts are dismissed' { !(Find-Element 'Scratchpad command' $edit) }
    Click 'Go back in active view'
    Wait-Focus $first
    Wait-ContainerUsage 'Resume live usage'
    if (@(Get-UsageRequests).Count -ne $count) { throw 'The scratchpad restarted a paused monitor' }

    Click-Docker $checks
    $null = Wait-Until 'both built-in container checks reopen after cancel' {
        (Read-AnalysisField 'Scratchpad command').Contains('docker container inspect') -and
            (Read-AnalysisField 'Scratchpad command 2').Contains('docker container stats') -and
            (Find-Element 'Run 2 together' $button)
    }
    [IO.File]::WriteAllText((Join-Path $fixture 'approve-container-checks'), '')
    Click 'Run 2 together'
    Click 'Include local summaries only'
    $null = Wait-Until 'the summary draft omits the container ID, commands and raw lines' {
        $text = Read-AnalysisField 'Scratchpad results'
        $text.Contains('Result 1' + $dot + 'Local summary' + $dot + 'Container running') -and
            $text.Contains('Health healthy') -and $text.Contains('Restarts 3') -and
            $text.Contains('Result 2' + $dot + 'Local summary' + $dot + 'Container CPU 218.75%') -and
            $text.Contains('Memory 8.0 MiB of 64.0 MiB (12.50%)') -and $text.Contains('Tasks 7') -and
            $text.Contains('Network totals RX 1020 B / TX 0 B') -and $text.Contains('Block totals read 3.9 MiB / written 512 B') -and
            $text -notmatch 'aaaaaaaa|w11term|docker|State:|Memory:|Network I/O:' -and
            !(Find-Element 'Send reviewed request' $button)
    }
    Click 'Remove scratchpad results'
    Click 'Go back in active view'
    Wait-Focus $first
    Wait-ContainerUsage 'Resume live usage'
    if (@(Get-UsageRequests).Count -ne $count) { throw 'Running checks restarted the paused monitor' }

    Click-Docker 'Use inspection as baseline'
    $null = Wait-Until 'Docker inspection pinned' { Find-Element 'Clear inspection baseline' $button }
    $fresh = @{ id=$container; name='/web'; status='restarting'; image='nginx:latest';
        restarts=4; memory=33554432; mounts=@(); networks=@() } | ConvertTo-Json -Compress
    [IO.File]::WriteAllText((Join-Path $fixture 'docker-inspect'), $fresh)
    Click-Docker 'Refresh container details'
    Set-NativeExpansion 'Changes since pinned inspection' $true
    $arrow = ' ' + [char]0x2192 + ' '
    $null = Wait-Until 'updated state and newly available memory limit exclude live usage' {
        $rows = (Get-NativeTextLabels) -join ' '
        $rows.Contains("State$($dot)running$($arrow)restarting") -and
            $rows.Contains("Memory limit$($dot)Unavailable$($arrow)32.0 MiB") -and
            $rows.Contains("Restarts$($dot)Unavailable$($arrow)4")
    }
    $span = Get-InspectionWindow
    $since = $span.From.ToUnixTimeSeconds()
    $through = $span.Last.ToUnixTimeSeconds()
    $rangeTrace = Join-Path $fixture 'docker-events-range-trace'
    $recentTrace = Join-Path $fixture 'docker-events-trace'
    $eventRows = foreach ($row in @(
        @{ action = 'outside-before'; time = $since - 1 },
        @{ action = 'oom'; time = $since },
        @{ action = 'die'; time = $through; exit_code = '137' },
        @{ action = 'outside-after'; time = $through + 1 }
    )) {
        $row.id = $container
        $row.kind = 'container'
        $row.time_nano = if ($row.action -eq 'oom') { $since * [long]1000000000 + 375000000 } else { 0 }
        $row | ConvertTo-Json -Compress
    }
    [IO.File]::WriteAllLines((Join-Path $fixture 'docker-events-range'), [string[]]$eventRows)
    [IO.File]::WriteAllText((Join-Path $fixture 'docker-events-range-window'), "$since $through")
    [IO.File]::WriteAllText((Join-Path $fixture 'docker-events-range-release'), '')
    [IO.File]::WriteAllText((Join-Path $fixture 'docker-events-mode'), 'empty')
    [IO.File]::WriteAllText($rangeTrace, '')
    [IO.File]::WriteAllText($recentTrace, '')
    Click-Docker 'Container events'
    $checkRange = {
        $text = Get-DockerEventHistory
        $text -and $text.Contains("die$($dot)Exit 137") -and $text.Contains('oom') -and
            !$text.Contains('outside-') -and (Find-Element $span.Caption) -and
            (Find-Element 'Back to container details' $button)
    }
    $null = Wait-Until 'the pinned comparison opens at its exact event range' $checkRange
    if (Read-LiveLogTrace $recentTrace) { throw 'Opening a pinned window read recent events too' }
    $culture = [Globalization.CultureInfo]::InvariantCulture
    $oom = "2$($dot)oom$($dot)" + $span.From.ToString('HH:mm:ss', $culture)
    Select-NativeComboItem 'Docker event for logs' $oom -Close
    $stamp = $span.From.UtcDateTime.ToString('yyyy-MM-ddTHH:mm:ss', $culture)
    $eventStart = $span.From.AddSeconds(-150).UtcDateTime.ToString('yyyy-MM-ddTHH:mm:ssZ', $culture)
    $eventEnd = $span.From.AddSeconds(149).UtcDateTime.ToString('yyyy-MM-ddTHH:mm:ss', $culture)
    foreach ($scope in 'Container logs','Kernel journal','System journal') {
        $logTrace = Join-Path $fixture 'log-history-trace'
        [IO.File]::WriteAllText($logTrace, '')
        $eventsText = "${stamp}.250Z early`n${stamp}.400Z nearest $scope"
        if ($scope -eq 'Container logs') {
            $expected = "LC_ALL=C docker container logs --timestamps --since=$eventStart --until=$eventEnd.999999999Z -- $container"
            [IO.File]::WriteAllText((Join-Path $fixture 'log-history-mode'), 'docker-windows')
            [IO.File]::WriteAllText((Join-Path $fixture 'log-history-docker-windows'), $expected)
            [IO.File]::WriteAllText((Join-Path $fixture 'log-history-docker-0-stdout'), $eventsText)
            [IO.File]::WriteAllText((Join-Path $fixture 'log-history-docker-0-stderr'), '')
        } else {
            $expected = "--since=@$($since - 150) --until=@$($since + 149).999999 --system"
            if ($scope -eq 'Kernel journal') { $expected += ' -- _TRANSPORT=kernel' }
            [IO.File]::WriteAllText((Join-Path $fixture 'log-history-mode'), 'journal-windows')
            [IO.File]::WriteAllText((Join-Path $fixture 'log-history-journal-windows'), $expected)
            [IO.File]::WriteAllText((Join-Path $fixture 'log-history-journal-window-0'), $eventsText)
        }
        Invoke-Button (Get-ScrollableMenuAction 'Logs around selected event' $scope -VisibleItem)
        $null = Wait-Until "$scope opens at the nearest event line in the five-minute window" {
            (Find-Element 'Back to container events' $button) -and (Find-Element 'Showing line 2') -and
                (Find-Element '25 ms after event') -and (Read-DisplayedHealthLog $window) -like "*nearest $scope*"
        }
        if ([IO.File]::ReadAllLines($logTrace).Length -ne 1) { throw "Unexpected $scope request count" }
        Click 'Go back in active view'
        $null = Wait-Until 'Back keeps the selection without rereading the event history' $checkRange
    }
    # The fixture's window handler owns all --since queries while enabled.
    # Give docker events --since=1h back to the Docker events handler.
    Remove-Item -LiteralPath (Join-Path $fixture 'log-history-mode')
    Select-NativeComboItem 'Container event window' 'Last hour' -Close
    $null = Wait-Until 'switching to recent events replaces the range' {
        (Find-Element "No retained events${dot}Last hour") -and !(Find-Element $span.Caption) -and
            !(Find-Element 'Logs around selected event' $button)
    }
    Select-NativeComboItem 'Container event window' 'Between inspections' -Close
    $null = Wait-Until 'the same event range can be reselected' $checkRange
    $ranges = @(Read-LiveLogTrace $rangeTrace | ForEach-Object { $_.Split(' ', 2)[1] })
    if ($ranges.Count -ne 2 -or ($ranges -cne "$since $through $container")) {
        throw "Unexpected inspection event requests: $($ranges -join ' / ')"
    }
    Click-Docker 'Back to container details'
    Wait-ContainerUsage 'Resume live usage'
    Set-NativeExpansion 'Changes since pinned inspection' $true
    Test-InspectionLog container $container
    Wait-ContainerUsage 'Resume live usage'
    if (!(Find-Element 'Clear inspection baseline' $button)) { throw 'Opening logs lost the pinned inspection' }
    Set-NativeExpansion 'Changes since pinned inspection' $true
    Click-Docker ('Review comparison' + [char]0x2026)
    $pair = Read-AnalysisField 'OpenRouter request preview'
    if (!$pair.Contains("Before$($dot)Pinned inspection") -or !$pair.Contains('Status=running') -or
            !$pair.Contains('Status=restarting') -or !$pair.Contains('RestartCount=4') -or
            $pair.Contains($container) -or $pair -match 'nginx|/web|CPU=|23.75%|218.75%') {
        throw 'The pinned Docker pair must exclude the identity, image and separate usage samples'
    }
    Set-Field 'OpenRouter request preview' 'Edited Docker comparison'
    $null = Wait-Until 'Docker comparison edits recorded' {
        (Read-AnalysisField 'OpenRouter request preview') -ceq 'Edited Docker comparison'
    }
    Click 'Go back in active view'
    Wait-Focus $first
    Wait-ContainerUsage 'Resume live usage'
    Set-NativeExpansion 'Changes since pinned inspection' $true
    Click-Docker 'Return to comparison review'
    if ((Read-AnalysisField 'OpenRouter request preview') -cne 'Edited Docker comparison') {
        throw 'The comparison draft did not survive Back'
    }
    Click 'Go back in active view'
    Wait-Focus $first
    Wait-ContainerUsage 'Resume live usage'
    if (@(Get-UsageRequests).Count -ne $count) { throw 'Comparing details restarted a paused monitor' }

    Click-Docker 'Back to containers'
    $null = Wait-Until 'a fresh list with the original filter' {
        $field = Find-Element 'Filter Docker containers'
        $field -and $field.GetCurrentPattern($value).Current.Value -ceq 'nginx restarting' -and
            (Find-Element '1 of 5 containers')
    }
    Click-Docker 'Inspect container web'
    $null = Wait-Until 'a new inspection with no monitor or baseline' {
        (Find-Element 'Start live usage' $button) -and (Find-Element 'Use inspection as baseline' $button)
    }
    if (Get-NativeExpander 'Changes since pinned inspection') { throw 'A new visit inherited the pin' }
    if (Get-NativeExpander 'Changes since last inspection') { throw 'A new visit inherited the previous comparison' }
    $separate = (Control @('open','--profile','palette-ssh','--activate')).pane
    $null = Control @('wait-ssh-connected','--pane',"$separate",'--timeout','15')
    Wait-Focus $separate
    $null = Wait-Until 'the independent login gets its own unfiltered container list' {
        (Find-Element '5 of 5 containers') -and !(Find-Element 'Start live usage' $button)
    }
} finally {
    Close-FixtureApp $app
}
