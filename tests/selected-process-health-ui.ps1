param([Parameter(Mandatory)][string]$Gui, [Parameter(Mandatory)][string]$Cli,
      [Parameter(Mandatory)][string]$State)
. (Join-Path $PSScriptRoot 'support/mixed-tab-layout.ps1')
. (Join-Path $PSScriptRoot 'support/analysis.ps1')
$env:W11TERM_TEST_COPY_FILE = Join-Path $State 'process-table.tsv'

$edit = [System.Windows.Automation.ControlType]::Edit
$value = [System.Windows.Automation.ValuePattern]::Pattern
$app = Start-Process -FilePath $Gui -ArgumentList @('--profiles', ('"' + $profiles + '"'), '--profile','palette-ssh','--cols','160') -WindowStyle Hidden -PassThru -RedirectStandardError (Join-Path $State 'gui.log')
try {
    $window = Wait-InputWindow
    $remote = (Sessions | Where-Object label -eq 'palette-ssh').id
    Wait-Text $remote 'selected-pid-ready'
    Wait-Focus $remote
    Select-NativeTerminalText 'palette-ssh' '42'
    Run-Palette 'Find selected PID in SSH Health'

    $null = Wait-Until 'only the exact selected PID appears in the process list' {
        $field = Find-Element 'Filter processes' $edit
        $field -and $field.GetCurrentPattern($value).Current.Value -ceq '42' -and
            (Find-Element '1 of 3 processes') -and (Find-Element 'PID 42') -and
            (Find-Element 'Inspect PID 42' $button) -and !(Find-Element 'Back to processes' $button) -and
            !(Find-Element 'PID 142') -and !(Find-Element 'PID 222')
    }

    function Select-ProcessCondition([string]$Choice, [switch]$AcrossPoll) {
        $item = Get-ScrollableMenuAction 'Quick process filters' $Choice -VisibleItem
        if ($AcrossPoll) {
            # Wait for the new reading to reach the UI. A probe in the SSH
            # trace only proves the request started. Allow a probe retry.
            $before = Wait-Until 'the current process sample time' {
                Get-NativeTextLabels | Where-Object { $_ -like 'Last sampled *' } | Select-Object -First 1
            }
            $null = Wait-Until 'process sampling while the quick filter menu is open' {
                Get-NativeTextLabels | Where-Object { $_ -like 'Last sampled *' -and $_ -cne $before } | Select-Object -First 1
            } 40
            $null = Wait-Until 'process list redraw with the quick filter menu still open' {
                Find-Element $Choice ([System.Windows.Automation.ControlType]::MenuItem) -Visible
            }
        }
        Invoke-Button $item
        $null = Wait-Until 'the process filter menu to close' {
            !(Find-Element $Choice ([System.Windows.Automation.ControlType]::MenuItem) -Visible)
        }
    }
    Select-ProcessCondition 'Running' -AcrossPoll
    $null = Wait-Until 'adding a condition retains the exact PID' {
        $field = Find-Element 'Filter processes' $edit
        $field -and $field.GetCurrentPattern($value).Current.Value -ceq 'pid:42 state:running' -and
            (Find-Element '0 of 3 processes')
    }
    Select-ProcessCondition ([char]0x2713 + ' Running')
    $null = Wait-Until 'removing a checked condition retains only the original PID' {
        $field = Find-Element 'Filter processes' $edit
        $field -and $field.GetCurrentPattern($value).Current.Value -ceq 'pid:42' -and
            (Find-Element '1 of 3 processes') -and (Find-Element 'PID 42')
    }
    Select-ProcessCondition 'Clear process filter'
    $null = Wait-Until 'clearing the PID filter restores the other processes from the sample' {
        $field = Find-Element 'Filter processes' $edit
        if (!$field) { return }
        $entry = $field.GetCurrentPattern($value)
        $entry.Current.Value -ceq '' -and (Find-Element '3 of 3 processes') -and (Find-Element 'PID 42') -and
            (Find-Element 'PID 142') -and (Find-Element 'PID 222')
    }
    Select-NativeComboItem 'Process order' 'Threads' -Close
    $dot = " " + [char]0xB7 + " "
    $null = Wait-Until 'thread counts and ordering use the current process sample' {
        $many = Find-Element "Threads for PID 142${dot}24 threads"
        $some = Find-Element "Threads for PID 222${dot}8 threads"
        $one = Find-Element "Threads for PID 42${dot}1 thread"
        $many -and $some -and $one -and
            $many.Current.BoundingRectangle.Top -lt $some.Current.BoundingRectangle.Top -and
            $some.Current.BoundingRectangle.Top -lt $one.Current.BoundingRectangle.Top
    }
    Select-NativeComboItem 'Process order' 'Newest first' -Close
    $null = Wait-Until 'newest first uses the remote process start time' {
        $newest = Find-Element "Age for PID 142${dot}Age 2s"
        $middle = Find-Element "Age for PID 222${dot}Age 1m 0s"
        $oldest = Find-Element "Age for PID 42${dot}Age 1m 40s"
        $newest -and $middle -and $oldest -and
            $newest.Current.BoundingRectangle.Top -lt $middle.Current.BoundingRectangle.Top -and
            $middle.Current.BoundingRectangle.Top -lt $oldest.Current.BoundingRectangle.Top
    }
    $null = Wait-Until 'age under one minute excludes a process exactly one minute old' {
        $field = Find-Element 'Filter processes' $edit
        if (!$field) { return }
        $entry = $field.GetCurrentPattern($value)
        if ($entry.Current.Value -cne 'age:<1m') {
            $entry.SetValue('age:<1m')
            return
        }
        (Find-Element '1 of 3 processes') -and (Find-Element 'PID 142') -and
            !(Find-Element 'PID 42') -and !(Find-Element 'PID 222')
    }
    Select-NativeComboItem 'Process order' 'PID' -Close
    $null = Wait-Until 'memory and thread filters show counts outside the Threads ordering' {
        $field = Find-Element 'Filter processes' $edit
        if (!$field) { return }
        $entry = $field.GetCurrentPattern($value)
        if ($entry.Current.Value -cne 'threads:>=8 rss:<2MiB') {
            $entry.SetValue('threads:>=8 rss:<2MiB')
            return
        }
        (Find-Element '1 of 3 processes') -and (Find-Element 'PID 222') -and
            (Find-Element "Threads for PID 222${dot}8 threads") -and
            !(Find-Element 'PID 42') -and !(Find-Element 'PID 142')
    }
    $null = Wait-Until 'process states can be combined with parent and name filters' {
        $field = Find-Element 'Filter processes' $edit
        if (!$field) { return }
        $entry = $field.GetCurrentPattern($value)
        if ($entry.Current.Value -cne 'state:blocked ppid:42 help') {
            $entry.SetValue('state:blocked ppid:42 help')
            return
        }
        (Find-Element '1 of 3 processes') -and (Find-Element 'PID 222') -and
            (Find-Element "D${dot}Blocked") -and !(Find-Element 'PID 42') -and !(Find-Element 'PID 142')
    }
    Invoke-Button (Find-Element 'Close SSH Health' $button)
    $null = Wait-Until 'process list closed' { !(Find-Element 'Close SSH Health' $button) }
    Wait-Focus $remote
    Select-NativeTerminalText 'palette-ssh' '42'
    Run-Palette 'Find children of selected PID in SSH Health'
    $null = Wait-Until 'the direct child of the selected PID is the only match' {
        $field = Find-Element 'Filter processes' $edit
        $field -and $field.GetCurrentPattern($value).Current.Value -ceq 'ppid:42' -and
            (Find-Element '1 of 3 processes') -and (Find-Element 'PID 222') -and
            (Find-Element 'Inspect PID 222' $button) -and !(Find-Element 'Back to processes' $button) -and
            !(Find-Element 'PID 42') -and !(Find-Element 'PID 142')
    }
    $null = Wait-Until 'restore all three processes before pinning memory' {
        $field = Find-Element 'Filter processes' $edit
        if (!$field) { return }
        $entry = $field.GetCurrentPattern($value)
        if ($entry.Current.Value -cne '') {
            $entry.SetValue('')
            return
        }
        Find-Element '3 of 3 processes'
    }
    Invoke-Button (Wait-Until 'pause the current process sample' {
        Find-Element 'Pause SSH Health sampling' $button
    })
    $null = Wait-Until 'the process sample is paused' {
        Find-Element 'Resume SSH Health sampling' $button
    }
    Select-NativeComboItem 'Process order' 'RSS change' -Close
    Invoke-Button (Wait-Until 'offer to pin the current RSS readings' {
        Find-Element 'Pin current RSS baseline' $button
    })
    $null = Wait-Until 'pinning waits for a later sample' {
        Find-Element 'Clear RSS baseline' $button
    }
    $fixture = [IO.File]::ReadAllText((Join-Path $State 'fixture-root'))
    $trace = Join-Path $fixture 'health-trace'
    function Get-ProcessProbeCount {
        return @(Get-Content -LiteralPath $trace | Where-Object { $_ -match '^process-probe ' }).Count
    }
    $initialCount = Get-ProcessProbeCount
    [IO.File]::WriteAllBytes((Join-Path $fixture 'health-process-sample'),
        [IO.File]::ReadAllBytes((Join-Path $State 'changed-rss')))
    # Span the five-second poll deadline on both sides of the manual refresh.
    Start-Sleep -Seconds 6
    if ((Get-ProcessProbeCount) -ne $initialCount -or !(Find-Element 'helper')) {
        throw 'A poll replaced the paused process list'
    }
    Invoke-Button (Find-Element 'Refresh processes' $button)
    $minus = [char]0x2212
    $null = Wait-Until 'growth ranks above shrinking RSS, then a reused PID without a baseline' {
        $growth = Find-Element "RSS change for PID 42${dot}RSS +1.0 MiB"
        $shrink = Find-Element "RSS change for PID 142${dot}RSS ${minus}1.0 MiB"
        $unknown = Find-Element "RSS change for PID 222${dot}RSS change unavailable"
        $growth -and $shrink -and $unknown -and
            $growth.Current.BoundingRectangle.Top -lt $shrink.Current.BoundingRectangle.Top -and
            $shrink.Current.BoundingRectangle.Top -lt $unknown.Current.BoundingRectangle.Top -and
            (Find-Element "Pinned baseline${dot}5.00 s${dot}2 of 3 matched")
    }
    Invoke-Button (Find-Element 'Copy process table' $button)
    $null = Wait-Until 'copied RSS rows preserve sort order, signs and missing values' {
        if (!(Find-Element 'Copied 3 process rows')) { return }
        $table = Read-ClipboardFixture
        if (!$table) { return }
        $rows = @($table | ConvertFrom-Csv -Delimiter ([char]9))
        $rows.Count -eq 3 -and ($rows.PID -join ',') -ceq '42,142,222' -and
            $rows[0].'RSS change bytes' -ceq '1048576' -and
            $rows[1].'RSS change bytes' -ceq '-1048576' -and
            [string]::IsNullOrEmpty($rows[2].'RSS change bytes') -and
            $rows[0].Baseline -ceq 'Pinned' -and $rows[0].'Interval s' -ceq '5' -and
            $rows[0].'Sampled at' -match '[+-][0-9]{2}:[0-9]{2}$'
    }
    function Set-ProcessQuery([string]$Query) {
        $null = Wait-Until "set process filter '$Query'" {
            $field = Find-Element 'Filter processes' $edit
            if (!$field) { return }
            $entry = $field.GetCurrentPattern($value)
            if ($entry.Current.Value -cne $Query) {
                $entry.SetValue($Query)
                return
            }
            $true
        }
    }
    Select-NativeComboItem 'Process order' 'Process changes' -Close
    $null = Wait-Until 'the reused PID is distinct from both continuing processes' {
        $old = Find-Element "Process change for PID 42${dot}Continuing"
        $new = Find-Element "Process change for PID 222${dot}PID reused"
        $new -and $old -and ($new.Current.BoundingRectangle.Top -lt $old.Current.BoundingRectangle.Top) -and
            (Find-Element 'Clear process baseline' $button)
    }
    Set-NativeExpansion 'No longer listed' $true
    $null = Wait-Until 'the earlier worker remains visible apart from the reused PID' {
        (Find-Element "Earlier PID 222${dot}helper") -and (Find-Element 'replacement') -and
            !(Find-Element "Earlier PID 222${dot}replacement")
    }
    Set-Field 'Filter earlier processes' 'absent'
    $null = Wait-Until 'filtering the baseline leaves the current process list alone' {
        (Find-Element 'No earlier processes match') -and (Find-Element 'Inspect PID 222' $button)
    }
    Set-Field 'Filter earlier processes' '222'
    Click 'Copy earlier processes'
    $null = Wait-Until 'the earlier copy uses the old name and memory value' {
        if (!(Find-Element 'Copied 1 earlier process')) { return }
        $table = Read-ClipboardFixture
        if (!$table) { return }
        $rows = @($table | ConvertFrom-Csv -Delimiter ([char]9))
        $rows.Count -eq 1 -and $rows[0].'Earlier PID' -ceq '222' -and
            $rows[0].'Earlier name' -ceq 'helper' -and $rows[0].'Earlier RSS bytes' -ceq '1228800' -and
            $rows[0].Change -ceq 'PID reused'
    }
    Set-NativeExpansion 'No longer listed' $false
    Select-ProcessCondition 'New or replaced since baseline'
    $null = Wait-Until 'new identities include a reused PID' {
        (Find-Element '1 of 3 processes') -and (Find-Element 'PID 222') -and !(Find-Element 'PID 42')
    }
    Set-ProcessQuery 'change:reused ppid:42'
    $null = Wait-Until 'the replacement belongs to its original parent' {
        (Find-Element '1 of 3 processes') -and (Find-Element 'PID 222')
    }
    Set-ProcessQuery 'change:same'
    $null = Wait-Until 'continuing processes exclude the replacement' {
        (Find-Element '2 of 3 processes') -and !(Find-Element 'PID 222') -and (Find-Element 'PID 142')
    }
    Select-NativeComboItem 'Process order' 'RSS change' -Close
    Set-ProcessQuery 'rss-change:>=1MiB'
    $null = Wait-Until 'only the growing process matches' {
        (Find-Element '1 of 3 processes') -and (Find-Element 'PID 42')
    }
    Select-NativeComboItem 'Process order' 'Name' -Close
    Set-ProcessQuery 'rss-change:<=-1MiB'
    $null = Wait-Until 'sorting by name retains the pin and the signed change' {
        (Find-Element '1 of 3 processes') -and (Find-Element 'Clear RSS baseline' $button) -and
            (Find-Element "RSS change for PID 142${dot}RSS ${minus}1.0 MiB")
    }
    Set-ProcessQuery 'rss-change:0'
    $null = Wait-Until 'a reused PID never counts as unchanged' { Find-Element '0 of 3 processes' }
    Select-NativeComboItem 'Process order' 'RSS change' -Close
    Set-ProcessQuery ''
    $null = Wait-Until 'clear the change filter' { Find-Element '3 of 3 processes' }
    Invoke-Button (Find-Element 'Clear RSS baseline' $button)
    $null = Wait-Until 'return to rolling RSS comparisons' {
        Find-Element 'Pin current RSS baseline' $button
    }
    Start-Sleep -Seconds 6
    if ((Get-ProcessProbeCount) -ne ($initialCount + 1)) {
        throw 'Refresh while paused must request just one process sample'
    }
    Invoke-Button (Find-Element 'Resume SSH Health sampling' $button)
    $null = Wait-Until 'resuming the list restarts automatic sampling' {
        ((Get-ProcessProbeCount) -ge ($initialCount + 2)) -and
            (Find-Element 'Pause SSH Health sampling' $button)
    }
    Set-ProcessQuery 'pid:222 state:Z'
    $null = Wait-Until 'filter for a state that is currently absent' {
        (Find-Element '0 of 3 processes') -and
            (Find-Element 'Pause on next process match' $button)
    }
    Invoke-Button (Find-Element 'Pause on next process match' $button)
    $null = Wait-Until 'match watch armed' { Find-Element 'Cancel process match watch' $button }
    $before = Get-ProcessProbeCount
    $null = Wait-Until 'an empty sample leaves the watch running' {
        ((Get-ProcessProbeCount) -gt $before) -and (Find-Element 'Cancel process match watch' $button)
    } 20
    $sample = [IO.File]::ReadAllText((Join-Path $State 'changed-rss'))
    $changed = $sample.Replace("replacement`t0`tD`t8", "replacement`t0`tZ`t8")
    if ($sample -ceq $changed) { throw 'The fixture process to watch is missing' }
    [IO.File]::WriteAllText((Join-Path $fixture 'health-process-sample'), $changed)
    $null = Wait-Until 'sampling stops on the matching process' {
        (Find-Element 'Resume SSH Health sampling' $button) -and
            (Find-Element 'Paused on 1 matching process') -and (Find-Element 'PID 222') -and
            !(Find-Element 'Cancel process match watch' $button)
    } 20
    $held = Get-ProcessProbeCount
    $journal = Control @('events','--pane',"$remote",'--kind','ssh-process-match','--timeout','0')
    $entries = @($journal.journal.events)
    if ($entries.Count -ne 1 -or $entries[0].data.count -ne 1 -or
        ($entries[0].data.PSObject.Properties.Name -join ',') -notin @('connection,count','count,connection')) {
        throw 'Expected one count-only SSH process alert'
    }
    # Make a fresh probe return different rows. Only the retained sample
    # can still show the match when we come back to this exact login.
    [IO.File]::WriteAllText((Join-Path $fixture 'health-process-sample'), $sample)
    $local = (Control @('open','--profile','Palette PowerShell','--activate')).pane
    Wait-Focus $local
    $null = Wait-Until 'PowerShell does not show paused processes from the SSH connection' {
        (Find-Element 'Select a connected Linux SSH pane') -and
            !(Find-Element 'Paused on 1 matching process') -and !(Find-Element 'PID 222')
    }
    $null = Control @('focus-pane','--pane',"$remote")
    Wait-Focus $remote
    $null = Wait-Until 'the original SSH login still has the held process and filter' {
        $field = Find-Element 'Filter processes' $edit
        $field -and $field.GetCurrentPattern($value).Current.Value -ceq 'pid:222 state:Z' -and
            (Find-Element 'Paused on 1 matching process') -and (Find-Element 'PID 222') -and
            (Find-Element 'Resume SSH Health sampling' $button)
    }
    Invoke-Button (Wait-Until 'one alert for the process match' { Find-Element 'Attention inbox, 1 unread' $button -Visible })
    $notice = @('Unread','palette-ssh',"Pane $remote",'SSH Health paused','1 matching process') -join $dot
    Invoke-Button (Wait-Until 'visit the process match from Attention' { Find-Element $notice $button -Visible })
    Wait-Focus $remote
    $null = Wait-Until 'the inbox returns to the held result and marks it read' {
        (Find-Element 'Attention inbox, 0 unread' $button) -and
            (Find-Element 'Paused on 1 matching process') -and (Find-Element 'PID 222')
    }
    [IO.File]::WriteAllText((Join-Path $fixture 'health-process-sample'), $changed)
    Start-Sleep -Seconds 6
    if ((Get-ProcessProbeCount) -ne $held) { throw 'Sampling continued after a process match' }
    Invoke-Button (Find-Element 'Resume SSH Health sampling' $button)
    $null = Wait-Until 'a match is one-shot even when the process still matches' {
        ((Get-ProcessProbeCount) -gt $held) -and (Find-Element 'Pause on next process match' $button) -and
            !(Find-Element 'Paused on 1 matching process')
    }
    $journal = Control @('events','--pane',"$remote",'--kind','ssh-process-match','--timeout','0')
    if (@($journal.journal.events).Count -ne 1) { throw 'Returning to or resuming a match repeated the alert' }

    # The existing foreground watch has been acknowledged. Arm a second,
    # distinct watch while PID 222 is a zombie, then change the fixture only
    # after PowerShell has taken focus and a background probe has started.
    $since = $journal.journal.next
    $watchEvents = @('events','--pane',"$remote",'--since',"$since",'--kind','ssh-process-match','--timeout','0')
    Set-ProcessQuery 'pid:222 state:D'
    $null = Wait-Until 'no blocked replacement before the background watch' {
        (Find-Element '0 of 3 processes') -and (Find-Element 'Pause on next process match' $button)
    }
    (Wait-CheckBox 'Keep watching across tabs' ([System.Windows.Automation.ToggleState]::Off)).Toggle()
    $null = Wait-CheckBox 'Keep watching across tabs' ([System.Windows.Automation.ToggleState]::On)
    Click 'Pause on next process match'
    $null = Wait-Until 'watch armed before switching to PowerShell' { Find-Element 'Cancel process match watch' $button }
    $null = Control @('focus-pane','--pane',"$local")
    Wait-Focus $local
    $null = Wait-Until 'PowerShell leaves the SSH process list behind' {
        (Find-Element 'Select a connected Linux SSH pane') -and !(Find-Element 'Inspect PID 222' $button)
    }
    $beforeBackground = Get-ProcessProbeCount
    $null = Wait-Until 'the SSH host is still sampled without an alert on a nonmatch' {
        ((Get-ProcessProbeCount) -gt $beforeBackground) -and (Find-Element 'Attention inbox, 0 unread' $button)
    } 20
    [IO.File]::WriteAllText((Join-Path $fixture 'health-process-sample'), $sample)
    $null = Wait-Until 'one background process notification while PowerShell is active' {
        (Find-Element 'Attention inbox, 1 unread' $button) -and (Find-Element 'Select a connected Linux SSH pane') -and
            !(Find-Element 'Paused on 1 matching process') -and !(Find-Element 'PID 222')
    } 20
    Wait-Focus $local
    $heldBackground = Get-ProcessProbeCount
    # The next probe would see a zombie. Only the held list can show Blocked.
    [IO.File]::WriteAllText((Join-Path $fixture 'health-process-sample'), $changed)
    Click 'Attention inbox, 1 unread'
    Invoke-Button (Wait-Until 'visit the background process hit' { Find-Element $notice $button -Visible })
    Wait-Focus $remote
    $null = Wait-Until 'Attention restores the exact process filter and frozen background reading' {
        $field = Find-Element 'Filter processes' $edit
        $field -and $field.GetCurrentPattern($value).Current.Value -ceq 'pid:222 state:D' -and
            (Find-Element 'Attention inbox, 0 unread' $button) -and (Find-Element 'Resume SSH Health sampling' $button) -and
            (Find-Element 'Paused on 1 matching process') -and (Find-Element '1 of 3 processes') -and
            (Find-Element 'Inspect PID 222' $button) -and (Find-Element ('D' + $dot + 'Blocked'))
    }
    if ((Get-ProcessProbeCount) -ne $heldBackground) { throw 'Attention re-probed the frozen process match' }
    Click 'Resume SSH Health sampling'
    $null = Wait-Until 'resuming the background match reads the newer sample' {
        ((Get-ProcessProbeCount) -gt $heldBackground) -and (Find-Element '0 of 3 processes') -and
            (Find-Element 'Pause on next process match' $button)
    } 20
    $matchesSeen = @((Control $watchEvents).journal.events)
    if ($matchesSeen.Count -ne 1 -or $matchesSeen[0].data.count -ne 1 -or
            $matchesSeen[0].data.connection -ne $entries[0].data.connection -or
            ($matchesSeen[0].data.PSObject.Properties.Name -join ',') -notin @('connection,count','count,connection')) {
        throw 'Expected one additional count-only process event on the original SSH connection'
    }
    Set-ProcessQuery 'pid:222 state:Z'
    $null = Wait-Until 'restore the live zombie filter for process review' {
        (Find-Element '1 of 3 processes') -and (Find-Element 'Inspect PID 222' $button)
    }

    $review = 'Review process page with OpenRouter' + [char]0x2026
    if (Find-Element $review $button) { throw 'A live list offered a moving review target' }
    Click 'Pause SSH Health sampling'
    $beforeReview = Get-ProcessProbeCount
    Click $review
    $draft = Wait-Until 'a paused process page in the editable analysis preview' {
        $field = Find-Element 'OpenRouter request preview' $edit
        if (!$field) { return }
        $text = $field.GetCurrentPattern($value).Current.Value
        if ($text -and $text.Contains('[row:1] | Match | Zombie')) { $text }
    }
    if (!$draft.Contains('3 sampled') -or !$draft.Contains('1 matching') -or
            $draft -match 'replacement|palette-ssh|pid:222|PID 222|state:Z|\[row:2\]') {
        throw 'The process preview exposed local details or included unexpected rows'
    }
    Set-NativeExpansion 'Local process key' $true
    $null = Wait-Until 'original PID and name are available only in the local key' {
        Find-Element ('[row:1] PID 222' + $dot + 'replacement')
    }
    Set-Field 'OpenRouter request preview' 'Edited process measurements'
    if (Find-Element 'Attach latest command output' $button) { throw 'Process review inherited a terminal' }
    if (Find-Element 'Select a connected Linux SSH pane') { throw 'Empty Health drawer obscured the review' }
    # A different next response makes a silent re-sample detectable.
    [IO.File]::WriteAllText((Join-Path $fixture 'health-process-sample'), $sample)
    Click 'Go back in active view'
    Wait-Focus $remote
    $null = Wait-Until 'Back returns to the reviewed manual pause with its original filter' {
        $field = Find-Element 'Filter processes' $edit
        $field -and $field.GetCurrentPattern($value).Current.Value -ceq 'pid:222 state:Z' -and
            (Find-Element 'Resume SSH Health sampling' $button) -and (Find-Element 'Inspect PID 222' $button) -and
            !(Find-Element 'Paused on 1 matching process')
    }
    if ((Get-ProcessProbeCount) -ne $beforeReview) { throw 'Reviewing a pause issued another process probe' }
    Click 'Return to process review'
    if ((Read-AnalysisField 'OpenRouter request preview') -cne 'Edited process measurements') {
        throw 'Returning to the review replaced the edited draft'
    }
    Click 'Go back in active view'
    Wait-Focus $remote
    $null = Wait-Until 'the same paused result still links to its review' {
        (Find-Element 'Return to process review' $button) -and (Find-Element 'Inspect PID 222' $button)
    }
    Click 'Resume SSH Health sampling'
    $null = Wait-Until 'resuming after review accepts the newer reading' {
        (Get-ProcessProbeCount) -gt $beforeReview -and (Find-Element '0 of 3 processes')
    }
    if (Find-Element 'Return to process review' $button) { throw 'The live list retained an old review control' }
    Set-ProcessQuery 'pid:42'
    $null = Wait-Until 'another process is visible' { Find-Element 'Inspect PID 42' $button }
    Click 'Pause SSH Health sampling'
    $null = Wait-Until 'a different paused page offers its own new review' { Find-Element $review $button }
    if (Find-Element 'Return to process review' $button) { throw 'Another reading inherited the edited draft' }

    Click $review
    Set-NativeExpansion 'Local process key' $true
    $null = Wait-Until 'the new local key contains the newly selected process' {
        Find-Element ('[row:1] PID 42' + $dot + 'worker')
    }
    if (Find-Element 'Inspect process for [row:2]' $button) { throw 'A nonexistent process row was actionable' }
    # A forged tag in edited evidence cannot create a new target or change PID.
    Set-Field 'OpenRouter request preview' '[row:1] PID 222 and [row:2] PID 142'
    if (Find-Element 'Inspect process for [row:2]' $button) { throw 'Edited evidence created an inspection target' }
    Click 'Inspect process for [row:1]'
    Wait-Focus $remote
    $null = Wait-Until 'the original worker opens with its verified start time' {
        (Find-Element ('worker' + $dot + 'PID 42')) -and (Find-Element '/usr/bin/worker') -and
            (Find-Element 'Back to processes' $button)
    }
    Click 'Go back in active view'
    $null = Wait-Until 'details return to the exact reviewed list' {
        (Find-Element 'Inspect PID 42' $button) -and (Find-Element 'Resume SSH Health sampling' $button)
    }
    Click 'Return to process review'
    if ((Read-AnalysisField 'OpenRouter request preview') -cne '[row:1] PID 222 and [row:2] PID 142') {
        throw 'Inspecting a row lost the edited evidence'
    }
} finally {
    Close-FixtureApp $app
}
