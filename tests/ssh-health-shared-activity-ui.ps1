param([Parameter(Mandatory)][string]$Gui, [Parameter(Mandatory)][string]$Cli,
      [Parameter(Mandatory)][string]$State)
. (Join-Path $PSScriptRoot 'support/mixed-tab-layout.ps1')
. (Join-Path $PSScriptRoot 'support/profile-controls.ps1')
. (Join-Path $PSScriptRoot 'support/ssh-log-follow.ps1')

$fixture = [IO.File]::ReadAllText((Join-Path $State 'fixture-root'))
$trace = Join-Path $fixture 'live-log-trace'
$output = Join-Path $fixture 'docker-activity-live-output'
$value = [System.Windows.Automation.ValuePattern]::Pattern
$dot = ' ' + [char]0xb7 + ' '

function Start-ActivityFollow([int]$Count) {
    $null = Wait-ProfileControl 'Follow Docker activity' $button -Invoke
    Wait-Until "activity follow channel $Count" {
        $opened = @(Read-LiveLogTrace $trace | Where-Object { $_ -like 'activity-follow * 1h' })
        if ($opened.Count -eq $Count) { $opened[-1].Split(' ')[1] }
    }
}

function Wait-Activity([string]$Count, [string]$Marker, [string]$Status = 'Following Docker activity') {
    $null = Wait-Until "$Status with $Count captured events including $Marker" {
        $field = Find-Element 'Filter Docker activity'
        $field -and $field.GetCurrentPattern($value).Current.Value -ceq 'edge-' -and
            (Find-Element $Status) -and (Find-Element "$Count captured events") -and
            (Find-Element "network${dot}edge-first") -and (Find-Element "network${dot}$Marker") -and
            !(Find-Element "network${dot}unrelated")
    }
}

$app = Start-Process -FilePath $Gui -ArgumentList @('--profiles',('"' + $profiles + '"'),'--profile','palette-ssh') -WindowStyle Hidden -PassThru -RedirectStandardError (Join-Path $State 'gui.log')
try {
    $window = Wait-InputWindow
    $null = Wait-Until 'control pipe' { Test-Path -LiteralPath (Get-ControlManifestPath $app.Id) }
    $first = (Control @('list')).sessions[0].id
    $generation = (Control @('wait-ssh-connected','--pane',"$first",'--timeout','15')).connection_generation
    Run-Palette 'SSH Health'
    $null = Wait-ProfileControl 'Docker containers' $button -Invoke
    $null = Wait-Until 'the full Docker list' { Find-Element '5 of 5 containers' }
    (Find-Element 'Filter Docker containers').GetCurrentPattern($value).SetValue('nginx restarting')
    $null = Wait-Until 'a container filter specific to this login' { Find-Element '1 of 5 containers' }
    $null = Wait-ProfileControl 'Docker activity' $button -Invoke
    $null = Wait-Until 'retained network activity' { Find-Element "network${dot}edge-first" }
    (Find-Element 'Filter Docker activity').GetCurrentPattern($value).SetValue('edge-')
    $channel = Start-ActivityFollow 1
    Wait-Activity '1 of 1' 'edge-first'

    $peer = (Control @('open-ssh-shell','--pane',"$first",'--connection-generation',"$generation",'--axis','columns','--activate')).pane
    $peerGeneration = (Control @('wait-ssh-connected','--pane',"$peer",'--timeout','15')).connection_generation
    Wait-Focus $peer
    $event = '{"id":"edge-split","kind":"network","action":"connect","scope":"local","time":1782864310,"time_nano":1782864310000000000}'
    [IO.File]::AppendAllText($output, $event.Replace('edge-split','unrelated') + [Environment]::NewLine + $event + [Environment]::NewLine)
    Wait-Activity '2 of 3' 'edge-split'
    $null = Wait-ProfileControl 'Pause Docker activity' $button -Invoke
    Wait-LiveLogClose $trace $channel
    $null = Control @('focus-pane','--pane',"$first")
    Wait-Focus $first
    Wait-Activity '2 of 3' 'edge-split' 'Docker activity paused'

    $history = Join-Path $fixture 'log-history-mode'
    $logTrace = Join-Path $fixture 'log-history-trace'
    [IO.File]::WriteAllText($logTrace, '')
    [IO.File]::WriteAllText($history, 'journal-windows')
    [IO.File]::WriteAllText((Join-Path $fixture 'log-history-journal-windows'),
        '--since=@1782864160 --until=@1782864459.999999 --system -- _TRANSPORT=kernel')
    [IO.File]::WriteAllText((Join-Path $fixture 'log-history-journal-window-0'),
        "2026-07-01T00:05:09Z kernel: network interface ready")
    $networkMenu = "Logs around network${dot}edge-split${dot}connect"
    $option = Get-ScrollableMenuAction $networkMenu 'Kernel journal' -VisibleItem
    if (Find-Element 'Container logs' ([System.Windows.Automation.ControlType]::MenuItem) -Visible) {
        throw 'A network event cannot supply a container ID'
    }
    Invoke-Button $option
    $null = Wait-Until 'kernel journal anchored to the selected network event' {
        (Find-Element 'Back to Docker activity' $button) -and (Find-Element '1 s before event') -and
            (Read-DisplayedHealthLog $window) -like '*network interface ready*'
    }
    $null = Wait-ProfileControl 'Go back in active view' $button -Invoke
    Wait-Activity '2 of 3' 'edge-split' 'Docker activity paused'
    Remove-Item -LiteralPath $history

    $resumed = Start-ActivityFollow 2
    Wait-Activity '2 of 3' 'edge-split'
    $null = Control @('focus-pane','--pane',"$peer")
    Wait-Focus $peer
    Wait-Activity '2 of 3' 'edge-split'
    $null = Control @('close-pane','--pane',"$first")
    $null = Wait-Until 'only the sibling shell remains' {
        $remaining = @(Sessions)
        $remaining.Count -eq 1 -and $remaining[0].id -eq $peer
    }
    [IO.File]::AppendAllText($output, $event.Replace('edge-split','edge-after') + [Environment]::NewLine)
    Wait-Activity '3 of 4' 'edge-after'

    $id = 'f' * 64
    $die = '{"id":"' + $id + '","name":"edge-web","kind":"container","action":"die","exit_code":"137","time":1782864310,"time_nano":1782864310375000000}'
    [IO.File]::AppendAllText($output, $die + [Environment]::NewLine)
    Wait-Activity '4 of 5' 'edge-after'
    $query = 'edge- type:container action:die exit:137'
    (Find-Element 'Filter Docker activity').GetCurrentPattern($value).SetValue($query)
    $onlyExit = {
        $field = Find-Element 'Filter Docker activity'
        $field -and $field.GetCurrentPattern($value).Current.Value -ceq $query -and
            (Find-Element '1 of 5 captured events') -and (Find-Element "container${dot}edge-web") -and
            !(Find-Element "network${dot}edge-first")
    }
    $null = Wait-Until 'the exit filter narrows the live feed without restarting it' {
        (Find-Element 'Following Docker activity') -and (& $onlyExit)
    }
    [IO.File]::WriteAllText($history, 'docker-windows')
    [IO.File]::WriteAllText((Join-Path $fixture 'log-history-docker-windows'),
        "LC_ALL=C docker container logs --timestamps --since=2026-07-01T00:02:40Z --until=2026-07-01T00:07:39.999999999Z -- $id")
    [IO.File]::WriteAllText((Join-Path $fixture 'log-history-docker-0-stdout'),
        "2026-07-01T00:05:10.250Z before exit`n2026-07-01T00:05:10.400Z exited")
    [IO.File]::WriteAllText((Join-Path $fixture 'log-history-docker-0-stderr'), '')
    Invoke-Button (Get-ScrollableMenuAction "Logs around container${dot}edge-web${dot}die" 'Container logs' -VisibleItem)
    Wait-LiveLogClose $trace $resumed
    $null = Wait-Until 'a live container event pauses the feed and opens the exact container ID' {
        (Find-Element 'Back to Docker activity' $button) -and (Find-Element '25 ms after event') -and
            (Find-Element 'Showing line 2') -and (Read-DisplayedHealthLog $window) -like '*exited*'
    }
    $null = Wait-ProfileControl 'Back to Docker activity' $button -Invoke
    $null = Wait-Until 'Back restores the exact exit filter and selected evidence' {
        (Find-Element 'Docker activity paused') -and (& $onlyExit)
    }
    (Find-Element 'Filter Docker activity').GetCurrentPattern($value).SetValue('edge-')
    Wait-Activity '4 of 5' 'edge-after' 'Docker activity paused'
    if ([IO.File]::ReadAllLines($logTrace).Length -ne 2) { throw 'Expected one query per selected event' }
    Remove-Item -LiteralPath $history
    $resumed = Start-ActivityFollow 3
    Wait-Activity '4 of 5' 'edge-after'
    $arm = 'Pause on next matching Docker event'
    $cancel = 'Cancel Docker activity watch'
    $null = Wait-ProfileControl $arm $button -Invoke
    $null = Wait-Until 'watch active on an already populated feed' { Find-Element $cancel $button }
    (Find-Element 'Filter Docker activity').GetCurrentPattern($value).SetValue($query)
    $null = Wait-Until 'editing the filter cancels the watch without pausing' {
        (Find-Element $arm $button) -and (Find-Element 'Following Docker activity') -and (& $onlyExit)
    }
    $null = Wait-ProfileControl $arm $button -Invoke
    $null = Wait-ProfileControl $cancel $button -Invoke
    $null = Wait-ProfileControl $arm $button -Invoke
    $null = Wait-Until 'waiting for a new matching event' { Find-Element $cancel $button }
    $burst = @(
        $die.Replace('edge-web','edge-ok').Replace('"137"','"0"')
        $die.Replace('edge-web','edge-hit')
        $die.Replace('edge-web','edge-later')
    )
    [IO.File]::AppendAllLines($output, [string[]]$burst)
    Wait-LiveLogClose $trace $resumed
    $null = Wait-Until 'the watch keeps the first new match and stops before the second' {
        (Find-Element 'Paused on matching Docker event') -and (Find-Element '2 of 7 captured events') -and
            (Find-Element "container${dot}edge-hit") -and !(Find-Element "container${dot}edge-later") -and
            !(Find-Element 'Some Docker events were dropped or could not be read.') -and
            (Find-Element 'Follow Docker activity' $button)
    }
    $journal = Control @('events','--pane',"$peer",'--kind','ssh-docker-activity-match','--timeout','0')
    $entries = @($journal.journal.events)
    if ($entries.Count -ne 1 -or $entries[0].data.connection -ne $peerGeneration -or
        ($entries[0].data.PSObject.Properties.Name -join ',') -ne 'connection') {
        throw 'Expected only one generation-only Docker activity match alert'
    }
    (Find-Element 'Filter Docker activity').GetCurrentPattern($value).SetValue('edge-')
    $resumed = Start-ActivityFollow 4
    Wait-Activity '7 of 8' 'edge-after'
    $null = Wait-ProfileControl $arm $button -Invoke
    $null = Wait-Until 'separate-login reset starts with an active watch' { Find-Element $cancel $button }

    $separate = (Control @('open','--profile','palette-ssh','--activate')).pane
    $null = Control @('wait-ssh-connected','--pane',"$separate",'--timeout','15')
    Wait-Focus $separate
    Wait-LiveLogClose $trace $resumed
    $null = Wait-Until 'separate login drops activity and restores the unfiltered container list' {
        $field = Find-Element 'Filter Docker containers'
        $field -and $field.GetCurrentPattern($value).Current.Value -ceq '' -and
            (Find-Element '5 of 5 containers') -and !(Find-Element 'Filter Docker activity')
    }
} finally {
    Close-FixtureApp $app
}
