[CmdletBinding()]
param([Parameter(Mandatory)][string]$Gui, [Parameter(Mandatory)][string]$Cli,
      [Parameter(Mandatory)][string]$State)
. (Join-Path $PSScriptRoot 'support/mixed-tab-layout.ps1')
. (Join-Path $PSScriptRoot 'support/ssh-log-follow.ps1')

$fixture = [IO.File]::ReadAllText((Join-Path $State 'fixture-root'))
$mode = Join-Path $fixture 'log-history-mode'
$trace = Join-Path $fixture 'log-history-trace'
$valuePattern = [System.Windows.Automation.ValuePattern]::Pattern
$invariant = [Globalization.CultureInfo]::InvariantCulture
$dot = ' ' + [char]0xb7 + ' '
$rangeButton = 'Time range' + [char]0x2026
$dash = [char]0x2013

function Click-History([string]$Name) {
    $scroll = @{ scroll = $null }
    Invoke-Button (Wait-Until "enabled '$Name'" {
        $item = Find-Element $Name $button
        if (!$item -or !$item.Current.IsEnabled) { return }
        if ($item.Current.IsOffscreen) {
            Move-NativeControlIntoView $item $scroll -HalfPage
        } else { $item }
    })
}

function Set-Field([string]$Name, [string]$Text) {
    $item = Wait-Until "'$Name' text field" { Find-Element $Name }
    $item.GetCurrentPattern($valuePattern).SetValue($Text)
}

function Load-LogRange([string]$Start, [string]$End, [string]$Scope, [switch]$PasteLabels) {
    $from = [DateTimeOffset]::Parse($Start, $invariant).ToLocalTime()
    $before = [DateTimeOffset]::Parse($End, $invariant).ToLocalTime()
    $fromLabel = $from.ToString('yyyy-MM-dd HH:mm:ss zzz', $invariant)
    $beforeLabel = $before.ToString('yyyy-MM-dd HH:mm:ss zzz', $invariant)
    Click-History $rangeButton
    if ($PasteLabels) {
        Set-Field 'Log range from' $fromLabel
        Set-Field 'Log range before' $beforeLabel
    } else {
        Set-Field 'Log range from' ($from.ToString('yyyy-MM-dd HH:mm', $invariant))
        Set-Field 'Log range before' ($before.ToString('yyyy-MM-dd HH:mm', $invariant))
    }
    Click-History 'Load range'
    $expected = "From $fromLabel${dot}Before $beforeLabel"
    $null = Wait-Until 'loaded scope reflects both Windows time boundaries' {
        (Find-Element $Scope) -and (Find-Element $expected)
    }
}

function Load-LogPreset([string]$Name, [int]$TraceIndex) {
    Click-History $rangeButton
    $openedAt = [DateTimeOffset]::UtcNow.ToUnixTimeSeconds()
    Select-NativeComboItem 'Log range preset' $Name
    $range = Wait-Until "the '$Name' preset loads a bounded systemd range" {
        $requests = @(Read-LiveLogTrace $trace)
        if ($requests.Count -le $TraceIndex -or
            $requests[$TraceIndex] -notmatch " --since=@(\d+) --until=@(\d+)\.999999 --unit='worker@demo.service'\z") {
            return
        }
        $from = [DateTimeOffset]::FromUnixTimeSeconds([long]$Matches[1])
        $before = [DateTimeOffset]::FromUnixTimeSeconds([long]$Matches[2] + 1)
        $fromLabel = $from.ToLocalTime().ToString('yyyy-MM-dd HH:mm:ss zzz', $invariant)
        $beforeLabel = $before.ToLocalTime().ToString('yyyy-MM-dd HH:mm:ss zzz', $invariant)
        if ((Find-Element "From $fromLabel${dot}Before $beforeLabel") -and
            (Read-DisplayedHealthLog $window) -like '*preset journal result*') {
            [pscustomobject]@{ From = $from; Before = $before }
        }
    }
    $finishedAt = [DateTimeOffset]::UtcNow.ToUnixTimeSeconds()
    $exclusive = $range.Before.ToUnixTimeSeconds()
    if ($exclusive -lt ($openedAt + 1) -or $exclusive -gt ($finishedAt + 1)) {
        throw "The '$Name' preset did not use the current time"
    }
    $range
}

$app = Start-Process -FilePath $Gui -ArgumentList @('--profiles',('"' + $profiles + '"'),'--profile','palette-ssh') -WindowStyle Hidden -PassThru -RedirectStandardError (Join-Path $State 'gui.log')
try {
    $window = Wait-InputWindow
    $null = Wait-Until 'control pipe' { Test-Path -LiteralPath (Get-ControlManifestPath $app.Id) }
    $remote = (Control @('list')).sessions[0].id
    $generation = (Control @('wait-ssh-connected','--pane',"$remote",'--timeout','15')).connection_generation
    Invoke-NativeMenuAction 'Tab menu' 'SSH Health'
    Click-History 'Docker containers'
    Click-History 'Logs for web'

    $reversed = @(
        @{ From = '2025-12-31T16:10:00-08:00'; Before = '2026-01-01T00:05:00Z' }
        @{ From = '2025-11-02 01:30:00 -08:00'; Before = '2025-11-02 01:30:00 -07:00' }
    )
    foreach ($bounds in $reversed) {
        Click-History $rangeButton
        Set-Field 'Log range from' $bounds.From
        Set-Field 'Log range before' $bounds.Before
        Click-History 'Load range'
        $null = Wait-Until "reversed instants $($bounds.From) and $($bounds.Before) are rejected" {
            Find-Element 'From must be earlier than Before'
        }
        if (([IO.File]::ReadAllLines($trace)).Count -ne 0) { throw 'An invalid range ran a remote command' }
        Click-History 'Cancel'
    }

    Load-LogRange '2026-01-01T00:05:00Z' '2026-01-01T00:10:00Z' "Container logs${dot}historical range"
    $null = Wait-Until 'latest page of the large range' {
        (Find-Element "Lines 19972${dash}20003 of 20003") -and
            (Read-DisplayedHealthLog $window) -like '*historical docker final marker*'
    }
    $follow = Find-Element 'Follow log' $button
    if (!$follow -or $follow.Current.IsEnabled) { throw 'Follow should be disabled in a historical range' }
    Click-History 'First log page'
    $null = Wait-Until 'first disk-backed page' {
        (Find-Element "Lines 1${dash}32 of 20003") -and
            (Read-DisplayedHealthLog $window) -like '*historical docker stdout*'
    }
    Click-History 'Later lines'
    $null = Wait-Until 'next disk-backed page' { Find-Element "Lines 33${dash}64 of 20003" }
    Click-History 'Earlier lines'
    $null = Wait-Until 'previous disk-backed page' { Find-Element "Lines 1${dash}32 of 20003" }
    Click-History 'Last log page'
    $null = Wait-Until 'jump back to the latest page' { Find-Element "Lines 19972${dash}20003 of 20003" }

    Set-Field 'Find in container logs' 'historical docker'
    Click-History 'Find'
    $null = Wait-Until 'whole-range search counts both ends and stderr' { Find-Element "Match 1 of 3${dot}line 1" }
    Click-History 'Next match'
    $null = Wait-Until 'seek stderr in the whole-range results' { Find-Element "Match 2 of 3${dot}line 2" }
    Click-History 'Next match'
    $null = Wait-Until 'seek to a match beyond the former response limit' {
        (Find-Element "Match 3 of 3${dot}line 20003") -and
            (Read-DisplayedHealthLog $window) -like '*historical docker final marker*'
    }
    Click-History $rangeButton
    Select-NativeComboItem 'Log range preset' ('Around a timestamp' + [char]0x2026) -Close
    $second = [DateTimeOffset]::Parse('2026-01-01T00:09:59Z', $invariant).ToLocalTime()
    $expectedEvent = $second.ToString("yyyy-MM-dd'T'HH:mm:ss", $invariant) + '.999999999' + $second.ToString('zzz', $invariant)
    $null = Wait-Until 'the highlighted Docker match preserves nanoseconds and the local offset' {
        $eventField = Find-Element 'Log event time'
        $eventField -and $eventField.GetCurrentPattern($valuePattern).Current.Value -ceq $expectedEvent
    }
    Click-History 'Cancel'
    $null = Wait-Until 'cancel keeps the selected match' {
        (Find-Element $rangeButton $button) -and (Find-Element "Match 3 of 3${dot}line 20003")
    }
    if (@(Read-LiveLogTrace $trace).Count -ne 1) { throw 'Previewing the selected time queried SSH' }
    $peer = (Control @('open-ssh-shell','--pane',"$remote",'--connection-generation',"$generation",'--axis','columns','--activate')).pane
    $null = Control @('wait-ssh-connected','--pane',"$peer",'--timeout','15')
    Wait-Focus $peer
    $null = Wait-Until 'the sibling keeps the last result on disk and its scope' {
        $follow = Find-Element 'Follow log' $button
        $follow -and !$follow.Current.IsEnabled -and (Find-Element "Match 3 of 3${dot}line 20003") -and
            (Find-Element "Container logs${dot}historical range") -and
            (Read-DisplayedHealthLog $window) -like '*historical docker final marker*'
    }
    Click-History 'Previous match'
    $null = Wait-Until 'search can jump back to the earlier match' {
        (Find-Element "Match 2 of 3${dot}line 2") -and
            (Read-DisplayedHealthLog $window) -like '*historical docker stderr*'
    }
    $null = Control @('focus-pane','--pane',"$remote")
    Wait-Focus $remote
    $null = Wait-Until 'return keeps the new disk page without reloading the range' {
        (Find-Element "Match 2 of 3${dot}line 2") -and
            (Read-DisplayedHealthLog $window) -like '*historical docker stderr*' -and @(Read-LiveLogTrace $trace).Count -eq 1
    }
    Set-Field 'Find in container logs' 'historical docker stderr'
    Click-History 'Find'
    $null = Wait-Until 'search finds the older Docker event from stderr' {
        Find-Element "Match 1 of 1${dot}line 2"
    }

    [IO.File]::WriteAllText($mode, 'overflow')
    Click-History 'Refresh container logs'
    $null = Control @('send-text','--pane',"$remote",'--no-paste','history-shell-still-live')
    $null = Control @('wait-for-text','--pane',"$remote",'--timeout','4','history-shell-still-live')
    $null = Wait-Until 'an oversized range reports a limit and retains the last searchable result' {
        $status = Find-Element "Previous result${dot}Remote SSH Docker log history output exceeds its byte limit"
        $status -and (Find-Element "Match 1 of 1${dot}line 2")
    } -TimeoutSeconds 32
    Set-Field 'Find in container logs' 'historical docker final marker'
    Click-History 'Find'
    $null = Wait-Until 'the previous capture is still searchable after overflow' {
        (Find-Element "Match 1 of 1${dot}line 20003") -and
            (Read-DisplayedHealthLog $window) -like '*historical docker final marker*'
    }
    [IO.File]::WriteAllText($mode, 'ok')
    Click-History 'Recent logs'
    $null = Wait-Until 'recent tail and follow are restored' {
        $item = Find-Element 'Follow log' $button
        $item -and $item.Current.IsEnabled -and !(Find-Element 'Recent logs' $button)
    }

    Click-History 'Back to containers'
    Click-History 'Back to Health'
    Click-History 'Systemd services'
    Click-History 'Journal for worker@demo.service'
    Load-LogRange '2026-07-01T00:05:00Z' '2026-07-01T00:10:00Z' "Service journal${dot}historical range" -PasteLabels
    Set-Field 'Find in service journal' 'historical journal record'
    Click-History 'Find'
    $null = Wait-Until 'search finds the older systemd entry' { Find-Element "Match 1 of 1${dot}line 1" }

    [IO.File]::WriteAllText($mode, 'presets')
    $recent = Load-LogPreset 'Last 15 minutes' 3
    if (($recent.Before - $recent.From).TotalSeconds -ne 900) {
        throw 'The fifteen-minute preset returned a different interval'
    }
    $null = Wait-Until 'the Windows clock advances beyond the selected interval' {
        [DateTimeOffset]::UtcNow -gt $recent.Before
    }
    Click-History 'Refresh service journal'
    $null = Wait-Until 'refresh submits the same preset interval' {
        @(Read-LiveLogTrace $trace).Count -eq 5
    }

    $today = Load-LogPreset 'Today' 5
    $localDay = $today.Before.AddSeconds(-1).ToLocalTime().Date
    if ($today.From.ToLocalTime().Date -ne $localDay) {
        throw 'Today used a different calendar date than Windows'
    }
    $zone = [TimeZoneInfo]::Local
    if (!$zone.IsInvalidTime($localDay)) {
        $offset = if ($zone.IsAmbiguousTime($localDay)) {
            $zone.GetAmbiguousTimeOffsets($localDay) | Sort-Object -Descending | Select-Object -First 1
        } else {
            $zone.GetUtcOffset($localDay)
        }
        if ($today.From -ne [DateTimeOffset]::new($localDay, $offset)) {
            throw 'Today did not begin at Windows local midnight'
        }
    }

    Click-History $rangeButton
    Set-Field 'Log range from' '2026-06-30T00:05:00Z'
    $around = 'Around a timestamp' + [char]0x2026
    Select-NativeComboItem 'Log range preset' $around -Close
    $null = Wait-Until 'the centered editor defaults to five minutes' {
        $inputField = Find-Element 'Log window duration'
        $inputField -and $inputField.GetCurrentPattern($valuePattern).Current.Value -ceq '5m'
    }
    Set-Field 'Log event time' '2026-11-01 01:30:00 -08:00'
    Set-Field 'Log window duration' '0s'
    Click-History 'Load range'
    $null = Wait-Until 'invalid duration stays editable' {
        Find-Element 'Use a positive duration such as 30s, 5m, 1h or 1d.'
    }
    Select-NativeComboItem 'Log range preset' ('From and before' + [char]0x2026) -Close
    $null = Wait-Until 'manual bounds are separate from the event time' {
        $startField = Find-Element 'Log range from'
        $startField -and $startField.GetCurrentPattern($valuePattern).Current.Value -ceq '2026-06-30T00:05:00Z'
    }
    Select-NativeComboItem 'Log range preset' $around -Close
    $null = Wait-Until 'switching back preserves the event offset' {
        $eventField = Find-Element 'Log event time'
        $eventField -and $eventField.GetCurrentPattern($valuePattern).Current.Value -ceq '2026-11-01 01:30:00 -08:00'
    }
    if (@(Read-LiveLogTrace $trace).Count -ne 6) { throw 'Editing the range queried SSH' }
    Set-Field 'Log window duration' '7s'
    $unitWindow = "--since=@1793525397 --until=@1793525403.999999 --unit='worker@demo.service'"
    [IO.File]::WriteAllText((Join-Path $fixture 'log-history-journal-windows'), $unitWindow)
    $rows = ("2026-11-01T09:29:59+0000 earlier`n" * 45) + "2026-11-01T09:30:00+0000 event marker`n" + ("2026-11-01T09:30:02+0000 later`n" * 80)
    [IO.File]::WriteAllText((Join-Path $fixture 'log-history-journal-window-0'), $rows)
    [IO.File]::WriteAllText($mode, 'journal-windows')
    Click-History 'Load range'
    $startLabel = [DateTimeOffset]::FromUnixTimeSeconds(1793525397).ToLocalTime().ToString('yyyy-MM-dd HH:mm:ss zzz', $invariant)
    $endLabel = [DateTimeOffset]::FromUnixTimeSeconds(1793525404).ToLocalTime().ToString('yyyy-MM-dd HH:mm:ss zzz', $invariant)
    $null = Wait-Until 'the event window opens at the selected time several pages before the end' {
        (Find-Element "From $startLabel${dot}Before $endLabel") -and
            (Find-Element 'Showing line 46') -and (Find-Element 'At event time') -and
            (Read-DisplayedHealthLog $window) -like '*event marker*'
    }
    [IO.File]::WriteAllText($mode, 'presets')
    $earlier = [DateTimeOffset]::FromUnixTimeSeconds(1793525390).ToLocalTime().ToString('yyyy-MM-dd HH:mm:ss zzz', $invariant)
    Click-History $rangeButton
    Set-Field 'Log range from' 'invalid unsent edit'
    Select-NativeComboItem 'Log range preset' 'Previous time window'
    $null = Wait-Until 'one window earlier ends at the old start' {
        (Find-Element "From $earlier${dot}Before $startLabel") -and @(Read-LiveLogTrace $trace).Count -eq 8 -and
            !(Find-Element 'Showing line 46')
    }
    [IO.File]::WriteAllText((Join-Path $fixture 'log-history-journal-window-0'), "2026-11-01T09:30:00.350+0000 preset journal result`n")
    [IO.File]::WriteAllText($mode, 'journal-windows')
    Click-History $rangeButton
    Select-NativeComboItem 'Log range preset' 'Next time window'
    $null = Wait-Until 'one window later restores the event' {
        (Find-Element "From $startLabel${dot}Before $endLabel") -and @(Read-LiveLogTrace $trace).Count -eq 9
    }

    Set-Field 'Find in service journal' 'preset journal'
    Click-History 'Find'
    $null = Wait-Until 'original match before checking related journals' {
        Find-Element "Match 1 of 1${dot}line 1"
    }
    $bounds = '--since=@1793525397 --until=@1793525403.999999 --system'
    [IO.File]::WriteAllText((Join-Path $fixture 'log-history-journal-windows'), "$bounds`n$bounds -- _TRANSPORT=kernel")
    $early = "2026-11-01T09:29:59+0000 earlier`n" * 39
    $late = "2026-11-01T09:30:03+0000 later`n" * 75
    [IO.File]::WriteAllText((Join-Path $fixture 'log-history-journal-window-0'), $early + "2026-11-01T09:30:00.340+0000 system marker`n" + $late)
    [IO.File]::WriteAllText((Join-Path $fixture 'log-history-journal-window-1'), $early + "2026-11-01T09:30:00.400+0000 kernel marker`n" + $late)
    $other = 'Other journals for this time window'
    foreach ($kind in 'System','Kernel') {
        $distance = if ($kind -eq 'System') { '10 ms before event' } else { '50 ms after event' }
        $seek = @{ scroll = $null }
        $reveal = { Move-NativeControlIntoView (Find-Element $other $button) $seek -HalfPage }
        Invoke-Button (Get-NativeMenuAction $other "$kind journal" -Reveal $reveal -VisibleItem)
        $null = Wait-Until "$kind journal keeps the same time range" {
            (Find-Element "From $startLabel${dot}Before $endLabel") -and
                (Find-Element 'Back to original log' $button) -and !(Find-Element $other $button) -and
                (Find-Element 'Showing line 40') -and (Find-Element $distance) -and
                (Read-DisplayedHealthLog $window) -like "*$kind marker*"
        }
        Click-History 'Go back in active view'
        $null = Wait-Until 'Back restores the service match without another request' {
            (Find-Element "Match 1 of 1${dot}line 1") -and (Find-Element $other $button) -and
                (Read-DisplayedHealthLog $window) -like '*preset journal result*'
        }
    }
    $null = Control @('focus-pane','--pane',"$peer")
    Wait-Focus $peer
    $null = Wait-Until 'a sibling can revisit the same service capture and exact bounds' {
        (Find-Element "Match 1 of 1${dot}line 1") -and
            (Find-Element "From $startLabel${dot}Before $endLabel") -and (Find-Element $other $button)
    }
    $separate = (Control @('open','--profile','palette-ssh','--activate')).pane
    $null = Control @('wait-ssh-connected','--pane',"$separate",'--timeout','15')
    Wait-Focus $separate
    $null = Wait-Until 'a separate login to the same account has no historical result' {
        (Find-Element 'Journal for worker@demo.service' $button) -and
            !(Find-Element $rangeButton $button) -and !(Read-DisplayedHealthLog $window)
    }
} catch {
    throw "$($_.Exception.Message)$([char]10)$($_.ScriptStackTrace)"
} finally {
    Close-FixtureApp $app
}
