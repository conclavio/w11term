[CmdletBinding()]
param([Parameter(Mandatory)][string]$Gui, [Parameter(Mandatory)][string]$Cli,
      [Parameter(Mandatory)][string]$State)
$ErrorActionPreference = 'Stop'
. (Join-Path $PSScriptRoot 'support/native-ui.ps1')
. (Join-Path $PSScriptRoot 'support/ssh-log-follow.ps1')
. (Join-Path $PSScriptRoot 'support/log-snapshot.ps1')
$env:W11TERM_TEST_COPY_FILE = Join-Path $State 'command-reader-clipboard.txt'
Add-Type -Path (Join-Path $PSScriptRoot 'support/save-dialog.cs')
$env:W11TERM_DATA_DIR = Join-Path $State 'data'
$env:W11TERM_SETTINGS_PATH = Join-Path $State 'appearance.json'
$env:W11TERM_EXPORT_SMOKE_DIR = $State
$env:W11TERM_SFTP_PICKER_SMOKE_DIR = $State
$profiles = Join-Path $State 'profiles.json'
$ellipsis = [char]0x2026
$dot = ' ' + [char]0xb7 + ' '
$button = [System.Windows.Automation.ControlType]::Button
$edit = [System.Windows.Automation.ControlType]::Edit

function Test-CommandReader {
    $reader = Wait-LogSnapshot "Command output$($dot)Pane $before" 'old result'
    $readerWindow = [IntPtr]$reader.Current.NativeWindowHandle
    try {
        $body = Read-DisplayedHealthLog $readerWindow
        if ($body -cnotmatch '^\s*1\s+unchanged\s+2\s+old result\s*$') {
            throw 'Reader must show the full earlier output without its command, prompt or neighbouring commands'
        }
        Set-ReaderFilter 'unchanged'
        $null = Wait-Until 'reader searches the line outside the history match' {
            (Find-ReaderItem 'Match 1 of 1') -and
                (Read-DisplayedHealthLog $readerWindow) -cmatch '^\s*1\s+unchanged\s*$'
        }
    } finally {
        $reader.GetCurrentPattern([System.Windows.Automation.WindowPattern]::Pattern).Close()
    }
    $null = Wait-Until 'command reader closed' { [FixtureMessages]::WindowRoot($readerWindow) -eq [IntPtr]::Zero }
}

function Click([string]$Name) {
    Invoke-Button (Wait-Until "enabled '$Name'" {
        $item = Find-Element $Name $button
        if ($item -and $item.Current.IsEnabled) { $item }
    })
}

function Save-ScratchpadText([string]$Name, [string]$FileName, [string]$Suggestion = $FileName) {
    Click "$Name$ellipsis"
    $dialog = Wait-Until "owned dialog for $Name" { Find-OwnedDialog $Name }
    $null = Wait-Until "timestamped suggestion for $Suggestion" {
        [FixtureDialog]::SetTimestampedFilename($dialog, $FileName, $Suggestion)
    }
    $null = Wait-Until "save $FileName" { [FixtureDialog]::ClickButton($dialog, 1) }
    $path = Join-Path $State $FileName
    $null = Wait-Until "publish $FileName" { [IO.File]::Exists($path) }
    [IO.File]::ReadAllText($path)
}

function Read-ScratchpadText([string]$AutomationId = 'scratchpad-differences') {
    $root = [System.Windows.Automation.AutomationElement]::FromHandle($window)
    $id = [System.Windows.Automation.PropertyCondition]::new(
        [System.Windows.Automation.AutomationElement]::AutomationIdProperty, $AutomationId)
    $item = $root.FindFirst([System.Windows.Automation.TreeScope]::Descendants, $id)
    if ($item) { return $item.Current.Name }
    return ''
}

function Search-Control {
    Wait-Until 'command history search field' { Find-Element 'Search command history' $edit }
}

function Assert-CommandTiming($Result, $ReferenceMs, $SelectedMs) {
    $delta = if ($null -ne $ReferenceMs) { $SelectedMs - $ReferenceMs }
    if ($Result.before.PSObject.Properties.Name -notcontains 'duration_ms' -or
        $Result.after.PSObject.Properties.Name -notcontains 'duration_ms' -or
        $Result.PSObject.Properties.Name -notcontains 'duration_delta_ms' -or
        $Result.before.duration_ms -ne $ReferenceMs -or $Result.after.duration_ms -ne $SelectedMs -or
        $Result.duration_delta_ms -ne $delta) {
        throw "Expected durations $ReferenceMs and $SelectedMs with signed delta $delta"
    }
}

function Get-ComparisonTiming {
    $labels = @((Get-NativeTextLabels) -like "Elapsed${dot}* $([char]0x2192) *")
    if ($labels.Count -eq 1) { $labels[0] }
}

function Wait-ForHistoryText([string]$Description, [scriptblock]$Condition) {
    try { $null = Wait-Until $Description $Condition } catch {
        $root = [System.Windows.Automation.AutomationElement]::FromHandle($window)
        $names = $root.FindAll([System.Windows.Automation.TreeScope]::Descendants,
            [System.Windows.Automation.Condition]::TrueCondition) |
            ForEach-Object { $_.Current.Name } | Where-Object { $_ }
        throw "$_ Elements: $($names -join ' | ')"
    }
}

$app = Start-Process -FilePath $Gui -ArgumentList @('--profiles',('"' + $profiles + '"'),'--profile','"History before"') -WindowStyle Hidden -PassThru -RedirectStandardError (Join-Path $State 'gui.log')
try {
    $window = Wait-InputWindow
    $before = ((Control @('list')).sessions | Where-Object label -eq 'History before').id
    $null = Control @('wait-for-text','--pane',"$before",'--timeout','15','capture-ready')
    $firstHistory = Control @('list-commands','--pane',"$before")
    $beforeCommand = $firstHistory.commands[0].id
    Run-Palette 'Command history'
    Click 'Open output in reader'
    Test-CommandReader
    Click 'Use output as reference'
    $referenceHeading = "Reference${dot}History before${dot}Pane $before${dot}Capture $beforeCommand${dot}exit 5${dot}check result"
    Wait-ForHistoryText "the selected earlier capture becomes '$referenceHeading'" { Find-Element $referenceHeading }
    Click 'Return to pane'
    Wait-Focus $before
    Run-Palette 'Clear command output reference'
    Wait-ForHistoryText 'the shared reference clears from the source pane' {
        Find-Element 'Cleared the command output reference.'
    }
    Run-Palette 'Use command output in view as reference'
    Wait-ForHistoryText 'the reference is the visible result on the first host' {
        Find-Element "Command output reference${dot}Pane $before${dot}Capture $beforeCommand"
    }

    $after = (Control @('open','--profile','History after','--activate')).pane
    Wait-Focus $after
    $null = Control @('wait-for-text','--pane',"$after",'--timeout','15','capture-ready')
    $secondHistory = Control @('list-commands','--pane',"$after")
    $afterCommand = $secondHistory.commands[0].id
    $beforeMs = $firstHistory.commands[0].duration_ms
    $afterMs = $secondHistory.commands[0].duration_ms
    if ($null -eq $beforeMs -or $null -eq $afterMs) { throw 'The OSC 133 captures are missing elapsed times' }
    $compare = @('compare-command-output','--pane',"$after",'--id',"$afterCommand",
        '--connection-generation',"$($secondHistory.connection_generation)")
    $previous = Control ($compare + '--previous')
    $green = Control ($compare + '--previous-success')
    if ($previous.before.exit_code -ne 3 -or $green.before.exit_code -ne 0 -or
        $previous.before.id -ne $secondHistory.commands[2].id -or $green.before.id -ne $secondHistory.commands[3].id) {
        throw 'Comparison did not resolve the earlier runs of the selected command'
    }
    $crossHost = $compare + @('--against-pane',"$before",'--against-id',"$beforeCommand",
        '--against-connection-generation',"$($firstHistory.connection_generation)",'--require-match')
    $cliPair = Join-Path $State 'saved command output.w11diff'
    $reply = & $Cli --pid $app.Id @crossHost --save-comparison $cliPair | ConvertFrom-Json
    if ($LASTEXITCODE -ne 2 -or !$reply.ok -or $reply.result.matches -or $reply.result.first_difference.line -ne 2 -or
        $reply.result.before.pane -ne $before -or $reply.result.after.pane -ne $after -or
        ($reply.result | ConvertTo-Json -Depth 5) -match 'old result|new result|check result|unchanged') {
        throw 'Expected a content-free mismatch between the two SSH captures'
    }
    if ($reply.result.saved_comparison -ne $cliPair -or ![IO.File]::Exists($cliPair)) {
        throw 'The mismatch did not publish its comparison archive'
    }
    Assert-CommandTiming $reply.result $beforeMs $afterMs
    $archive = [IO.File]::ReadAllText($cliPair) | ConvertFrom-Json
    if ($archive.version -ne 1 -or $archive.command_durations_ms.Count -ne 2 -or
        $archive.command_durations_ms[0] -ne $beforeMs -or $archive.command_durations_ms[1] -ne $afterMs) {
        throw 'The command archive did not retain both original elapsed times'
    }
    Wait-Focus $after
    foreach ($choice in 'previous run','previous successful run') {
        $prior = if ($choice -eq 'previous run') { 'flaky' } else { 'healthy' }
        Run-Palette "Compare command in view with $choice"
        Wait-ForHistoryText "the palette compares with $prior and leaves the unrelated command out" {
            (Find-Element 'Command output differences') -and (Find-Element "Removed line 1$dot$prior") -and
                (Find-Element "Added line 2${dot}new result") -and !(Find-Element "Removed line 1${dot}unrelated")
        }
        $collectPair = 'Compare in SSH scratchpad'
        Click $collectPair
        $baseline = if ($prior -eq 'flaky') { 3 } else { 4 }
        $null = Wait-CheckBox "Collect shell command $baseline" On
        $null = Wait-CheckBox 'Collect shell command 2' Off
        $null = Wait-CheckBox 'Include command lines' Off
        if ($prior -eq 'flaky') {
            $null = Wait-CheckBox 'Collect shell command 1' On
        } else {
            Wait-ForHistoryText 'the already collected retry stays local' {
                $retry = Find-Element 'Collect shell command 1' ([System.Windows.Automation.ControlType]::CheckBox)
                $retry -and !$retry.Current.IsEnabled
            }
        }
        Click 'Add and compare'
        $expectedSide = if ($prior -eq 'flaky') { 1 } else { 3 }
        Wait-ForHistoryText 'only the chosen history pair appears in reference order' {
            $diff = Read-ScratchpadText
            $diff.Contains("- result $expectedSide$dot+ result 2") -and $diff.Contains($prior) -and
                $diff.Contains('new result') -and $diff -notmatch 'unrelated|check result' -and
                !($prior -eq 'healthy' -and $diff.Contains('flaky')) -and
                !(Find-Element 'Edit scratchpad result 4' $button)
        }
        if ($prior -eq 'healthy') {
            $field = Find-Element 'Filter scratchpad comparison' $edit
            $field.GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern).SetValue('new result')
            Wait-ForHistoryText 'pending comparison filter prevents a stale save' {
                $save = Find-Element "Save scratchpad differences$ellipsis" $button
                $save -and !$save.Current.IsEnabled -and !(Read-ScratchpadText)
            }
            Click 'Apply comparison filter'
            Wait-ForHistoryText 'only the requested retry line remains in the preview' {
                $preview = Read-ScratchpadText
                $preview.Contains('new result') -and !$preview.Contains('healthy')
            }
            $preview = Read-ScratchpadText
            $saved = Save-ScratchpadText 'Save scratchpad differences' 'scratchpad-differences.txt'
            if (($saved -replace '\r\n?', "`n") -cne ($preview -replace '\r\n?', "`n")) {
                throw "Saved differences disagree with the preview: $saved"
            }
        }
        Click 'Close scratchpad comparison'
        if ($prior -eq 'healthy') {
            (Wait-CheckBox 'Include scratchpad result 1' On).Toggle()
            $null = Wait-CheckBox 'Include scratchpad result 1' Off
            Click 'Edit scratchpad result 3'
            $result = Wait-Until 'editable baseline' { Find-Element 'Scratchpad result 3' $edit }
            $stamped = "1: [2026-11-01T01:42:00-07:00] unchanged`r2: 2026-11-01T10:42:00Z previous sample"
            $result.GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern).SetValue($stamped)
            Wait-ForHistoryText 'the edited source has a numbered timestamp' {
                $result.GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern).Current.Value.Contains('previous sample')
            }
            Click 'Compare selected results'
            Wait-ForHistoryText 'exact comparison keeps both timestamps' {
                $text = Read-ScratchpadText
                $text.Contains('01:42:00-07:00') -and $text.Contains('10:42:00Z')
            }
            (Wait-CheckBox 'Ignore timestamps' Off).Toggle()
            Wait-ForHistoryText 'skip only the clock on the matching row' {
                $text = Read-ScratchpadText
                $text.Contains('Leading timestamps ignored for comparison.') -and !$text.Contains('unchanged') -and
                    $text.Contains('10:42:00Z previous sample') -and $text.Contains('new result')
            }
            $field = Find-Element 'Filter scratchpad comparison' $edit
            $field.GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern).SetValue('unchanged')
            Click 'Apply comparison filter'
            Wait-ForHistoryText 'the time alone is insufficient for an attachment' {
                (Read-ScratchpadText).Contains('Matching lines agree when timestamps are ignored.') -and
                    !(Find-Element 'Attach differences' $button)
            }
            Click 'Swap scratchpad comparison sides'
            Wait-ForHistoryText 'the comparison keeps both the mode and filter on swap' {
                $text = Read-ScratchpadText
                $text.Contains("- result 3${dot}+ result 2") -and $text.Contains('Matching lines agree when timestamps are ignored.')
            }
            $preview = Read-ScratchpadText
            $saved = Save-ScratchpadText 'Save scratchpad differences' 'compare-messages.txt' 'scratchpad-differences.txt'
            if (($saved -replace '\r\n?', "`n") -cne ($preview -replace '\r\n?', "`n")) {
                throw 'Saved message comparison differs from the reviewed text'
            }
            (Wait-CheckBox 'Ignore timestamps' On).Toggle()
            Wait-ForHistoryText 'restoring exact timestamps restores the change' {
                (Read-ScratchpadText).Contains('01:42:00-07:00') -and (Find-Element 'Attach differences' $button)
            }
            Click 'Close scratchpad comparison'
            $result = Wait-Until 'editable baseline after the comparison' { Find-Element 'Scratchpad result 3' $edit }
            $result.GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern).SetValue('revised baseline')
            Wait-ForHistoryText 'revised text is visible before saving' {
                $result.GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern).Current.Value -ceq 'revised baseline'
            }
            $saved = Save-ScratchpadText 'Save selected scratchpad results' 'scratchpad-results.txt'
            if ($saved -notmatch 'new result[\s\S]*revised baseline' -or $saved -match 'flaky|healthy|unrelated|check result') {
                throw "Unexpected scratchpad text: $saved"
            }
            $null = Wait-CheckBox 'Include scratchpad result 1' Off
            $null = Wait-CheckBox 'Include scratchpad result 3' On
            Click 'Find in scratchpad result 3'
            $localQuery = Wait-Until 'find in the edited baseline' { Find-Element 'Find in scratchpad output' $edit }
            $localQuery.GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern).SetValue('baseline')
            Wait-ForHistoryText 'only the local edit appears in the numbered preview' {
                $text = Read-ScratchpadText 'scratchpad-match-preview'
                $text.Contains('1: revised baseline') -and !$text.Contains('new result')
            }
            $preview = Read-ScratchpadText 'scratchpad-match-preview'
            $saved = Save-ScratchpadText 'Save scratchpad excerpt' 'single-reading.txt' 'scratchpad-excerpt.txt'
            if (($saved -replace '\r\n?', "`n") -cne ($preview -replace '\r\n?', "`n")) {
                throw "Saved single excerpt differs from the displayed lines: $saved"
            }
            Click 'Close scratchpad search'
            Click 'Edit scratchpad result 3'
            Click 'Find across scratchpad results'
            $query = Wait-Until 'search the local edits' { Find-Element 'Find in scratchpad output' $edit }
            $query.GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern).SetValue('absent-value')
            Wait-ForHistoryText 'Save is disabled when no excerpt is visible' {
                $save = Find-Element "Save scratchpad excerpt$ellipsis" $button
                $save -and !$save.Current.IsEnabled -and !(Find-Element "Save selected scratchpad results$ellipsis" $button)
            }
            $query.GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern).SetValue('l')
            $null = Select-NativeComboItem 'Scratchpad excerpt' 'Matching lines in checked results' -Close
            Wait-ForHistoryText 'the excerpt leaves out the unchecked failure' {
                $preview = Read-ScratchpadText 'scratchpad-match-preview'
                $preview.Contains('revised baseline') -and $preview.Contains('new result') -and
                    !$preview.Contains('flaky') -and !$preview.Contains('unchanged')
            }
            $preview = Read-ScratchpadText 'scratchpad-match-preview'
            $saved = Save-ScratchpadText 'Save scratchpad excerpt' 'scratchpad-excerpt.txt'
            if (($saved -replace '\r\n?', "`n") -cne ($preview -replace '\r\n?', "`n")) {
                throw "Saved excerpt differs from the displayed matches: $saved"
            }
            $null = Wait-CheckBox 'Include scratchpad result 1' Off
            Click 'Close scratchpad search'
        }
        Click 'Go back in active view'
        Wait-ForHistoryText 'the original comparison is still open' {
            (Find-Element 'Command output differences') -and (Find-Element "Removed line 1$dot$prior")
        }
        if ($prior -eq 'healthy') {
            Click $collectPair
            Wait-ForHistoryText 'both local copies reopen directly' {
                (Read-ScratchpadText).Contains("- result 3$dot+ result 2") -and
                    !(Find-Element 'Add and compare' $button) -and !(Find-Element 'Edit scratchpad result 4' $button)
            }
            Click 'Close scratchpad comparison'
            Click 'Go back in active view'
        }
        Click 'Return to pane'
        Wait-Focus $after
    }
    Run-Palette 'Compare command in view with reference'
    Wait-ForHistoryText 'comparing earlier runs left the other host as reference' {
        (Find-Element 'Command output differences') -and (Find-Element $referenceHeading) -and
            (Find-Element "Removed line 2${dot}old result") -and (Find-Element "Added line 2${dot}new result")
    }
    if (Find-Element $collectPair $button) { throw "Cross-host comparison offered an SSH scratchpad import" }
    Click 'Return to pane'
    Wait-Focus $after
    Run-Palette ('Find command history' + $ellipsis)
    Wait-PickerEditor 'Search commands across panes' 'the window history search'
    $field = Find-Element 'Search commands across panes' $edit
    Press-Key 0x78 # Include retained output when the output-only filter is cleared
    $field.GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern).SetValue('out:RESULT')
    $catalog = ([IO.File]::ReadAllText($profiles) | ConvertFrom-Json).profiles
    $beforePeer = $catalog.'History before'
    $afterPeer = $catalog.'History after'
    $beforeRow = "Pane ${before}${dot}$($beforePeer.user)@$($beforePeer.host):$($beforePeer.port)${dot}History before${dot}exit 5${dot}unchanged old result${dot}check result"
    $afterRow = "Pane ${after}${dot}$($afterPeer.user)@$($afterPeer.host):$($afterPeer.port)${dot}History after${dot}exit 0${dot}unchanged new result${dot}check result"
    Wait-ForHistoryText 'output matches from both SSH panes' {
        (Find-Element $beforeRow $button -Visible) -and (Find-Element $afterRow $button -Visible)
    }
    Click "Save results as JSON$ellipsis"
    $dialog = Wait-Until 'owned history JSON dialog' { Find-OwnedDialog 'Save command history results as JSON' }
    Set-ExportFixtureName $dialog 'w11term-command-history.json'
    $null = Wait-Until 'publish the ordered history report' { [FixtureDialog]::ClickButton($dialog, 1) }
    $historyPath = Join-Path $State 'w11term-command-history.json'
    $null = Wait-Until 'history report is published' { [IO.File]::Exists($historyPath) }
    $raw = [IO.File]::ReadAllText($historyPath)
    $historyReport = $raw | ConvertFrom-Json
    $recent, $earlier = $historyReport.commands
    if ($historyReport.schema_version -ne 1 -or $historyReport.query -cne 'out:RESULT' -or !$historyReport.include_output -or !$historyReport.output_only -or
        $historyReport.order -cne 'newest' -or $historyReport.commands.Count -ne 2 -or
        $recent.pane.id -ne $after -or $recent.pane.profile -cne 'History after' -or $recent.id -ne $afterCommand -or
        $earlier.pane.id -ne $before -or $earlier.pane.profile -cne 'History before' -or $earlier.id -ne $beforeCommand -or
        $recent.exit_code -ne 0 -or $earlier.exit_code -ne 5 -or !$recent.matched_output -or !$earlier.matched_output -or
        !$recent.output_available -or !$earlier.output_available -or $raw -match 'old result|new result|unchanged') {
        throw "History report changed the captures or included output text: $raw"
    }
    $valuePattern = [System.Windows.Automation.ValuePattern]::Pattern
    Wait-ForHistoryText 'picker sees the reference selected in pane history' {
        (Find-Element $referenceHeading) -and (Find-Element 'Compare with reference' $button).Current.IsEnabled
    }
    Click 'Clear reference'
    $field = Find-Element 'Search commands across panes' $edit
    $field.GetCurrentPattern($valuePattern).SetValue('old result')
    Wait-ForHistoryText 'only the earlier SSH capture matches' {
        (Find-Element $beforeRow $button) -and !(Find-Element $afterRow $button)
    }
    Invoke-NativeMenuAction 'Command output options' 'Open output in reader'
    Test-CommandReader
    Wait-Focus $after
    $null = Wait-CheckBox 'Include retained command output' ([System.Windows.Automation.ToggleState]::On)
    Wait-ForHistoryText 'the original search and earlier result survive the reader' {
        $search = Find-Element 'Search commands across panes' $edit
        $search -and $search.GetCurrentPattern($valuePattern).Current.Value -ceq 'old result' -and
            (Find-Element $beforeRow $button) -and !(Find-Element $afterRow $button) -and
            (Find-Element 'Command output options' $button).Current.IsEnabled
    }
    if (Test-Path -LiteralPath $env:W11TERM_TEST_COPY_FILE) { throw 'Reading a capture changed the clipboard' }
    Invoke-NativeMenuAction 'Command output options' "Save output$ellipsis"
    $transcript = Join-Path $State 'earlier result.md'
    Save-ComparisonDialog 'Save command output' $transcript 'Command and output (*.md)'
    $expectedTranscript = @('**Command**','','```text','check result','```','','**Output** (exit 5)','','```text','unchanged','old result','```','') -join [char]10
    Wait-ForHistoryText 'Markdown includes the command from the filtered, inactive SSH pane' {
        [IO.File]::Exists($transcript) -and [IO.File]::ReadAllText($transcript) -ceq $expectedTranscript -and
            (Find-Element 'Command output options' $button).Current.IsEnabled -and (Find-Element $beforeRow $button)
    }
    # The next Save must default back to plain output without command arguments.
    Invoke-NativeMenuAction 'Command output options' "Save output$ellipsis"
    $dialog = Wait-Until 'owned selected capture save dialog' { Find-OwnedDialog 'Save command output' }
    $name = "pane-$before-command-$beforeCommand.txt"
    Set-ExportFixtureName $dialog $name
    $null = Wait-Until 'save only the selected capture' { [FixtureDialog]::ClickButton($dialog, 1) }
    $saved = Join-Path $State $name
    Wait-ForHistoryText 'complete original output from the inactive pane and the original filter' {
        [IO.File]::Exists($saved) -and [IO.File]::ReadAllText($saved) -ceq "unchanged`r`nold result`r`n" -and
            (Find-Element 'Search commands across panes' $edit).GetCurrentPattern($valuePattern).Current.Value -ceq 'old result' -and
            (Find-Element $beforeRow $button) -and !(Find-Element $afterRow $button)
    }
    Click 'Use output as reference'
    Wait-ForHistoryText 'the picker keeps the reference and refuses a self-comparison' {
        (Find-Element $referenceHeading) -and !(Find-Element 'Compare with reference' $button).Current.IsEnabled
    }
    $field.GetCurrentPattern($valuePattern).SetValue('new result')
    Wait-ForHistoryText 'the second capture remains comparable after filtering out the first' {
        (Find-Element $afterRow $button) -and !(Find-Element $beforeRow $button) -and
            (Find-Element 'Compare with reference' $button).Current.IsEnabled
    }
    Click 'Compare with reference'
    Wait-ForHistoryText 'direct search comparison uses the two distinct captures' {
        (Find-Element 'Command output differences') -and (Find-Element $referenceHeading) -and
            (Find-Element "Removed line 2${dot}old result") -and (Find-Element "Added line 2${dot}new result")
    }
    Click 'Back to search results'
    $field = Wait-PickerEditor 'Search commands across panes' 'restored command output comparison'
    Wait-ForHistoryText 'return restores the filter, output matches and reference' {
        $field.GetCurrentPattern($valuePattern).Current.Value -ceq 'new result' -and
            (Find-Element $afterRow $button) -and (Find-Element $referenceHeading)
    }
    Press-Key 0x1b
    $null = Wait-Until 'Escape closes the restored history picker' { !(Find-Element 'Search commands across panes') }
    Wait-Focus $after
    Run-Palette 'Command history'
    (Search-Control).GetCurrentPattern($valuePattern).SetValue('no-such-captured-command')
    Wait-ForHistoryText 'the history model applies the nonmatching query' { Find-Element 'No matching commands' }
    (Search-Control).GetCurrentPattern($valuePattern).SetValue('CHECK result')
    Wait-ForHistoryText 'the history model restores the capture for the new query' {
        Find-Element "Selected, check result${dot}exit 0" $button
    }
    Click 'Compare with reference'
    $selectedHeading = "Selected${dot}History after${dot}Pane $after${dot}Capture $afterCommand${dot}exit 0${dot}check result"
    $removed = "Removed line 2${dot}old result"
    $added = "Added line 2${dot}new result"
    Wait-ForHistoryText 'the changed lines and exact capture IDs are shown' {
        (Find-Element 'Command output differences') -and (Find-Element $referenceHeading) -and
            (Find-Element $selectedHeading) -and (Find-Element $removed) -and (Find-Element $added)
    }
    $liveTiming = Wait-Until 'one elapsed line for the two live captures' { Get-ComparisonTiming }
    Click "Save full differences$ellipsis"
    $dialog = Wait-Until 'owned command differences save dialog' { Find-OwnedDialog 'Save command output differences' }
    $path = Join-Path $State "command-diff-$before-$beforeCommand-to-$after-$afterCommand.txt"
    Set-ExportFixtureName $dialog ([IO.Path]::GetFileName($path))
    $null = Wait-Until 'publish the full diff' { [FixtureDialog]::ClickButton($dialog, 1) }
    $null = Wait-Until 'published diff file' { [IO.File]::Exists($path) }
    $lines = [IO.File]::ReadAllLines($path)
    if ($lines.Count -ne 5 -or $lines[0] -cne $referenceHeading -or $lines[1] -cne $selectedHeading -or
        $lines[2] -cne $liveTiming -or $lines[3] -cne $removed -or $lines[4] -cne $added) {
        throw "Unexpected exported differences: $($lines -join ' | ')"
    }

    Click "Save both command outputs$ellipsis"
    $dialog = Wait-Until 'owned command archive save dialog' { Find-OwnedDialog 'Save both command outputs' }
    Set-ExportFixtureName $dialog 'command-output.w11diff'
    $null = Wait-Until 'save the complete pair of outputs' { [FixtureDialog]::ClickButton($dialog, 1) }
    $guiPair = Join-Path $State 'command-output.w11diff'
    $null = Wait-Until 'GUI archive is published' { [IO.File]::Exists($guiPair) }
    if ([IO.File]::ReadAllText($guiPair) -cne [IO.File]::ReadAllText($cliPair)) {
        throw 'The GUI and CLI saved different captures'
    }
    Click 'Back to command history'
    Wait-ForHistoryText 'the same search and selection are restored' {
        $field = Find-Element 'Search command history' $edit
        $field -and $field.GetCurrentPattern($valuePattern).Current.Value -ceq 'CHECK result' -and
            (Find-Element "Selected, check result${dot}exit 0" $button)
    }
    foreach ($choice in 'Previous run','Previous successful run') {
        $prior = if ($choice -eq 'Previous run') { 'flaky' } else { 'healthy' }
        Invoke-NativeMenuAction 'Compare earlier runs' $choice
        Wait-ForHistoryText "$choice compares the selected capture to $prior" {
            (Find-Element 'Command output differences') -and (Find-Element $selectedHeading) -and
                (Find-Element "Removed line 1$dot$prior") -and (Find-Element $added)
        }
        Click 'Back to command history'
        Wait-ForHistoryText 'comparing earlier runs kept the other host pinned' {
            (Find-Element $referenceHeading) -and (Find-Element "Selected, check result${dot}exit 0" $button)
        }
    }

    Invoke-NativeMenuAction 'Compare earlier runs' "Run history$ellipsis"
    $runHistory = {
        (Find-Element 'Run history') -and (Find-Element "3 retained runs${dot}Oldest to newest") -and
            ((Get-NativeTextLabels) -like "Earlier successful runs${dot}Median*1 timed*") -and
            (Find-Element 'Compare capture 1 with capture 4' $button).Current.IsEnabled -and
            (Find-Element 'Compare capture 2 with capture 4' $button).Current.IsEnabled -and
            !(Find-Element 'Compare capture 3 with capture 4' $button)
    }
    Wait-ForHistoryText 'run history excludes the unrelated command and counts only the earlier success in the median' $runHistory
    # The only successful baseline is capture 1. The shortcut should open
    # that capture directly, even if the more recent failure took less time.
    Click 'Compare with a successful run'
    Wait-ForHistoryText 'the direct shortcut selects the one timed success' {
        (Find-Element 'Command output differences') -and (Find-Element $selectedHeading) -and
            (Find-Element "Removed line 1$($dot)healthy") -and (Find-Element 'Back to run history' $button)
    }
    Click 'Back to run history'
    Wait-ForHistoryText 'Back from the successful run restores the table' $runHistory
    foreach ($run in @(
        @{ Capture = $previous.before; Output = 'flaky'; Back = 'Back to run history' },
        @{ Capture = $green.before; Output = 'healthy'; Back = 'Go back in active view' }
    )) {
        $id = $run.Capture.id
        $rowHeading = "Reference${dot}History after${dot}Pane $after${dot}Capture $id${dot}exit $($run.Capture.exit_code)${dot}check result"
        Click "Compare capture $id with capture $afterCommand"
        Wait-ForHistoryText "capture $id is compared with the selected run instead of the pinned host" {
            (Find-Element 'Command output differences') -and (Find-Element $rowHeading) -and
                (Find-Element $selectedHeading) -and (Find-Element "Removed line 1$dot$($run.Output)") -and
                (Find-Element $added) -and !(Find-Element $removed) -and
                (Find-Element 'Back to run history' $button)
        }
        Click $run.Back
        Wait-ForHistoryText "Back from capture $id restores the three retained runs" $runHistory
    }
    Click 'Back to command history'
    Wait-ForHistoryText 'leaving run history restores the search, selected run and other host reference' {
        $field = Find-Element 'Search command history' $edit
        $field -and $field.GetCurrentPattern($valuePattern).Current.Value -ceq 'CHECK result' -and
            (Find-Element "Selected, check result${dot}exit 0" $button) -and (Find-Element $referenceHeading) -and
            (Find-Element 'Compare with reference' $button).Current.IsEnabled
    }
    $null = Control @('close-pane','--pane',"$before")
    $null = Wait-Until 'closing the source invalidates its reference' { Find-Element 'The reference capture is no longer retained.' }
    $offline = & $Cli check-file-comparison $guiPair | ConvertFrom-Json
    if ($LASTEXITCODE -ne 0 -or !$offline.ok -or $offline.result.matches -or
        !$offline.result.exit_codes_compared -or $offline.result.exit_codes_match -or
        $offline.result.before.exit_code -ne 5 -or $offline.result.after.exit_code -ne 0 -or
        $offline.result.kind -ne 'pane' -or $offline.result.first_difference.line -ne 2) {
        throw 'The offline comparison lost the difference after closing the reference pane'
    }
    Assert-CommandTiming $offline.result $beforeMs $afterMs

    # OSC 133 start and end can arrive together. Give the test copy distinct
    # durations so a wrong-side lookup cannot pass just because both were zero.
    $archive.command_durations_ms = @(($afterMs + 75), ($afterMs + 17))
    [IO.File]::WriteAllText($guiPair, ($archive | ConvertTo-Json -Depth 5 -Compress))
    $saved = $compare + @('--against-comparison',$guiPair,'--require-match')
    $reused = Join-Path $State 'reused.w11diff'
    $same = Control ($saved + @('--side','after','--save-comparison',$reused))
    if (!$same.matches -or !$same.exit_codes_compared -or $same.before.kind -ne 'comparison' -or
        $same.before.side -ne 'after' -or $same.before.exit_code -ne 0) {
        throw 'Could not reuse the saved current run as a reference'
    }
    Assert-CommandTiming $same ($afterMs + 17) $afterMs
    $recheck = & $Cli check-file-comparison $reused --require-match | ConvertFrom-Json
    if ($LASTEXITCODE -ne 0 -or !$recheck.result.matches -or !$recheck.result.exit_codes_match -or
        !$recheck.result.output_matches -or ($recheck.result | ConvertTo-Json -Depth 5) -match 'new result|check result|unchanged') {
        throw 'A timing-only difference changed the offline result or exposed command text'
    }
    Assert-CommandTiming $recheck.result ($afterMs + 17) $afterMs
    $changed = & $Cli --pid $app.Id @saved --side before | ConvertFrom-Json
    if ($LASTEXITCODE -ne 2 -or !$changed.ok -or $changed.result.matches -or
        $changed.result.before.exit_code -ne 5 -or $changed.result.first_difference.line -ne 2 -or
        ($changed.result | ConvertTo-Json -Depth 5) -match 'w11diff|old result|new result|check result|unchanged') {
        throw 'The saved reference was not available after closing its source SSH pane'
    }
    Assert-CommandTiming $changed.result ($afterMs + 75) $afterMs
    $expired = Find-Element 'Compare with reference' $button
    if ($expired.Current.IsEnabled) { throw 'An expired reference was still comparable' }
    Click 'Clear reference'
    $null = Wait-Until 'clear the expired reference' { !(Find-Element 'The reference capture is no longer retained.') }
    $expected = Join-Path $State 'private expected output.txt'
    $currentText = ([IO.File]::ReadAllText($cliPair) | ConvertFrom-Json).after.text
    [IO.File]::WriteAllText($expected, ('[2026-12-13T01:23:45-08:00] ' + $currentText))
    $timed = Control ($compare + @('--against-file',$expected,'--expect-exit-code','0','--ignore-timestamps','--require-match'))
    if (!$timed.matches -or !$timed.ignore_timestamps -or $timed.exact_output_matches -or !$timed.exit_codes_match) {
        throw 'The live comparison did not distinguish equivalent messages from identical bytes'
    }
    [IO.File]::WriteAllText($expected, $currentText)
    $againstFile = $compare + @('--against-file',$expected,'--require-match')
    $exact = Control ($againstFile + @('--expect-exit-code','0'))
    if (!$exact.matches -or !$exact.exit_codes_compared -or $exact.before.kind -ne 'file') {
        throw 'The local reference and expected status did not match'
    }
    Assert-CommandTiming $exact $null $afterMs
    $mismatch = & $Cli --pid $app.Id @againstFile --expect-exit-code 7 | ConvertFrom-Json
    if ($LASTEXITCODE -ne 2 -or !$mismatch.ok -or !$mismatch.result.output_matches -or
        $mismatch.result.exit_codes_match -or ($mismatch.result | ConvertTo-Json -Depth 5) -match 'private expected|new result') {
        throw 'A local reference with a different expected status should fail the check'
    }
    Invoke-NativeMenuAction 'Compare earlier runs' "Local text file$ellipsis"
    $dialog = Wait-OwnedDialog 'Choose a local file to compare'
    $null = Wait-Until 'enter the local file path' { [FixtureDialog]::SetCommonDialogFilename($dialog, $expected) }
    $null = Wait-Until 'read the local reference file' { [FixtureDialog]::ClickButton($dialog, 1) }
    Wait-ForHistoryText 'local file compares text only' {
        (Find-Element 'Compare command with text file') -and (Find-Element 'The captured text is identical.') -and
            (Find-Element "Reference$($dot)Local text file$($dot)text only") -and !(Find-Element 'Use first saved capture')
    }
    Click 'Close comparison'
    Wait-ForHistoryText 'return after local file' {
        (Find-Element "Selected, check result$($dot)exit 0" $button) -and !(Find-Element 'Close comparison' $button)
    }
    Invoke-NativeMenuAction 'Compare earlier runs' "Saved comparison$ellipsis"
    $dialog = Wait-OwnedDialog 'Open saved file comparison'
    $null = Wait-Until 'choose the command archive' { [FixtureDialog]::SetCommonDialogFilename($dialog, $guiPair) }
    $null = Wait-Until 'load the command archive' { [FixtureDialog]::ClickButton($dialog, 1) }
    Wait-ForHistoryText 'the second saved capture matches by default' {
        (Find-Element 'Compare with saved command') -and (Find-Element 'The captured text is identical.') -and
            (Find-Element "Reference$($dot)Second saved capture$($dot)exit 0") -and
            (Get-ComparisonTiming) -like '*17 ms faster'
    }
    # The two sides should come from one immutable read.
    [IO.File]::WriteAllText($guiPair, 'replaced after opening')
    Click 'Use first saved capture'
    Wait-ForHistoryText 'the original first side still shows changed lines and status' {
        $diff = Find-Element 'Text differences'
        if (!$diff) { return }
        $text = $diff.GetCurrentPattern([System.Windows.Automation.TextPattern]::Pattern).DocumentRange.GetText(-1)
        (Find-Element 'Exit code changed from 5 to 0.') -and
            $text.Contains('old result') -and $text.Contains('new result') -and (Get-ComparisonTiming) -like '*75 ms faster'
    }
    $savedTiming = Get-ComparisonTiming
    $report = Join-Path $State 'saved command differences.txt'
    Click "Save full differences$ellipsis"
    Save-ComparisonDialog 'Save pane comparison as text' $report
    $null = Wait-Until 'full report for the first saved capture' { [IO.File]::Exists($report) }
    $timing = @([IO.File]::ReadAllLines($report) -like "Elapsed${dot}*")
    if ($timing.Count -ne 1 -or $timing[0] -cne $savedTiming) { throw 'Saved comparison exported a different timing' }
    Click 'Use second saved capture'
    Wait-ForHistoryText 'restoring the second capture clears the previous status' {
        (Find-Element 'The captured text is identical.') -and !(Find-Element 'Exit code changed from 5 to 0.') -and
            (Get-ComparisonTiming) -like '*17 ms faster'
    }
    Click 'Close comparison'
    Wait-ForHistoryText 'return to the same command without a new live pin' {
        (Find-Element "Selected, check result$($dot)exit 0" $button) -and
            !(Find-Element 'Close comparison' $button) -and !(Find-Element 'Clear reference' $button)
    }
    Invoke-NativeMenuAction 'Compare earlier runs' "Local text file$ellipsis"
    $dialog = Wait-OwnedDialog 'Choose a local file to compare'
    $null = Wait-Until 'cancel the local reference picker' { [FixtureDialog]::ClickButton($dialog, 2) }
    Wait-ForHistoryText 'cancel keeps the same command ready for another comparison' {
        $menu = Find-Element 'Compare earlier runs' $button
        !(Find-OwnedDialog 'Choose a local file to compare') -and $menu -and $menu.Current.IsEnabled -and
            (Find-Element "Selected, check result$($dot)exit 0" $button) -and !(Find-Element 'Close comparison' $button)
    }
} catch {
    throw "$($_.Exception.Message) at $($_.ScriptStackTrace)"
} finally {
    Close-FixtureApp $app
}
