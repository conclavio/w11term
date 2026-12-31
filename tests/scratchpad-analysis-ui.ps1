param([Parameter(Mandatory)][string]$Gui, [Parameter(Mandatory)][string]$Cli,
      [Parameter(Mandatory)][string]$State)
. (Join-Path $PSScriptRoot 'support/mixed-tab-layout.ps1')
. (Join-Path $PSScriptRoot 'support/analysis.ps1')
$edit = [System.Windows.Automation.ControlType]::Edit
$value = [System.Windows.Automation.ValuePattern]::Pattern
$env:W11TERM_OPENROUTER_FIXTURE_PORT = [IO.File]::ReadAllText((Join-Path $State 'port'))
$peer = [IO.File]::ReadAllText((Join-Path $State 'peer'))
$trace = Join-Path $peer 'scratchpad-exec'
$include = 'Include scratchpad results'
$send = 'Send reviewed request'

function Invoke-SuggestedCheck([int]$Index) {
    $run = Wait-Until 'only the two shell blocks offer Run beside Copy' {
        $root = [System.Windows.Automation.AutomationElement]::FromHandle($window)
        $name = [System.Windows.Automation.PropertyCondition]::new(
            [System.Windows.Automation.AutomationElement]::NameProperty, 'Run in scratchpad')
        $runs = @($root.FindAll([System.Windows.Automation.TreeScope]::Descendants, $name) |
            Where-Object { $_.Current.ControlType -eq $button })
        if ($runs.Count -eq 2 -and $runs[$Index].Current.IsEnabled -and
            (Find-Element 'Copy code block 1' $button) -and (Find-Element 'Copy code block 2' $button) -and
            (Find-Element 'Copy code block 3' $button)) { $runs[$Index] }
    }
    Invoke-Button $run
}

function Open-RunReview([int]$Index, [string]$Expected) {
    Invoke-SuggestedCheck $Index
    $null = Wait-Until "review the selected command '$Expected' before execution" {
        (Read-AnalysisField 'Scratchpad command') -ceq $Expected -and
            (Find-Element 'Run on SSH' $button) -and (Find-Element 'Cancel' $button)
    }
}

function Wait-ParallelReview([string[]]$Commands, [bool]$Enabled) {
    $label = "Run $($Commands.Count) together"
    $null = Wait-Until "'$label' enabled=$Enabled for [$($Commands -join ', ')]" {
        try {
            $run = Find-Element $label $button
            if (!$run -or $run.Current.IsEnabled -ne $Enabled -or (Find-Element 'Run on SSH' $button)) { return }
            for ($i = 0; $i -lt $Commands.Count; $i++) {
                $name = if ($i -eq 0) { 'Scratchpad command' } else { "Scratchpad command $($i + 1)" }
                $field = Find-Element $name $edit
                $pattern = $null
                if (!$field -or !$field.TryGetCurrentPattern($value, [ref]$pattern) -or
                    !$pattern -or $pattern.Current.Value -cne $Commands[$i]) { return }
            }
            $true
        } catch {
            if (!(Test-RetiredNativeProvider $_)) { throw }
        }
    }
}

function Test-CheckSets([string[]]$Templates) {
    $sets = 'Check sets' + [char]0x2026
    $file = Join-Path $env:W11TERM_DATA_DIR 'saved-check-sets.json'
    $preview = 'Preview check set Service pair'
    Click $sets
    Click ('Save current checks' + [char]0x2026)
    $null = Wait-Until 'saving shows both checks without Run' {
        (Find-Element $Templates[0]) -and (Find-Element $Templates[1]) -and !(Find-Element 'Run 2 together' $button)
    }
    Set-Field 'Check set name' 'Service pair'
    Click 'Save set'
    $null = Wait-Until 'saved set is listed' { Find-Element $preview $button }
    $saved = [IO.File]::ReadAllText($file)
    $entry = (ConvertFrom-Json -InputObject $saved)[0]
    if ($entry.name -cne 'Service pair' -or ($entry.commands -join '|') -cne ($Templates -join '|') -or
        ($entry.PSObject.Properties.Name -join ',') -cne 'name,commands') { throw 'Unexpected check set data' }
    Click 'Back to check review'
    Wait-ParallelReview $Templates $true
    Set-Field 'Scratchpad command' 'first unsent draft'
    Set-Field 'Scratchpad command 2' 'second unsent draft'
    $draft = @('first unsent draft', 'second unsent draft')
    Wait-ParallelReview $draft $true
    Click $sets
    Set-Field 'Search check sets' 'missing-witness'
    $null = Wait-Until 'set search reports no matches' { Find-Element 'No matching check sets.' }
    Set-Field 'Search check sets' 'srvcpair journalctl'
    Click $preview
    $null = Wait-Until 'the selected set is previewed before loading' {
        (Find-Element $Templates[1]) -and (Find-Element 'Load for review' $button) -and !(Find-Element 'Run 2 together' $button)
    }
    [IO.File]::WriteAllText($file, $saved.Replace('systemctl status', 'systemctl show'))
    Click 'Load for review'
    $null = Wait-Until 'stale set requires a fresh preview' {
        Find-Element 'That check set changed. Review the current version before loading.'
    }
    [IO.File]::WriteAllText($file, $saved)
    Click 'Back to check review'
    Wait-ParallelReview $draft $true
    Click $sets
    Click $preview
    Click 'Load for review'
    Wait-ParallelReview $Templates $true
    Click $sets
    Click 'Restore previous checks'
    Wait-ParallelReview $draft $true
    Click $sets
    Click $preview
    Click 'Load for review'
    Wait-ParallelReview $Templates $true
    Click $sets
    Click $preview
    Click 'Edit check set'
    Set-Field 'Check set name' 'Discard this'
    Click 'Discard edits'
    $null = Wait-Until 'discarding edits keeps the original set' { Find-Element $preview $button }
    if ([IO.File]::ReadAllText($file) -cne $saved) { throw 'Discarding set edits changed storage' }
    Click $preview
    Click 'Edit check set'
    Set-Field 'Check set name' 'Service log first'
    Click 'Move saved check 2 up'
    $null = Wait-Until 'checks reordered in the local editor' {
        (Read-AnalysisField 'Saved check 1') -ceq $Templates[1] -and
        (Read-AnalysisField 'Saved check 2') -ceq $Templates[0]
    }
    Click 'Add check to set'
    $null = Wait-Until 'a blank check cannot be saved' {
        (Find-Element 'Saved check 3' $edit) -and !(Find-Element 'Save changes to set' $button).Current.IsEnabled
    }
    Set-Field 'Saved check 3' 'uptime'
    Click 'Remove saved check 2'
    $null = Wait-Until 'removal leaves two ordered checks' {
        (Read-AnalysisField 'Saved check 2') -ceq 'uptime' -and !(Find-Element 'Saved check 3' $edit)
    }
    Click 'Save changes to set'
    $renamed = 'Preview check set Service log first'
    $null = Wait-Until 'only the revised name remains in the library' {
        (Find-Element $renamed $button) -and !(Find-Element $preview $button)
    }
    Click 'Back to check review'
    Wait-ParallelReview $Templates $true
    Click $sets
    Click $renamed
    $saved = [IO.File]::ReadAllText($file)
    $entry = (ConvertFrom-Json -InputObject $saved)[0]
    if (($entry.commands -join '|') -cne ($Templates[1] + '|uptime')) { throw 'Unexpected revised commands' }
    Click ('Remove set' + [char]0x2026)
    $null = Wait-Until 'removal needs confirmation' { Find-Element 'Confirm removal' $button }
    if ([IO.File]::ReadAllText($file) -cne $saved) { throw 'Removed a set before approval' }
    Click 'Confirm removal'
    $null = Wait-Until 'the set is gone' { Find-Element 'Check set removed.' }
    Click 'Back to check review'
    Wait-ParallelReview $Templates $true
    if ([IO.File]::ReadAllText($trace)) { throw 'Browsing saved sets submitted a check' }
}

function Test-SavedScratchpadCommand {
    if ($env:W11TERM_DATA_DIR -ne (Join-Path $State 'data')) { throw 'Expected isolated saved commands' }
    $library = Join-Path $env:W11TERM_DATA_DIR 'saved-commands.json'
    $contents = '[{"name":"Service logs","text":"journalctl -u worker"},{"name":"System load","text":"uptime"}]'
    [IO.File]::WriteAllText($library, $contents)
    $open = 'Choose saved command for check 2'
    $logs = 'Choose saved check Service logs'
    $query = 'Search saved checks'
    $first = Read-AnalysisField 'Scratchpad command'
    Invoke-NativeFlyoutAction 'Add check' 'Custom command' 'Recheck vmstat 1 5'
    Set-Field 'Scratchpad command 2' 'manual draft'
    Click $open
    $null = Wait-Until 'searching saved commands hides Run and leaves both drafts intact' {
        (Find-Element $logs $button) -and (Find-Element 'Choose saved check System load' $button) -and
            !(Find-Element 'Run 2 together' $button) -and !(Find-Element 'Run on SSH' $button)
    }
    Click 'Back to check review'
    Wait-ParallelReview @($first, 'manual draft') $true
    Click $open
    Set-Field $query 'srvclgs worker'
    $null = Wait-Until 'both saved name and command text participate in search' {
        (Find-Element $logs $button) -and !(Find-Element 'Choose saved check System load' $button)
    }
    [IO.File]::WriteAllText($library, $contents.Replace('worker', 'worker-v2'))
    Click $logs
    $null = Wait-Until 'stale library entry must be reviewed again' {
        (Find-Element 'That saved command changed. Review the updated list and choose again.') -and
            (Find-Element 'journalctl -u worker-v2') -and !(Find-Element 'Run 2 together' $button)
    }
    Click $logs
    Wait-ParallelReview @($first, 'journalctl -u worker-v2') $true
    Click 'Undo replacement'
    Wait-ParallelReview @($first, 'manual draft') $true

    $beforeSave = [IO.File]::ReadAllText($library)
    Click $open
    Click 'Save this check'
    $null = Wait-Until 'the save review warns about plain text and shows the second check without Run' {
        (Find-Element 'Saved commands are stored in plain text on this device. Remove secrets before saving.') -and
        (Read-ScratchpadPreview 'scratchpad-command-to-save') -ceq 'manual draft' -and
            !(Find-Element 'Run 2 together' $button)
    }
    Set-Field 'Saved command name' 'Discard this name'
    Click 'Cancel saving command'
    Click 'Back to check review'
    Wait-ParallelReview @($first, 'manual draft') $true
    if ([IO.File]::ReadAllText($library) -cne $beforeSave) { throw 'Canceling wrote to saved commands' }

    Click $open
    Set-Field $query 'System load'
    $null = Wait-Until 'the picker is filtered before saving' {
        (Find-Element 'Choose saved check System load' $button) -and !(Find-Element $logs $button)
    }
    Click 'Save this check'
    Set-Field 'Saved command name' 'System load'
    Click 'Save to commands'
    $null = Wait-Until 'duplicate name leaves the check available to rename' {
        (Find-Element 'A command named System load already exists.') -and (Find-Element 'Saved command name' $edit)
    }
    if ([IO.File]::ReadAllText($library) -cne $beforeSave) { throw 'Duplicate name overwrote a saved command' }
    Set-Field 'Saved command name' 'Manual check'
    $null = Wait-Until 'the new name clears the duplicate error' {
        !(Find-Element 'A command named System load already exists.')
    }
    Click 'Save to commands'
    $null = Wait-Until 'saving clears the filter and reloads the picker without returning to Run' {
        (Find-Element 'Command saved. Return to the review to run it.') -and
            (Find-Element 'Choose saved check Manual check' $button) -and (Find-Element $logs $button) -and
            (Read-AnalysisField $query) -ceq '' -and !(Find-Element 'Run 2 together' $button)
    }
    $entries = [IO.File]::ReadAllText($library) | ConvertFrom-Json
    $saved = $entries | Where-Object name -ceq 'Manual check'
    if ($entries.Count -ne 3 -or ($entries | Where-Object name -ceq 'Service logs').text -cne 'journalctl -u worker-v2' -or
        ($entries | Where-Object name -ceq 'System load').text -cne 'uptime' -or $saved.text -cne 'manual draft' -or
        (($saved.PSObject.Properties.Name | Sort-Object) -join ',') -cne 'name,text') {
        throw 'Expected the existing library plus only the name and exact command from check 2'
    }
    Click 'Back to check review'
    Wait-ParallelReview @($first, 'manual draft') $true
    $templates = @('systemctl status {{unit}}', 'journalctl -u {{unit}}')
    Set-Field 'Scratchpad command' $templates[0]
    Set-Field 'Scratchpad command 2' $templates[1]
    Wait-ParallelReview $templates $true
    Test-CheckSets $templates
    Click 'Fill check placeholders'
    Set-Field 'Value for unit' 'worker'
    $null = Wait-Until 'one value updates both lines and Run stays hidden' {
        (Find-Element "systemctl status worker`njournalctl -u worker") -and !(Find-Element 'Run 2 together' $button)
    }
    Click 'Cancel placeholder values'
    Wait-ParallelReview $templates $true
    Click 'Fill check placeholders'
    Set-Field 'Value for unit' 'api'
    $null = Wait-Until 'every preview uses the new service' { Find-Element "systemctl status api`njournalctl -u api" }
    Click 'Apply to checks'
    Wait-ParallelReview @('systemctl status api', 'journalctl -u api') $true
    if (![string]::IsNullOrEmpty([IO.File]::ReadAllText($trace))) { throw 'Filling placeholders ran SSH checks' }
    Set-Field 'Scratchpad command' $first
    Wait-ParallelReview @($first, 'journalctl -u api') $true
    Click 'Remove check 2'
    $null = Wait-Until 'the original approved target still has only the top draft' {
        (Find-Element 'Run on SSH' $button) -and (Read-AnalysisField 'Scratchpad command') -ceq $first
    }
    if ([IO.File]::ReadAllText($trace)) { throw 'Choosing a saved check submitted a command' }
}

# The results sit below a long reply. Walk back from the bottom in
# overlapping pages rather than restarting at the top on each action.
function Invoke-ScratchpadPreset([string]$Preset, [switch]$Cleanup) {
    $name = if ($Cleanup) { 'Clean up scratchpad' } else { 'Select scratchpad results' }
    # A new reading or selection can finish layout after the first visibility
    # check. Reveal the current button as part of opening the flyout. Retry
    # scrolling only, never the action that selects or removes readings.
    $search = @{ scroll = $null }
    $item = Get-NativeMenuAction $name $Preset -Reveal {
        try {
            $trigger = Find-Element $TriggerName $button
            if (!$trigger -or !$trigger.Current.IsEnabled -or !$trigger.Current.IsOffscreen) { return }
            if (!$search.scroll -or !$search.scroll.Current.VerticallyScrollable) {
                $search.scroll = Find-NativeVerticalScroll $trigger
                if ($search.scroll) { $search.scroll.SetScrollPercent(-1, 100) }
                return
            }
            $view = $search.scroll.Current.VerticalViewSize
            $percent = $search.scroll.Current.VerticalScrollPercent
            $script:diagnostic = "menu=$($trigger.Current.BoundingRectangle) scroll=$percent view=$view"
            if ($view -gt 0 -and $view -lt 100) {
                $step = 75.0 * $view / (100 - $view)
                $target = if ($percent -le 0) { 100 } else { [Math]::Max(0.0, $percent - $step) }
                $search.scroll.SetScrollPercent(-1, $target)
            }
        } catch {
            if ($_.Exception.GetBaseException() -isnot [System.InvalidOperationException] -and
                !(Test-RetiredNativeProvider $_)) { throw }
            $search.scroll = $null
        }
    }
    Invoke-Button $item
}

function Test-HealthScratchpad {
    $question = 'Compare this reading with triage'
    Set-Field 'Ask a follow-up' $question
    Click 'Collect SSH Health'
    $null = Wait-Until 'one snapshot is available locally without staging a request' {
        (Find-Element '1 result') -and (Find-Element $include $button) -and
            !(Find-Element 'Scratchpad results' $edit) -and !(Find-Element $send $button)
    }
    $null = Wait-CheckBox 'Include scratchpad result 1' On
    if (Find-Element 'Include local summaries only' $button) {
        throw 'A single Health snapshot should not offer interval summaries'
    }
    Click 'Edit scratchpad result 1'
    $reading = Read-AnalysisField 'Scratchpad result 1'
    foreach ($expected in 'SSH Health snapshot','Load average','7.25','RAM available','Swap','CPU some','14.5','Memory full','I/O full') {
        if (!$reading.Contains($expected)) { throw "Missing '$expected' in the Health snapshot" }
    }
    if ($reading -match '0b95c6a7|health-private|127\.0\.0\.1|palette-ssh|private-disk|private-link|Busiest block|Highest traffic') {
        throw 'The snapshot included private host or filesystem information'
    }
    if (Find-Element 'Review scratchpad check 1 again' $button) {
        throw 'A Health snapshot should never become a runnable command'
    }
    Click 'Edit scratchpad result 1'
    [IO.File]::Copy((Join-Path $peer 'health-next'), (Join-Path $peer 'health-sample'), $true)
    Click 'Collect SSH Health'
    $null = Wait-Until 'two local Health snapshots' { Find-Element '2 results' }
    Invoke-ScratchpadPreset 'Select latest per check'
    $null = Wait-CheckBox 'Include scratchpad result 1' Off
    $null = Wait-CheckBox 'Include scratchpad result 2' On
    Invoke-ScratchpadPreset 'Select latest pairs'
    $null = Wait-CheckBox 'Include scratchpad result 1' On
    $null = Wait-CheckBox 'Include scratchpad result 2' On
    if (!(Find-Element 'Compare selected results' $button) -or
        (Find-Element 'Review selected checks again' $button)) {
        throw 'Health pairs should allow comparison without command execution'
    }
    Invoke-ScratchpadPreset 'Select latest per check'
    $null = Wait-CheckBox 'Include scratchpad result 1' Off
    $null = Wait-Until 'only the new reading has a local interval' {
        Find-Element 'Include local summaries only' $button
    }
    Click 'Edit scratchpad result 2'
    $latest = Read-AnalysisField 'Scratchpad result 2'
    foreach ($expected in 'SSH Health over 5 s', 'CPU busy 50%', 'Busiest CPU 1 at 100%',
                          'CPU some stalls 123.400 ms', 'Memory full stalls 0.000 ms', 'I/O full stalls 0.000 ms',
                          'Busy 40%', 'Write 10240 B/s', 'RX 20 B/s', 'TX 20 B/s', 'RX drops 1',
                          'Swap in 0.000 pages/s', 'Swap out 20.000 pages/s', 'Major page faults 0.200 faults/s') {
        if (!$latest.Contains($expected)) { throw "Missing '$expected' in the measured interval" }
    }
    if ($latest.Contains('OOM kills')) { throw 'Missing OOM counts became a measured value' }
    if ($latest -match 'total=|CPU full|252800') { throw 'Health intervals must omit raw pressure counters and CPU full' }
    Set-Field 'Scratchpad result 2' ($latest.Replace('7.25', '[masked load]').Replace('Busiest CPU 1', 'Busiest CPU [masked]'))
    $null = Wait-Until 'editing retires the automatic interval excerpt' {
        !(Find-Element 'Include local summaries only' $button)
    }
    $probes = Join-Path $peer 'health-trace'
    $sampleFile = Join-Path $peer 'health-sample'
    [IO.File]::Copy((Join-Path $peer 'health-start'), $sampleFile, $true)
    Click 'Measure 5 s'
    $null = Wait-Until 'the timed check starts a fresh probe' {
        @(Get-Content -LiteralPath $probes | Where-Object { $_ -match '^probe ' }).Count -eq 3
    }
    Click 'Stop collecting'
    $null = Wait-Until 'stopping preserves both previous results' {
        (Find-Element '2 results') -and (Find-Element 'Measure 5 s' $button).Current.IsEnabled
    }
    # Supply the second fixture only after the first probe has read its bytes.
    [IO.File]::WriteAllText((Join-Path $peer 'health-mode'), 'hold')
    Click 'Measure 5 s'
    $null = Wait-Until 'the new baseline is held' { Test-Path (Join-Path $peer 'health-ready') }
    [IO.File]::Copy((Join-Path $peer 'health-end'), $sampleFile, $true)
    [IO.File]::WriteAllText((Join-Path $peer 'health-mode'), 'sample')
    $timer = [Diagnostics.Stopwatch]::StartNew()
    [IO.File]::WriteAllText((Join-Path $peer 'health-release'), '')
    $null = Wait-Until 'one timed measurement adds a single result' { Find-Element '3 results' }
    if ($timer.Elapsed.TotalSeconds -lt 4.9) { throw 'Timed reading did not wait for its second probe' }
    Click 'Edit scratchpad result 3'
    $timed = Read-AnalysisField 'Scratchpad result 3'
    if (!$timed.Contains('CPU busy 25%') -or !$timed.Contains('Swap out 6.000 pages/s') -or
        !$timed.Contains('Busy 12%') -or !$timed.Contains('Write 9216 B/s') -or
        !$timed.Contains('TX 18 B/s') -or !$timed.Contains('RX drops 3') -or
        !$timed.Contains('CPU some stalls 37.020 ms') -or
        !$timed.Contains('Major page faults 0.600 faults/s')) {
        throw 'Timed result did not use its own fresh baseline'
    }
    Click 'Remove scratchpad result 3'
    $null = Wait-Until 'the timed copy is removed' { Find-Element '2 results' }
    $null = Wait-CheckBox 'Include scratchpad result 2' On
    Click $include
    $null = Wait-Until 'only the edited snapshot is staged and the question is preserved' {
        $text = Read-AnalysisField 'Scratchpad results'
        $text.Contains('[masked load]') -and !$text.Contains('7.25') -and
            $text.Contains('Busiest CPU [masked]') -and !$text.Contains('Busiest CPU 1') -and
            (Read-AnalysisField 'Ask a follow-up') -ceq $question -and !(Find-Element $send $button)
    }
    Click 'Review follow-up'
    Send-Reviewed 1
    $null = Wait-Until 'the explicitly reviewed snapshot reached the fixture' {
        Find-Element 'Combined results reviewed'
    }
}

function Test-SnapshotScratchpad {
    $dot = ' ' + [char]0xb7 + ' '
    $summaries = 'Include local summaries only'
    $checks = @(
        @{ Probe = 'free'; File = 'meminfo'; Raw = 'MemAvailable: 6144 kB'
           Summary = "Local snapshot${dot}6.0 MiB available of 8.0 MiB (total on line 1)${dot}No swap configured (stdout line 3)" },
        @{ Probe = 'uptime'; File = 'loadavg'; Raw = '1.25 0.50 0.20 2/50 123'
           Summary = "Local snapshot${dot}Load averages (1, 5, 15 min)${dot}1.25, 0.50, 0.20${dot}Uptime and user count unavailable (stdout line 1)" }
    )
    for ($i = 0; $i -lt $checks.Count; $i++) {
        $check = $checks[$i]
        $path = '/proc/' + $check.File
        if ($i -gt 0 -and !(Find-Element 'Triage samples')) { Click 'Show source report' }
        $null = Select-NativeComboItem 'Triage samples' ($check.Probe + $dot + 'Utility missing') -Close
        Click "Review $path alternative"
        $null = Wait-Until "the exact $path check awaits approval" {
            (Read-AnalysisField 'Scratchpad command') -ceq "cat $path" -and (Find-Element 'Run on SSH' $button)
        }
        if ([IO.File]::ReadAllLines($trace).Count -ne $i) { throw "Unexpected SSH command before approving $path" }
        [IO.File]::WriteAllText((Join-Path $peer ('approve-' + $check.File)), '')
        Click 'Run on SSH'
        $n = $i + 1
        $null = Wait-CheckBox "Include scratchpad result $n" On
        Click "Edit scratchpad result $n"
        $reading = Read-AnalysisField "Scratchpad result $n"
        if (!$reading.Contains($check.Summary) -or !$reading.Contains($check.Raw) -or
            (Find-Element 'Scratchpad results' $edit) -or (Find-Element $send $button)) {
            throw "Expected a local summary and raw evidence for $path before provider setup"
        }
        Click "Edit scratchpad result $n"
    }
    Click $summaries
    $expected = "Result 1$dot$($checks[0].Summary)`n`nResult 2$dot$($checks[1].Summary)"
    $null = Wait-Until 'only the two local snapshots are staged, without commands or raw output' {
        ((Read-AnalysisField 'Scratchpad results') -replace '\r\n?', "`n") -ceq $expected -and
            !(Find-Element $send $button)
    }
    Click 'Remove scratchpad results'
    Click 'Edit scratchpad result 1'
    Set-Field 'Scratchpad result 1' '[private memory reading]'
    $null = Wait-Until 'an edited reading cannot recreate its original summary' {
        !(Find-Element $summaries $button) -and (Find-Element $include $button)
    }
    (Wait-CheckBox 'Include scratchpad result 1' On).Toggle()
    Click $summaries
    $null = Wait-Until 'only the remaining unedited result is staged' {
        (Read-AnalysisField 'Scratchpad results') -ceq "Result 2$dot$($checks[1].Summary)" -and
            !(Find-Element $send $button)
    }
    Click 'Remove scratchpad results'
    (Wait-CheckBox 'Include scratchpad result 2' On).Toggle()
    $null = Wait-CheckBox 'Include scratchpad result 2' Off
    Click 'New SSH scratchpad check'
    $pressure = "cat /proc/pressure/cpu`ncat /proc/pressure/memory`ncat /proc/pressure/io"
    Set-Field 'Scratchpad command' ($pressure.Replace("`n", "`r"))
    $null = Wait-Until 'all three pressure files are reviewed as one SSH check' {
        $run = Find-Element 'Run on SSH' $button
        $run -and $run.Current.IsEnabled -and
            ((Read-AnalysisField 'Scratchpad command') -replace '\r\n?', "`n") -ceq $pressure
    }
    if ([IO.File]::ReadAllLines($trace).Count -ne 2) { throw 'Pressure check ran before SSH approval' }
    [IO.File]::WriteAllText((Join-Path $peer 'approve-pressure'), '')
    Click 'Run on SSH'
    $null = Wait-CheckBox 'Include scratchpad result 3' On
    Click $summaries
    $null = Wait-Until 'one multiline pressure summary omits commands and raw counters' {
        $draft = (Read-AnalysisField 'Scratchpad results') -replace '\r\n?', "`n"
        $draft.StartsWith("Result 3${dot}Local snapshot${dot}Pressure stalls (10 s, 1 min, 5 min)") -and
            $draft.Contains("`n") -and [regex]::Matches($draft, '(?m)^Result \d+').Count -eq 1 -and
            $draft.Contains("CPU some (stdout line 1)${dot}1.25% / 0.75% / 0.50%") -and
            $draft.Contains('Memory full (stdout line 4)') -and $draft.Contains('I/O full (stdout line 6)') -and
            $draft -notmatch 'total=|avg10=|\bcat\b|/proc/pressure/' -and !(Find-Element $send $button)
    }
}

function Test-CounterScratchpad {
    $question = 'Is the average hiding a busy core?'
    $dot = ' ' + [char]0xb7 + ' '
    $prefix = "Local interval${dot}CPU busy 50.0%${dot}Busiest CPU 1 at 100.0%"
    $null = Wait-Until 'the missing utility is available in the linked report' {
        (Find-Element 'Triage samples') -and (Find-Element 'Ask a follow-up' $edit)
    }
    Set-Field 'Ask a follow-up' $question
    $null = Select-NativeComboItem 'Triage samples' ('mpstat' + $dot + 'Utility missing') -Close
    Click 'Review /proc/stat alternative'
    $null = Wait-Until 'the exact paired counter command awaits approval' {
        (Read-AnalysisField 'Scratchpad command') -ceq "grep '^cpu' /proc/stat && sleep 2 && grep '^cpu' /proc/stat" -and
            (Find-Element 'Run on SSH' $button)
    }
    if ([IO.File]::ReadAllText($trace)) { throw 'Counter command ran before SSH approval' }
    [IO.File]::WriteAllText((Join-Path $peer 'approve-counters'), '')
    Click 'Run on SSH'
    $null = Wait-Until 'the local interval result is not shared automatically' {
        (Find-Element '1 result') -and (Find-Element $include $button) -and
            !(Find-Element 'Scratchpad results' $edit) -and !(Find-Element $send $button)
    }
    $summaries = 'Include local summaries only'
    Click $summaries
    $null = Wait-Until 'the summary draft omits commands and raw counters' {
        $draft = Read-AnalysisField 'Scratchpad results'
        $draft.Contains("Result 1$dot$prefix") -and $draft.Contains('stdout lines') -and
            $draft -notmatch 'cpu1 4321|13322|/proc/stat|grep|Command' -and
            !(Find-Element $send $button)
    }
    Set-Field 'Scratchpad results' '[reviewed CPU summary]'
    Click 'Edit scratchpad result 1'
    Click 'Find in scratchpad result 1'
    Set-Field 'Find in scratchpad output' '13322'
    $null = Wait-Until 'counter context skips the already edited summary' {
        $text = Read-ScratchpadPreview
        $text.Contains('13322') -and $text.Contains('stdout') -and !$text.Contains('Local interval') -and
            (Find-Element 'Add match' $button)
    }
    $null = Select-NativeComboItem 'Scratchpad excerpt' 'Line only' -Close
    Click 'Add match'
    $null = Wait-Until 'only the selected counter was added, retaining the masked summary' {
        $draft = Read-AnalysisField 'Scratchpad results'
        $draft.StartsWith('[reviewed CPU summary]') -and $draft.Contains('13322') -and
            $draft -notmatch 'Local interval|cpu1 4321|13522|/proc/stat|stdout' -and
            !(Find-Element 'Find in scratchpad output' $edit) -and !(Find-Element $send $button)
    }
    Click 'Remove scratchpad results'
    $null = Wait-Until 'removing a summary leaves the original reading available' {
        !(Find-Element 'Scratchpad results' $edit) -and (Find-Element $summaries $button)
    }
    # The single match closed search but left the original editor open.
    $reading = Read-AnalysisField 'Scratchpad result 1'
    if (!$reading.Contains($prefix) -or !$reading.Contains('cpu1 4321') -or !$reading.Contains('cpu1 4521')) {
        throw 'The local reading should include the busy core and both raw samples'
    }
    $masked = $reading.Substring($reading.IndexOf($prefix), $prefix.Length).Replace('CPU 1', 'CPU [masked]')
    Set-Field 'Scratchpad result 1' $masked
    $null = Wait-Until 'an edited source cannot recreate the earlier summary' {
        !(Find-Element $summaries $button) -and (Find-Element $include $button)
    }
    Click $include
    $null = Wait-Until 'only the edited summary is staged' {
        (Read-AnalysisField 'Scratchpad results') -ceq $masked -and !(Find-Element $send $button)
    }
    Click 'Remove scratchpad results'
    $null = Wait-Until 'the stored edit survives removing the attachment' {
        !(Find-Element 'Scratchpad results' $edit) -and (Find-Element $include $button)
    }
    Click $include
    $null = Wait-Until 'restaging keeps the question and never reconstructs the counters' {
        (Read-AnalysisField 'Scratchpad results') -ceq $masked -and
            (Read-AnalysisField 'Ask a follow-up') -ceq $question -and !(Find-Element $send $button)
    }
    Click 'Review follow-up'
    Send-Reviewed 1
    $null = Wait-Until 'the provider received the approved summary' { Find-Element 'Combined results reviewed' }
}

function Test-TriageRecheck {
    $recheck = 'Recheck in scratchpad'
    $selector = 'Triage samples'
    $null = Wait-Until 'the report stays linked after the first answer' {
        (Find-Element $recheck $button) -and (Find-Element $selector)
    }
    Set-Field 'Ask a follow-up' 'What changed in top?'
    # The fixture returned exit 127 for mpstat with both output streams empty.
    $null = Select-NativeComboItem $selector ('mpstat ' + [char]0xb7 + ' Utility missing') -Close
    Click 'Review /proc/stat alternative'
    $fallback = "grep '^cpu' /proc/stat && sleep 2 && grep '^cpu' /proc/stat"
    $null = Wait-Until 'a missing check opens its substitute for review' {
        (Read-AnalysisField 'Scratchpad command') -ceq $fallback -and
            (Find-Element 'Undo replacement' $button) -and (Find-Element 'Run on SSH' $button)
    }
    Click 'Undo replacement'
    $null = Wait-Until 'undo restores the built-in mpstat recheck' {
        (Read-AnalysisField 'Scratchpad command').EndsWith("-c 'mpstat -P ALL 1 5'") -and
            (Find-Element 'Use /proc/stat' $button)
    }
    Click 'Use /proc/stat'
    $null = Wait-Until 'the substitute can be selected again' {
        (Read-AnalysisField 'Scratchpad command') -ceq $fallback
    }
    Invoke-NativeFlyoutAction 'Add check' ('iostat ' + [char]0xb7 + ' /proc/diskstats') 'Custom command'
    $null = Wait-Until 'two independent alternatives are available for review' {
        (Find-Element 'Run 2 together' $button) -and
            (Read-AnalysisField 'Scratchpad command 2') -ceq 'cat /proc/diskstats && sleep 2 && cat /proc/diskstats'
    }
    Invoke-NativeFlyoutAction 'Add check' ('sar-dev ' + [char]0xb7 + ' /proc/net/dev') 'Custom command'
    $null = Wait-Until 'a full batch has no fourth slot and still needs approval' {
        (Find-Element 'Run 3 together' $button) -and !(Find-Element 'Add check' $button) -and
            (Read-AnalysisField 'Scratchpad command') -ceq $fallback -and
            (Read-AnalysisField 'Scratchpad command 3') -ceq 'cat /proc/net/dev && sleep 2 && cat /proc/net/dev'
    }
    Click 'Cancel'
    $null = Wait-Until 'cancelling the substitute preserves the follow-up without staging results' {
        (Find-Element 'Show source report' $button) -and !(Find-Element 'Scratchpad results' $edit) -and
            !(Find-Element $send $button) -and (Read-AnalysisField 'Ask a follow-up') -ceq 'What changed in top?'
    }
    if ([IO.File]::ReadAllText($trace)) { throw 'Reviewing the missing check ran an SSH command' }
    Click 'Show source report'
    $null = Select-NativeComboItem $selector ('top ' + [char]0xb7 + ' Output limit') -Close
    Click $recheck
    $null = Wait-Until 'the top check opens in a separate editable draft' {
        (Read-AnalysisField 'Scratchpad command').EndsWith("-c 'top -b -n 1 -w 120'") -and
            (Find-Element 'Run on SSH' $button) -and !(Find-Element $selector)
    }
    $top = Read-AnalysisField 'Scratchpad command'
    $vmstat = $top.Replace("'top -b -n 1 -w 120'", "'vmstat 1 5'")
    $pidstat = $top.Replace("'top -b -n 1 -w 120'", "'pidstat 1 5'")
    Invoke-NativeFlyoutAction 'Add check' 'Recheck vmstat 1 5' 'Custom command'
    Wait-ParallelReview @($top, $vmstat) $true
    Invoke-NativeFlyoutAction 'Add check' 'Recheck pidstat 1 5' 'Custom command'
    Wait-ParallelReview @($top, $vmstat, $pidstat) $true
    if ((Find-Element 'Undo replacement' $button) -or (Find-Element 'Add check' $button)) {
        throw 'A group of three original probes should have no replacements or fourth slot'
    }
    Click 'Remove check 3'
    Wait-ParallelReview @($top, $vmstat) $true
    Invoke-NativeFlyoutAction 'Add check' ('mpstat ' + [char]0xb7 + ' /proc/stat') 'Custom command'
    Wait-ParallelReview @($top, $vmstat, $fallback) $true
    Click 'Undo replacement'
    Wait-ParallelReview @($top, $vmstat, $top.Replace("'top -b -n 1 -w 120'", "'mpstat -P ALL 1 5'")) $true
    if ([IO.File]::ReadAllText($trace)) { throw 'Grouping editable triage checks ran a command' }
    Click 'Cancel'
    $null = Wait-Until 'cancelling preserves the question' {
        !(Find-Element 'Scratchpad command' $edit) -and (Find-Element 'Show source report' $button) -and
            (Read-AnalysisField 'Ask a follow-up') -ceq 'What changed in top?'
    }
    Click 'Show source report'
    Click $recheck
    $null = Wait-Until 'the same check is still selected' {
        (Read-AnalysisField 'Scratchpad command').EndsWith("-c 'top -b -n 1 -w 120'")
    }
    Test-SavedScratchpadCommand
    if ([IO.File]::ReadAllText($trace)) { throw 'Recheck opened a channel without approval' }
    [IO.File]::WriteAllText((Join-Path $peer 'approve-recheck'), '')
    Click 'Run on SSH'
    $null = Wait-Until 'the new reading stays local' {
        (Find-Element '1 result') -and (Find-Element 'Include excerpts' $button) -and
            !(Find-Element 'Scratchpad results' $edit) -and !(Find-Element $send $button)
    }
    $afterRun = [IO.File]::ReadAllText($trace)
    $keepOriginals = 'Keep matching originals'
    $null = Wait-Until 'the checked recheck offers its original without opening the report' {
        (Find-Element $keepOriginals $button).Current.IsEnabled -and !(Find-Element $selector)
    }
    Click 'Show source report'
    Click 'Keep report sample in scratchpad'
    $null = Wait-CheckBox 'Include scratchpad result 2' Off
    $null = Wait-CheckBox 'Include scratchpad result 1' On
    $null = Wait-Until 'the manually kept sample cannot be imported twice' {
        !(Find-Element $keepOriginals $button)
    }
    Click 'Remove scratchpad result 2'
    $null = Wait-Until 'the removed original is available with the report closed' {
        (Find-Element $keepOriginals $button).Current.IsEnabled -and !(Find-Element $selector)
    }
    Click $keepOriginals
    $null = Wait-CheckBox 'Include scratchpad result 2' Off
    $null = Wait-CheckBox 'Include scratchpad result 1' On
    if ([IO.File]::ReadAllText($trace) -cne $afterRun) { throw 'Collecting matching originals ran another command' }
    Click 'Edit scratchpad result 2'
    $null = Wait-Until 'the original report is a separate local result and cannot run as a command' {
        $text = Read-AnalysisField 'Scratchpad result 2'
        $text.StartsWith('Original report') -and $text.Contains('truncated row 1') -and
            !$text.Contains('reading from top') -and !(Find-Element 'Review scratchpad check 2 again' $button) -and
            !(Find-Element 'Scratchpad results' $edit) -and !(Find-Element $send $button)
    }
    Set-Field 'Scratchpad result 2' 'Reviewed original baseline'
    Invoke-ScratchpadPreset 'Select report pairs'
    $null = Wait-CheckBox 'Include scratchpad result 2' On
    $null = Wait-CheckBox 'Include scratchpad result 1' On
    Click 'Compare selected results'
    $null = Wait-Until 'the comparison uses the edited baseline and still flags its capture limit' {
        $text = Read-ScratchpadPreview 'scratchpad-differences'
        $text.Contains('- result 2') -and $text.Contains('+ result 1') -and
            $text.Contains('Reviewed original baseline') -and $text.Contains('Capture truncated') -and
            !$text.Contains('truncated row') -and !(Find-Element $send $button)
    }
    Click 'Swap scratchpad comparison sides'
    $null = Wait-Until 'manual swap overrides report order' {
        (Read-ScratchpadPreview 'scratchpad-differences').Contains('- result 1')
    }
    Click 'Close scratchpad comparison'
    (Wait-CheckBox 'Include scratchpad result 2' On).Toggle()
    $null = Wait-CheckBox 'Include scratchpad result 2' Off
    if ([IO.File]::ReadAllText($trace) -cne $afterRun) { throw 'Keeping an original reading ran an extra check' }
    $null = Select-NativeComboItem 'Input limit for this analysis' '512 KiB' -Close
    Click $include
    $null = Wait-Until 'the staged result contains rows past 16 KiB and preserves the question' {
        $text = Read-AnalysisField 'Scratchpad results'
        $text.Contains('reading from top') -and $text.Contains('stdout ' + [char]0xb7 + ' truncated') -and
            $text.IndexOf('[Middle of stream omitted]') -gt 16384 -and
            $text.IndexOf('end of fresh reading') -gt $text.IndexOf('[Middle of stream omitted]') -and
            !$text.Contains('omitted sample line') -and !$text.Contains('truncated row') -and !$text.Contains('Reviewed original baseline') -and
            (Read-AnalysisField 'Ask a follow-up') -ceq 'What changed in top?' -and !(Find-Element $send $button)
    }
}

function Test-ParallelChecks {
    Set-Field 'Ask a follow-up' 'Compare all three samples'
    if ($env:W11TERM_DATA_DIR -ne (Join-Path $State 'data')) { throw 'Expected isolated saved commands' }
    $library = Join-Path $env:W11TERM_DATA_DIR 'saved-commands.json'
    $contents = '[{"name":"Disk","text":"df -h"},{"name":"Load","text":"uptime"},{"name":"Memory","text":"free -m"}]'
    [IO.File]::WriteAllText($library, $contents)
    Click 'New SSH scratchpad check'
    Click 'Choose saved command for check 1'
    $null = Wait-Until 'blank library review requires at least one saved check' {
        $review = Find-Element 'Review saved checks' $button
        $review -and !$review.Current.IsEnabled -and !(Find-Element 'Run on SSH' $button)
    }
    foreach ($name in @('Memory', 'Load', 'Disk')) {
        Set-Field 'Search saved checks' $name
        (Wait-CheckBox "Choose saved check $name" Off).Toggle()
        $null = Wait-CheckBox "Choose saved check $name" On
    }
    Click 'Review saved checks'
    Wait-ParallelReview @('free -m', 'uptime', 'df -h') $true
    Click 'Cancel'
    $null = Wait-Until 'cancel reviewed saved checks without running or clearing the follow-up' {
        !(Find-Element 'Scratchpad command' $edit) -and (Read-AnalysisField 'Ask a follow-up') -ceq 'Compare all three samples'
    }
    if ([IO.File]::ReadAllText($trace)) { throw 'Reviewing saved checks ran an SSH command' }
    Click 'Choose checks from reply'
    $firstCheck = 'Choose check 1 ' + [char]0xb7 + ' uptime'
    $secondCheck = 'Choose check 2 ' + [char]0xb7 + ' df -h'
    $null = Wait-CheckBox $firstCheck Off
    (Wait-CheckBox $secondCheck Off).Toggle()
    $null = Wait-CheckBox $secondCheck On
    Click 'Cancel'
    $null = Wait-Until 'cancelling the suggestion list preserves the follow-up' {
        !(Find-Element 'Review commands' $button) -and !(Find-Element 'Scratchpad command' $edit) -and
            (Read-AnalysisField 'Ask a follow-up') -ceq 'Compare all three samples'
    }
    Click 'New SSH scratchpad check'
    Set-Field 'Scratchpad command' 'never-run'
    Click 'Add check'
    Wait-ParallelReview @('never-run', '') $false
    Invoke-SuggestedCheck 0
    Wait-ParallelReview @('never-run', 'uptime') $true
    Click 'Remove check 2'
    $null = Wait-Until 'removing the suggested check leaves the original review' {
        (Find-Element 'Run on SSH' $button) -and !(Find-Element 'Scratchpad command 2' $edit) -and
            (Read-AnalysisField 'Scratchpad command') -ceq 'never-run'
    }
    Invoke-SuggestedCheck 1
    Wait-ParallelReview @('never-run', 'df -h') $true
    Click 'Cancel'
    $null = Wait-Until 'cancelling discards both commands and preserves the question' {
        !(Find-Element 'Scratchpad command' $edit) -and !(Find-Element 'Scratchpad command 2' $edit) -and
            (Read-AnalysisField 'Ask a follow-up') -ceq 'Compare all three samples'
    }

    $checks = @('vmstat 1 3', 'mpstat -P ALL 1 3', 'pidstat -u 1 3')
    Click 'Choose checks from reply'
    $null = Wait-Until 'choosing suggestions has no run action and requires a selection' {
        $review = Find-Element 'Review commands' $button
        $review -and !$review.Current.IsEnabled -and !(Find-Element 'Run on SSH' $button)
    }
    (Wait-CheckBox $secondCheck Off).Toggle()
    $null = Wait-CheckBox $secondCheck On
    (Wait-CheckBox $firstCheck Off).Toggle()
    $null = Wait-CheckBox $firstCheck On
    Click 'Review commands'
    Wait-ParallelReview @('uptime', 'df -h') $true
    Set-Field 'Scratchpad command' $checks[0]
    Wait-ParallelReview @($checks[0], 'df -h') $true
    Set-Field 'Scratchpad command 2' $checks[1]
    $null = Wait-Until 'a missing tool offers a local per-CPU alternative' {
        (Find-Element 'Use /proc/stat' $button) -and
            ((Get-NativeTextLabels) -like 'Triage could not find mpstat.*')
    }
    Click 'Use /proc/stat'
    $fallback = "grep '^cpu' /proc/stat && sleep 2 && grep '^cpu' /proc/stat"
    Wait-ParallelReview @($checks[0], $fallback) $true
    if ([IO.File]::ReadAllText($trace)) { throw 'Choosing an alternative launched an SSH command' }
    Click 'Undo replacement'
    Wait-ParallelReview @($checks[0], $checks[1]) $true
    Click 'Add check'
    Wait-ParallelReview @($checks[0], $checks[1], '') $false
    Set-Field 'Scratchpad command 3' $checks[2]
    Wait-ParallelReview $checks $true
    Set-Field 'Scratchpad command 2' '   '
    Wait-ParallelReview @($checks[0], '   ', $checks[2]) $false
    Set-Field 'Scratchpad command 2' $checks[1]
    Wait-ParallelReview $checks $true
    if ([IO.File]::ReadAllText($trace)) { throw 'A check reached SSH before group approval' }
    [IO.File]::WriteAllText((Join-Path $peer 'parallel-run'), '')
    Click 'Run 3 together'
    $null = Wait-Until 'three concurrent SSH exec requests on distinct channels' {
        [IO.File]::Exists((Join-Path $peer 'scratchpad-overlap'))
    }
    $null = Wait-Until 'three local results await explicit attachment' {
        (Find-Element '3 results') -and (Find-Element $include $button) -and
            !(Find-Element 'Scratchpad results' $edit) -and !(Find-Element $send $button)
    }
    # Reopen the original commands in review order, then skip the middle
    # result to make sure a subset uses the checked rows rather than a prefix.
    $beforeReview = [IO.File]::ReadAllText($trace)
    Click 'Review selected checks again'
    Wait-ParallelReview $checks $true
    Set-Field 'Scratchpad command' 'never-run'
    Wait-ParallelReview @('never-run', $checks[1], $checks[2]) $true
    Click 'Cancel'
    $null = Wait-Until 'cancelling a three-check repeat returns to the original results' {
        !(Find-Element 'Scratchpad command' $edit) -and (Find-Element '3 results') -and
            (Find-Element 'Review selected checks again' $button)
    }
    (Wait-CheckBox 'Include scratchpad result 2' On).Toggle()
    $null = Wait-CheckBox 'Include scratchpad result 2' Off
    Click 'Review selected checks again'
    Wait-ParallelReview @($checks[0], $checks[2]) $true
    Click 'Cancel'
    $null = Wait-Until 'cancelling a two-check repeat preserves the question without attaching or sending' {
        !(Find-Element 'Scratchpad command' $edit) -and (Find-Element '3 results') -and
            !(Find-Element 'Scratchpad results' $edit) -and !(Find-Element $send $button) -and
            (Read-AnalysisField 'Ask a follow-up') -ceq 'Compare all three samples'
    }
    if ([IO.File]::ReadAllText($trace) -cne $beforeReview) { throw 'Reviewing a group executed a command' }
    (Wait-CheckBox 'Include scratchpad result 2' Off).Toggle()
    $null = Wait-CheckBox 'Include scratchpad result 2' On
    # The peer sends the last result first. Check each row, including its
    # own output, exit status and stderr, before explicitly staging them.
    $readings = @('memory-reading', 'core-reading', 'process-reading')
    foreach ($n in 1..3) {
        $null = Wait-CheckBox "Include scratchpad result $n" On
        Click "Edit scratchpad result $n"
        $status = if ($n -eq 2) { 'exit 7' } else { 'exit 0' }
        $text = Wait-Until "result $n contains its reviewed command, status and output" {
            $row = Read-AnalysisField "Scratchpad result $n"
            if ($row.Contains($checks[$n - 1]) -and $row.Contains($status) -and $row.Contains('shared-row') -and
                $row.Contains($readings[$n - 1]) -and $row.Contains('core-warning') -eq ($n -eq 2)) { $row }
        }
        foreach ($i in 1..3) {
            if ($text.Contains($readings[$i - 1]) -ne ($i -eq $n)) { throw "Wrong stdout for result $n" }
        }
    }
    Click $include
    $null = Wait-Until 'the group is staged once in review order without sending' {
        $text = Read-AnalysisField 'Scratchpad results'
        $text -like '*memory-reading*core-reading*core-warning*process-reading*' -and
            [regex]::Matches($text, '(memory|core|process)-reading').Count -eq 3 -and
            (Read-AnalysisField 'Ask a follow-up') -ceq 'Compare all three samples' -and !(Find-Element $send $button)
    }

    $masked = '[masked baseline]'
    Set-Field 'Scratchpad results' $masked
    Click 'Review follow-up'
    $null = Wait-Until 'an edited baseline can be reviewed and the selected checks repeated' {
        (Read-AnalysisField 'Scratchpad results') -ceq $masked -and (Find-Element $send $button) -and
            (Find-Element 'Review selected checks again' $button) -and !(Find-Element $include $button)
    }
    Click 'Review selected checks again'
    Wait-ParallelReview $checks $true
    $null = Wait-Until 'reviewing a repeat invalidates the old send approval and keeps the draft' {
        !(Find-Element $send $button) -and (Read-AnalysisField 'Scratchpad results') -ceq $masked
    }
    if ([IO.File]::ReadAllText($trace) -cne $beforeReview) { throw 'The repeat ran without separate approval' }
    [IO.File]::WriteAllText((Join-Path $peer 'parallel-repeat'), '')
    Click 'Run 3 together'
    $compare = 'Compare selected results'
    $append = 'Add selected scratchpad results'
    $null = Wait-Until 'all three repeated readings stay local until explicitly appended' {
        [IO.File]::Exists((Join-Path $peer 'scratchpad-repeat-overlap')) -and
            (Find-Element '6 results') -and (Find-Element $append $button) -and
            (Read-AnalysisField 'Scratchpad results') -ceq $masked -and
            (Read-AnalysisField 'Ask a follow-up') -ceq 'Compare all three samples' -and
            !(Find-Element $compare $button) -and !(Find-Element $send $button)
    }
    Click $append
    $null = Wait-Until 'only the repeated readings are added after the masked baseline' {
        $text = Read-AnalysisField 'Scratchpad results'
        $text.StartsWith($masked) -and $text -like '*memory-reading-after*core-reading-after*process-reading-after*' -and
            [regex]::Matches($text, '(memory|core|process)-reading').Count -eq 3 -and
            !(Find-Element $append $button) -and !(Find-Element $send $button)
    }
    Click 'Remove scratchpad results'
    $null = Wait-Until 'removing the edited attachment makes all six results available for comparison' {
        !(Find-Element 'Scratchpad results' $edit) -and (Find-Element $compare $button)
    }
    foreach ($n in 1..6) { $null = Wait-CheckBox "Include scratchpad result $n" On }
    $beforePairs = [IO.File]::ReadAllText($trace)
    Invoke-ScratchpadPreset 'Clear selection'
    foreach ($n in 1..6) { $null = Wait-CheckBox "Include scratchpad result $n" Off }
    Invoke-ScratchpadPreset 'Select latest per check'
    foreach ($n in 1..3) { $null = Wait-CheckBox "Include scratchpad result $n" Off }
    foreach ($n in 4..6) { $null = Wait-CheckBox "Include scratchpad result $n" On }
    Click $include
    $null = Wait-Until 'only the latest readings are attached' {
        (Read-AnalysisField 'Scratchpad results') -like '*memory-reading-after*core-reading-after*process-reading-after*'
    }
    Set-Field 'Scratchpad results' '[masked recent samples]'
    foreach ($n in 1,3) {
        (Wait-CheckBox "Include scratchpad result $n" Off).Toggle()
        $null = Wait-CheckBox "Include scratchpad result $n" On
    }
    Click $append
    $null = Wait-Until 'append keeps masking and adds only the two newly checked readings in order' {
        $text = Read-AnalysisField 'Scratchpad results'
        $text.StartsWith('[masked recent samples]') -and $text -like '*memory-reading-before*process-reading-before*' -and
            $text -notmatch 'core-reading|reading-after' -and !(Find-Element $append $button) -and
            (Read-AnalysisField 'Ask a follow-up') -ceq 'Compare all three samples' -and !(Find-Element $send $button)
    }
    Click 'Remove scratchpad results'
    $null = Wait-Until 'batch append leaves the local selection available for comparison' {
        !(Find-Element 'Scratchpad results' $edit) -and (Find-Element $include $button)
    }
    Invoke-ScratchpadPreset 'Select latest pairs'
    foreach ($n in 1..6) { $null = Wait-CheckBox "Include scratchpad result $n" On }
    if ([IO.File]::ReadAllText($trace) -cne $beforePairs -or (Find-Element 'Scratchpad results' $edit) -or
        (Find-Element $send $button)) { throw 'Selecting latest pairs must only change the local selection' }
    Click $compare
    $dot = [char]0xb7
    $diff = Wait-Until 'each check is compared to its own repeat, excluding unchanged stdout and stderr' {
        $text = Read-ScratchpadPreview 'scratchpad-differences'
        if ($text -match 'shared-row|core-warning' -or !(Find-Element 'Attach differences' $button)) { return }
        $pairs = $text -split '- result '
        if ($pairs.Count -ne 4) { return }
        foreach ($n in 1..3) {
            $label = $readings[$n - 1]
            if (!$pairs[$n].StartsWith("$n $dot + result $($n + 3)") -or
                $pairs[$n] -notmatch "(?m)^- \d+: $label-before$" -or
                $pairs[$n] -notmatch "(?m)^\+ \d+: $label-after$") { return }
        }
        $text
    }
    Set-Field 'Filter scratchpad comparison' 'MEMORY-reading'
    $null = Wait-Until 'pending filter cannot stage an older comparison' {
        !(Find-Element 'Attach differences' $button) -and !(Read-ScratchpadPreview 'scratchpad-differences')
    }
    Click 'Apply comparison filter'
    $null = Wait-Until 'only the matching measurements remain in the paired diff' {
        $text = Read-ScratchpadPreview 'scratchpad-differences'
        $text.Contains('Matching lines only') -and $text.Contains('memory-reading-before') -and
            $text.Contains('memory-reading-after') -and $text -cnotmatch 'MEMORY-reading|core-reading|process-reading' -and
            (Find-Element 'Attach differences' $button)
    }
    Click 'Swap scratchpad comparison sides'
    $null = Wait-Until 'swapping sides keeps the active filter' {
        $text = Read-ScratchpadPreview 'scratchpad-differences'
        $text.Contains("- result 4 $dot + result 1") -and $text -match '(?m)^- \d+: memory-reading-after$' -and
            $text -match '(?m)^\+ \d+: memory-reading-before$' -and $text -notmatch 'core-reading|process-reading'
    }
    Click 'Swap scratchpad comparison sides'
    $null = Wait-Until 'original filtered order is back' {
        (Read-ScratchpadPreview 'scratchpad-differences').Contains("- result 1 $dot + result 4")
    }
    Click 'Clear comparison filter'
    $null = Wait-Until 'clearing the filter restores every original change' {
        (Read-ScratchpadPreview 'scratchpad-differences') -ceq $diff
    }
    (Wait-CheckBox 'Include scratchpad result 5' On).Toggle()
    $null = Wait-CheckBox 'Include scratchpad result 5' Off
    $null = Wait-Until 'an incomplete pair retires both the preview and its attachment action' {
        !(Read-ScratchpadPreview 'scratchpad-differences') -and !(Find-Element 'Attach differences' $button) -and
            !(Find-Element $compare $button) -and !(Find-Element 'Scratchpad results' $edit)
    }
    (Wait-CheckBox 'Include scratchpad result 5' Off).Toggle()
    $null = Wait-CheckBox 'Include scratchpad result 5' On
    Click $compare
    $null = Wait-Until 'reselecting the missing reading restores the same three pairs on request' {
        (Read-ScratchpadPreview 'scratchpad-differences') -ceq $diff -and !(Find-Element 'Scratchpad results' $edit)
    }
    (Wait-CheckBox 'Compare results 2 and 5' On).Toggle()
    $null = Wait-CheckBox 'Compare results 2 and 5' Off
    $diff = Wait-Until 'only the memory and process pairs remain in the exact preview' {
        $text = Read-ScratchpadPreview 'scratchpad-differences'
        if ($text -notmatch 'core-reading|result [25]' -and $text.Contains("1 $dot + result 4") -and
            $text.Contains("3 $dot + result 6") -and $text.Contains('memory-reading-before') -and
            $text.Contains('process-reading-after') -and (Find-Element 'Attach differences' $button)) { $text }
    }
    foreach ($n in 1..6) { $null = Wait-CheckBox "Include scratchpad result $n" On }
    Click 'Attach differences'
    $null = Wait-Until 'only the reviewed paired differences are staged with the original question' {
        ((Read-AnalysisField 'Scratchpad results') -replace '\r\n?', "`n") -ceq $diff -and
            (Read-AnalysisField 'Ask a follow-up') -ceq 'Compare all three samples' -and !(Find-Element $send $button)
    }
    Invoke-ScratchpadPreset 'Select latest per check'
    # A selection change replaces the cleanup flyout. Wait until the selected
    # rows have committed before opening the next menu.
    foreach ($n in 1..3) { $null = Wait-CheckBox "Include scratchpad result $n" Off }
    foreach ($n in 4..6) { $null = Wait-CheckBox "Include scratchpad result $n" On }
    $remove = 'Remove selected results' + [char]0x2026
    Invoke-ScratchpadPreset $remove -Cleanup
    $null = Wait-Until 'three selected results await confirmation' {
        $prompt = (Get-NativeTextLabels) -like 'Remove *will remain*'
        $script:diagnostic = "Cleanup prompt=$prompt"
        ($prompt -like 'Remove 3 selected results? 3 will remain.*') -and (Find-Element 'Confirm scratchpad cleanup' $button)
    }
    Click 'Cancel scratchpad cleanup'
    $null = Wait-Until 'cancel keeps all six readings' {
        (Find-Element '6 results') -and !(Find-Element 'Confirm scratchpad cleanup' $button)
    }
    Invoke-ScratchpadPreset $remove -Cleanup
    Click 'Confirm scratchpad cleanup'
    $null = Wait-Until 'cleanup keeps the three earlier readings and the staged comparison' {
        (Find-Element '3 results') -and !(Find-Element 'Include scratchpad result 4') -and
            ((Read-AnalysisField 'Scratchpad results') -replace '\r\n?', "`n") -ceq $diff -and
            (Read-AnalysisField 'Ask a follow-up') -ceq 'Compare all three samples' -and !(Find-Element $send $button)
    }
    foreach ($n in 1..3) { $null = Wait-CheckBox "Include scratchpad result $n" Off }
    Click 'Edit scratchpad result 1'
    $kept = Read-AnalysisField 'Scratchpad result 1'
    if (!$kept.Contains('memory-reading-before') -or $kept.Contains('memory-reading-after') -or
        [IO.File]::ReadAllText($trace) -cne $beforePairs) {
        throw 'Removing selected results discarded the baseline or ran an SSH command'
    }
}

function Read-ScratchpadPreview([string]$AutomationId = 'scratchpad-match-preview') {
    try {
        $root = [System.Windows.Automation.AutomationElement]::FromHandle($window)
        $id = [System.Windows.Automation.PropertyCondition]::new(
            [System.Windows.Automation.AutomationElement]::AutomationIdProperty, $AutomationId)
        $item = $root.FindFirst([System.Windows.Automation.TreeScope]::Descendants, $id)
        if ($item) { return ($item.Current.Name -replace '\r\n?', "`n").TrimEnd() }
    } catch {
        if (!(Test-RetiredNativeProvider $_)) { throw }
    }
    return ''
}

function Test-StandaloneScratchpad {
    $action = 'Open SSH scratchpad' + [char]0x2026
    $folder = 'Use source shell folder'
    $guard = "cd '/srv/Operator'\''s folder' || exit 1"
    if (!$missingProvider) { Wait-Text $ssh 'foreign-osc-ready' }
    Run-Palette $action
    $null = Wait-Until 'a blank check review without a terminal capture or API key' {
        (Find-Element 'SSH scratchpad' ([System.Windows.Automation.ControlType]::TabItem)) -and
        (Find-Element 'Scratchpad command' $edit) -and
            (Find-Element ('Check sets' + [char]0x2026) $button) -and
            !(Find-Element 'OpenRouter request preview' $edit) -and !(Find-Element $send $button)
    }
    Set-Field 'Scratchpad command' 'uptime -p'
    $null = Control @('focus-pane','--pane',"$ssh")
    $null = Wait-Until 'the SSH pane has focus' { !(Find-Element 'Scratchpad command' $edit) }
    Run-Palette $action
    $null = Wait-Until 'returning to a review keeps the unsent command' {
        (Read-AnalysisField 'Scratchpad command') -ceq 'uptime -p'
    }
    if (Find-Element $folder $button) { throw 'A foreign or missing directory enabled the folder action' }
    Click 'Cancel'
    $null = Control @('focus-pane','--pane',"$ssh")
    Wait-Focus $ssh
    if (!$missingProvider) {
        [IO.File]::Delete((Join-Path $peer 'hold-shell-output'))
        Wait-Text $ssh 'source-folder-ready'
    }
    $sets = Join-Path $env:W11TERM_DATA_DIR 'saved-check-sets.json'
    $null = [IO.Directory]::CreateDirectory($env:W11TERM_DATA_DIR)
    [IO.File]::WriteAllText($sets, '[{"name":"Service pair","commands":["systemctl status {{unit}}","journalctl -u {{unit}}"]},{"name":"Boot duration","commands":["uptime -p"]}]')
    $prefix = 'Review SSH check set ' + [char]0xb7 + ' '
    $field = Open-Palette 'Service pair'
    $field.GetCurrentPattern($value).SetValue('^service\ pair$')
    Invoke-PaletteResult ($prefix + 'Service pair    2 checks') -Enter
    Wait-ParallelReview @('systemctl status {{unit}}', 'journalctl -u {{unit}}') $true
    Click 'Fill check placeholders'
    Set-Field 'Value for unit' 'api'
    $null = Wait-Until 'both commands use the filled value' { Find-Element "systemctl status api`njournalctl -u api" }
    Click 'Apply to checks'
    Wait-ParallelReview @('systemctl status api', 'journalctl -u api') $true
    Click 'Cancel'
    Click 'Back to SSH pane'
    Wait-Focus $ssh
    $field = Open-Palette 'Boot duration'
    $field.GetCurrentPattern($value).SetValue('btdrtn')
    Invoke-PaletteResult ($prefix + 'Boot duration    1 check')
    $null = Wait-Until 'only the saved uptime check awaits approval' {
        (Read-AnalysisField 'Scratchpad command') -ceq 'uptime -p' -and
            !(Find-Element 'Scratchpad command 2' $edit) -and (Find-Element 'Run on SSH' $button)
    }
    if (!$missingProvider) {
        foreach ($attempt in 1..2) {
            Click $folder
            $null = Wait-Until 'the review quotes the SSH folder once and guards the original check' {
                $check = (Read-AnalysisField 'Scratchpad command') -replace '\r\n?', [char]10
                $check -ceq ($guard + [char]10 + 'uptime -p') -and
                    !(Find-Element $folder $button).Current.IsEnabled -and
                    (Find-Element 'Undo replacement' $button) -and (Find-Element 'Run on SSH' $button).Current.IsEnabled
            }
            if ($attempt -eq 1) {
                Click 'Undo replacement'
                $null = Wait-Until 'undo restores just the original saved check' {
                    (Read-AnalysisField 'Scratchpad command') -ceq 'uptime -p' -and
                        (Find-Element $folder $button).Current.IsEnabled
                }
            }
        }
    }
    if ([IO.File]::ReadAllText((Join-Path $peer 'keyboard-input.bin'))) { throw 'The review typed into the terminal' }
    if ([IO.File]::ReadAllText($trace)) { throw 'An SSH command ran before approval' }
    [IO.File]::WriteAllText((Join-Path $peer 'first-run'), '')
    Click 'Run on SSH'
    $null = Wait-Until 'local check before provider setup' {
        $review = Find-Element 'Review OpenRouter request' $button
        $local = if ($missingProvider) {
            !$review -and !(Find-Element 'Use OpenRouter' $button) -and !(Find-Element 'Model settings' $button)
        } else {
            $review -and !$review.Current.IsEnabled
        }
        $local -and (Find-Element $include $button) -and !(Find-Element 'Scratchpad results' $edit)
    }
    Click $include
    if ($missingProvider) {
        foreach ($attempt in 1..2) {
            $null = Wait-Until 'choose a provider before exposing a review' {
                (Find-Element 'Choose provider' ([System.Windows.Automation.ControlType]::TabItem)) -and
                    (Find-Element 'Use OpenRouter' $button) -and !(Find-Element $send $button) -and
                    !(Find-Element 'OpenRouter request preview' $edit)
            }
            if ($attempt -eq 1) {
                Click 'Back to SSH scratchpad'
                $null = Wait-Until 'back retains the result for another review' {
                    (Find-Element 'SSH scratchpad' ([System.Windows.Automation.ControlType]::TabItem)) -and
                        (Find-Element $include $button) -and !(Find-Element 'Use OpenRouter' $button)
                }
                Click $include
            }
        }
        Click 'Use OpenRouter'
    }
    $null = Wait-Until 'the tab identifies the destination after staging results' {
        Find-Element 'OpenRouter assistance' ([System.Windows.Automation.ControlType]::TabItem)
    }
    $copy = Wait-Until 'only the explicitly included result is editable' {
        $text = Read-AnalysisField 'Scratchpad results'
        if ($text.Contains('uptime-result') -and !(Find-Element 'Edit terminal text' $button)) { $text }
    }
    if (!$missingProvider) {
        if (!$copy.Contains($guard)) { throw 'The reviewed command was missing from the editable result' }
        $copy = $copy.Replace($guard, '[folder omitted]')
    }
    Set-Field 'Scratchpad results' ($copy.Replace('uptime-result', '[masked reading]'))
    Set-Field 'Question or context (optional)' 'Compare the two readings'
    if (!$missingProvider) { Click 'Model settings' }
    Set-MaskedKey 'OpenRouter API key' 'router-only-key'
    Click 'Save OpenRouter key'
    $null = Wait-Until 'fixture key ready' { Find-Element 'OpenRouter API key saved' }
    Set-Field 'OpenRouter model ID' 'fixture/model'
    Click 'Review OpenRouter request'
    Send-Reviewed 0
    $null = Wait-Until 'scratchpad conversation accepts follow-ups' {
        (Find-Element 'Ask a follow-up' $edit) -and (Find-Element 'Copy response' $button)
    }
}

function Test-InitialScratchpad {
    $question = 'Question or context (optional)'
    Set-Field $question 'Compare the two readings'
    Click 'New SSH scratchpad check'
    $null = Wait-Until 'blank scratchpad draft' { Find-Element 'Scratchpad command' $edit }
    Click 'Cancel'
    $null = Wait-Until 'report or its link returns after cancelling' {
        (Find-Element 'Triage samples') -or (Find-Element 'Show source report' $button)
    }
    if (!(Find-Element 'Triage samples')) { Click 'Show source report' }
    $null = Select-NativeComboItem 'Triage samples' ('top ' + [char]0xb7 + ' Output limit') -Close
    if (Find-Element 'Attach triage sample to follow-up' $button) {
        throw 'A new analysis cannot attach a follow-up sample yet'
    }
    Click 'Recheck in scratchpad'
    $null = Wait-Until 'the clipped check is editable before provider setup' {
        (Read-AnalysisField 'Scratchpad command').EndsWith("-c 'top -b -n 1 -w 120'") -and
            !(Find-Element 'Triage samples') -and !(Find-Element $send $button)
    }
    Set-Field 'Scratchpad command' 'uptime -p'
    if ([IO.File]::ReadAllText($trace)) { throw 'The draft executed without approval' }
    [IO.File]::WriteAllText((Join-Path $peer 'first-run'), '')
    Click 'Run on SSH'
    $null = Wait-Until 'the check is local before provider setup' {
        (Find-Element $include $button) -and !(Find-Element 'Scratchpad results' $edit) -and
            !(Find-Element 'Copy response' $button) -and !(Find-Element $send $button)
    }
    $null = Wait-Until 'the reading shows local collection time and duration' {
        (Get-NativeTextLabels) -match '^Collected \d{4}-\d\d-\d\d \d\d:\d\d:\d\d [+-]\d\d:\d\d .*Elapsed '
    }
    Click 'Edit scratchpad result 1'
    if ((Read-AnalysisField 'Scratchpad result 1').Contains('Collected ')) {
        throw 'A local collection timestamp was copied into the evidence'
    }
    Click 'Find in scratchpad result 1'
    Set-Field 'Find in scratchpad output' 'uptime'
    $null = Wait-Until 'the new search starts on the command' { Find-Element 'Match 1 of 2' }
    Press-Key 0x72
    $null = Wait-Until 'F3 moves to stdout before a model reply exists' { Find-Element 'Match 2 of 2' }
    $null = Select-NativeComboItem 'Scratchpad excerpt' 'Line only' -Close
    $null = Wait-Until 'line only hides the surrounding output without changing matches' {
        $preview = Read-ScratchpadPreview
        $preview.Contains('uptime-result') -and $preview.Contains('[Earlier text omitted]') -and
            $preview -notmatch 'stdout|uptime -p' -and (Find-Element 'Match 2 of 2')
    }
    Click 'Attach match'
    $null = Wait-Until 'the output line is attached in isolation' {
        (Read-AnalysisField 'Scratchpad results').Contains('uptime-result')
    }
    Set-Field 'Scratchpad results' '[masked output]'
    $null = Select-NativeComboItem 'Scratchpad excerpt' 'Matching lines' -Close
    $remaining = Wait-Until 'matching lines omits the masked output and still offers the command' {
        $text = Read-ScratchpadPreview
        if ($text -like '*Matching lines*uptime -p*' -and $text -notmatch 'uptime-result|stdout' -and
            (Find-Element 'Add lines' $button)) { $text }
    }
    Click 'Add lines'
    $null = Wait-Until 'adding the remaining match cannot restore masked output' {
        ((Read-AnalysisField 'Scratchpad results') -replace '\r\n?', "`n") -ceq ("[masked output]`n`n" + $remaining) -and
            !(Find-Element 'Add lines' $button) -and !(Find-Element $send $button)
    }
    Click 'Remove scratchpad results'
    $lines = Wait-Until 'the matching lines preview contains both hits without adjacent output' {
        $text = Read-ScratchpadPreview
        if ($text -like '*Matching lines*uptime -p*uptime-result*' -and $text -notmatch 'stdout' -and
            (Find-Element 'Attach lines' $button)) { $text }
    }
    Click 'Attach lines'
    $null = Wait-Until 'the exact numbered lines are attached without sending' {
        ((Read-AnalysisField 'Scratchpad results') -replace '\r\n?', "`n") -ceq $lines -and !(Find-Element $send $button)
    }
    Click 'Remove scratchpad results'
    $null = Wait-Until 'removing matching lines leaves the search open' {
        !(Find-Element 'Scratchpad results' $edit) -and (Find-Element 'Attach lines' $button)
    }
    $null = Select-NativeComboItem 'Scratchpad excerpt' 'With context' -Close
    $null = Wait-Until 'restoring context includes the output heading' {
        (Read-ScratchpadPreview).Contains('stdout')
    }
    $field = Find-Element 'Find in scratchpad output' $edit
    $field.SetFocus()
    $null = Wait-Until 'only the scratchpad search field has focus' {
        (Find-Element 'Find in scratchpad output' $edit).Current.HasKeyboardFocus
    }
    Press-Key 0x0D
    $null = Wait-Until 'Enter wraps to the first match without attaching' {
        (Find-Element 'Match 1 of 2') -and !(Find-Element 'Scratchpad results' $edit)
    }
    Press-Key 0x1B
    $null = Wait-Until 'Escape returns to the same edited reading' {
        !(Find-Element 'Find in scratchpad output' $edit) -and
            (Read-AnalysisField 'Scratchpad result 1').Contains('uptime-result')
    }
    Click $include
    $copy = Wait-Until 'an editable result is attached to the first question' {
        $text = Read-AnalysisField 'Scratchpad results'
        if ($text.Contains('uptime-result') -and $text.Contains('uptime -p') -and
            (Find-Element 'Edit triage report' $button)) { $text }
    }
    $masked = $copy.Replace('uptime-result', '[masked reading]')
    Set-Field 'Scratchpad results' $masked
    Click 'Edit triage report'
    $null = Wait-Until 'the initial report can still be edited independently' {
        (Read-AnalysisField 'OpenRouter request preview').Contains('vmstat stdout excerpt')
    }
    Set-Field 'OpenRouter request preview' 'Reviewed report excerpt'
    Click 'Edit excerpt'
    $null = Wait-Until 'the question and masked reading survive the report edit' {
        (Read-AnalysisField 'Scratchpad results') -ceq $masked -and
            (Read-AnalysisField $question) -ceq 'Compare the two readings'
    }
    Set-MaskedKey 'OpenRouter API key' 'router-only-key'
    Click 'Save OpenRouter key'
    $null = Wait-Until 'router key saved after collection' { Find-Element 'OpenRouter API key saved' }
    Set-Field 'OpenRouter model ID' 'fixture/model'
    Click 'Review OpenRouter request'
    $null = Wait-Until 'the review displays both edited inputs before the first send' {
        $labels = (Get-NativeTextLabels) -join ' '
        $labels.Contains('Reviewed report excerpt') -and $labels.Contains('[masked reading]') -and
            $labels.Contains('Compare the two readings') -and (Find-Element $send $button)
    }
    Send-Reviewed 0
    $null = Wait-Until 'completed first reply and no staged evidence' {
        (Find-Element 'Ask a follow-up' $edit) -and (Find-Element 'Copy response' $button) -and
            !(Find-Element 'Scratchpad results' $edit)
    }
    $null = Wait-CheckBox 'Include scratchpad result 1' Off
}

function Send-Reviewed([int]$Index) {
    $null = Wait-Until 'explicit model approval is available' { Find-Element $send $button }
    [IO.File]::WriteAllText((Join-Path $State "approved-$Index"), '')
    Click $send
}

function Wait-CheckProgress([switch]$WithWarning, [switch]$Partial) {
    $out = if ($Partial) { 'mpstat-private' } else { 'vmstat-private' }
    $err = if ($Partial) { 'partial-private' } else { 'warning-private' }
    $null = Wait-Until 'live check shows escaped output, byte counts and a running clock' {
        try {
            $labels = (Get-NativeTextLabels) -join ' '
            if (!$labels.Contains('stdout 18 B') -or !$labels.Contains($out + '\u{1b}[0m') -or
                !$labels.Contains(' / 180 s') -or !(Find-Element 'Stop collecting' $button) -or
                (!$Partial -and (Find-Element $include $button)) -or (Find-Element $send $button)) { return $false }
            if ($WithWarning) {
                return $labels.Contains('stderr 19 B') -and $labels.Contains($err + '\u{202e}x') -and
                    $labels -match '\b[1-9][0-9]* s / 180 s\b' -and !$labels.Contains([char]0x202e) -and
                    !$labels.Contains([char]0x1b)
            }
            !$labels.Contains($err)
        } catch {
            if (!(Test-RetiredNativeProvider $_)) { throw }
        }
    }
}

function Visit-ScratchpadActivity([switch]$Ready) {
    $null = Control @('focus-pane','--pane',"$ssh")
    Wait-Focus $ssh
    $dot = [char]0xb7
    $tabName = if ($Ready) { 'OpenRouter assistance' } else { "Running check $dot OpenRouter assistance" }
    $null = Wait-Until 'only a running SSH check has a background tab indicator after returning' {
        Find-Element $tabName ([System.Windows.Automation.ControlType]::TabItem)
    }
    Run-Palette 'Diagnostics overview'
    $action = 'Open SSH scratchpad activity'
    $null = Wait-Until 'the overview identifies the original SSH pane and check state' {
        if (!(Find-Element $action $button) -or !(Find-Element "SSH pane $ssh")) { return }
        $labels = Get-NativeTextLabels
        if ($labels -match 'vmstat-private|warning-private|uptime-result|uptime -p') {
            throw 'The overview exposed a command or captured output'
        }
        if ($Ready) { return $labels -ceq "Result ready $dot exit 0" }
        $labels -match "^Running $dot [0-9]+ s$"
    }
    Click $action
    $null = Wait-Until 'return to the same analysis without attaching the check' {
        if ((Find-Element 'Diagnostics overview panel') -or (Find-Element 'Scratchpad results' $edit)) { return }
        if ($Ready) { return (Find-Element 'View result' $button) -and (Find-Element '1 result') }
        (Find-Element 'Stop collecting' $button) -and ((Get-NativeTextLabels) -like '*vmstat-private*')
    }
}

function Start-Sample([switch]$Partial) {
    $gate = if ($Partial) { 'partial-run' } else { 'sample-run' }
    $command = if ($Partial) { 'mpstat 1 5' } else { 'vmstat 1 5' }
    if ($Partial) {
        Click 'New SSH scratchpad check'
        $null = Wait-Until 'a custom check starts blank with execution disabled' {
            $run = Find-Element 'Run on SSH' $button
            $run -and !$run.Current.IsEnabled -and (Find-Element 'Scratchpad command' $edit) -and
                (Read-AnalysisField 'Scratchpad command') -ceq ''
        }
    } else {
        Open-RunReview 0 'uptime'
    }
    Set-Field 'Scratchpad command' $command
    if (!$Partial -and [IO.File]::ReadAllText($trace)) { throw 'An unapproved command reached SSH' }
    [IO.File]::WriteAllText((Join-Path $peer $gate), '')
    Click 'Run on SSH'
    Wait-CheckProgress -Partial:$Partial
    [IO.File]::WriteAllText((Join-Path $peer "$gate-release-stderr"), '')
    Wait-CheckProgress -Partial:$Partial -WithWarning
}

function Release-LateOutput([string]$Gate) {
    [IO.File]::WriteAllText((Join-Path $peer "$Gate-release-late"), '')
    $null = Wait-Until "the $Gate check attempted to finish after collection stopped" {
        [IO.File]::Exists((Join-Path $peer "$Gate-late-attempted"))
    }
}

$missingProvider = [IO.File]::Exists((Join-Path $peer 'missing-provider'))
if ($missingProvider) {
    if ($env:W11TERM_DATA_DIR -ne (Join-Path $State 'data')) { throw 'Expected isolated provider settings' }
    $null = [IO.Directory]::CreateDirectory($env:W11TERM_DATA_DIR)
    [IO.File]::WriteAllText((Join-Path $env:W11TERM_DATA_DIR 'analysis-provider.json'), '{"provider":"openai","revision":1}')
}
$app = Start-Process -FilePath $Gui -ArgumentList @('--profiles', ('"' + $profiles + '"'), '--profile', 'palette-ssh', '--cols', '96', '--rows', '20') -WindowStyle Hidden -PassThru -RedirectStandardError (Join-Path $State 'gui.log')
try {
    $window = Wait-AnalysisWindow
    $ssh = (Sessions | Where-Object label -eq 'palette-ssh').id
    $null = Control @('wait-ssh-connected','--pane',"$ssh",'--timeout','15')
    if ([IO.File]::Exists((Join-Path $peer 'scratchpad-standalone'))) {
        Test-StandaloneScratchpad
        return
    }
    Run-Palette 'Linux performance triage'
    # These two scenarios serve exactly 16 KiB for top. An unsuccessful
    # command below the requested stream limit is a normal command error.
    if ([IO.File]::Exists((Join-Path $peer 'scratchpad-initial')) -or
        [IO.File]::Exists((Join-Path $peer 'scratchpad-recheck'))) {
        $null = Select-NativeComboItem 'Triage limit per stream' '16 KiB' -Close
        $null = Wait-Until '16 KiB per stream for the clipped top fixture' {
            Find-Element ('60-second deadline ' + [char]0xb7 + ' up to 320 KiB across 10 checks')
        }
    }
    Click 'Run triage'
    Click ('Review report with OpenRouter' + [char]0x2026)
    if ([IO.File]::Exists((Join-Path $peer 'scratchpad-snapshots'))) {
        Test-SnapshotScratchpad
        return
    }
    if ([IO.File]::Exists((Join-Path $peer 'scratchpad-initial'))) {
        Test-InitialScratchpad
        return
    }
    Set-MaskedKey 'OpenRouter API key' 'router-only-key'
    Click 'Save OpenRouter key'
    $null = Wait-Until 'router key saved' { Find-Element 'OpenRouter API key saved' }
    Set-Field 'OpenRouter model ID' 'fixture/model'
    Set-Field 'Question or context (optional)' 'What should I check?'
    Click 'Review OpenRouter request'
    Send-Reviewed 0
    if ([IO.File]::Exists((Join-Path $peer 'scratchpad-counters'))) {
        Test-CounterScratchpad
        return
    }
    if ([IO.File]::Exists((Join-Path $peer 'health-mode'))) {
        Test-HealthScratchpad
        return
    }
    if ([IO.File]::Exists((Join-Path $peer 'scratchpad-recheck'))) {
        Test-TriageRecheck
        return
    }
    if ([IO.File]::Exists((Join-Path $peer 'scratchpad-parallel'))) {
        Test-ParallelChecks
        return
    }

    Open-RunReview 0 'uptime'
    Click 'Cancel'
    Start-Sample
    Visit-ScratchpadActivity
    Click 'Stop collecting'
    $null = Wait-Until 'stop releases the worker and discards provisional output' {
        (Find-Element 'Stopped collecting. The remote command may still be running.') -and
            !(Find-Element 'Stop collecting' $button) -and !(Find-Element 'Scratchpad') -and
            !(Find-Element 'View result' $button) -and !((Get-NativeTextLabels) -like '*-private*')
    }
    Release-LateOutput 'sample-run'
    Open-RunReview 0 'uptime'
    Set-Field 'Scratchpad command' 'uptime -p'
    if ([IO.File]::ReadAllText($trace).Trim() -cne 'vmstat 1 5') { throw 'Expected only the stopped check' }
    [IO.File]::WriteAllText((Join-Path $peer 'first-run'), '')
    Click 'Run on SSH'
    $null = Wait-Until 'first result is local and can be included explicitly' {
        (Find-Element 'Scratchpad') -and (Find-Element '1 result') -and (Find-Element $include $button) -and
            !(Find-Element 'Scratchpad results' $edit) -and !(Find-Element $send $button)
    }
    Visit-ScratchpadActivity -Ready
    Open-RunReview 1 'df -h'
    if (([IO.File]::ReadAllLines($trace) -join ',') -cne 'vmstat 1 5,uptime -p') { throw 'Unexpected SSH command history' }
    [IO.File]::WriteAllText((Join-Path $peer 'second-run'), '')
    Click 'Run on SSH'
    $null = Wait-Until 'both results await inclusion, including the nonzero exit' {
        $labels = Get-NativeTextLabels
        ($labels -like '*2 results*') -and ($labels -like '*Check 2*exit 7*') -and
            !(Find-Element 'Scratchpad results' $edit) -and
            !(Find-Element $send $button)
    }
    # Simulate reading near the top regardless of where WinUI restored focus.
    $scroll = Wait-Until 'scrollable reply and scratchpad' {
        $row = Find-Element 'Edit scratchpad result 2' $button
        if ($row) { Find-NativeVerticalScroll $row }
    }
    $scroll.SetScrollPercent(-1, 0)
    $view = Wait-Until 'the pinned action is visible while the second result is below the viewport' {
        try {
            $action = Find-Element 'View result' $button
            $row = Find-Element 'Edit scratchpad result 2' $button
            $frame = [System.Windows.Automation.AutomationElement]::FromHandle($window).Current.BoundingRectangle
            $script:diagnostic = "action=$($action.Current.BoundingRectangle) row=$($row.Current.BoundingRectangle) frame=$frame scroll=$($scroll.Current.VerticalScrollPercent)"
            if ($action -and $action.Current.IsEnabled -and $row -and
                ($row.Current.IsOffscreen -or $row.Current.BoundingRectangle.Top -ge $frame.Bottom -or $row.Current.BoundingRectangle.Height -le 0) -and
                !(Find-Element 'Scratchpad result 2' $edit)) { $action }
        } catch {
            if (!(Test-RetiredNativeProvider $_)) { throw }
        }
    }
    # Invoke only the pinned action. The application must scroll on its own.
    Invoke-Button $view
    $null = Wait-Until 'View result reveals the second check without focusing or attaching it' {
        try {
            $result = Find-Element 'Scratchpad result 2' $edit
            if (!$result -or !$result.Current.IsEnabled) { return $false }
            $bounds = $result.Current.BoundingRectangle
            $frame = [System.Windows.Automation.AutomationElement]::FromHandle($window).Current.BoundingRectangle
            $script:diagnostic = "result=$bounds frame=$frame scroll=$($scroll.Current.VerticalScrollPercent)"
            if ($scroll.Current.VerticalScrollPercent -le 0 -or
                (!$bounds.IsEmpty -and ($bounds.Top -lt $frame.Top -or $bounds.Bottom -gt $frame.Bottom))) { return $false }
            $pattern = $null
            if (!$result.TryGetCurrentPattern($value, [ref]$pattern) -or !$pattern) { return $false }
            $text = $pattern.Current.Value
            if (!$text) { return $false }
            if ($result.Current.HasKeyboardFocus) { throw 'Viewing a check moved keyboard focus to the editor' }
            $text.Contains('disk-warning') -and $text.Contains('exit 7') -and !$text.Contains('uptime-result') -and
                (Find-Element $include $button) -and !(Find-Element 'Scratchpad results' $edit) -and
                !(Find-Element $send $button)
        } catch {
            if (!(Test-RetiredNativeProvider $_)) { throw }
        }
    }
    # The first suggestion was edited before running. Only the exact second
    # suggestion should show an earlier result and both can still be chosen.
    Click 'Choose checks from reply'
    $loadCheck = 'Choose check 1 ' + [char]0xb7 + ' uptime'
    $diskCheck = 'Choose check 2 ' + [char]0xb7 + ' df -h'
    $null = Wait-CheckBox $loadCheck Off
    $null = Wait-CheckBox $diskCheck Off
    $null = Wait-Until 'chooser shows the matching result without selecting or running it' {
        $kind = [System.Windows.Automation.ControlType]::CheckBox
        $load = Find-Element $loadCheck $kind
        $disk = Find-Element $diskCheck $kind
        $review = Find-Element 'Review commands' $button
        $load -and !$load.Current.HelpText -and $disk -and
            $disk.Current.HelpText -ceq ('Result 2 ' + [char]0xb7 + ' exit 7') -and
            $review -and !$review.Current.IsEnabled
    }
    (Wait-CheckBox $diskCheck Off).Toggle()
    $null = Wait-CheckBox $diskCheck On
    Click 'Cancel'
    $null = Wait-Until 'cancelling the repeat choice leaves both results in place' {
        !(Find-Element 'Review commands' $button) -and (Find-Element $include $button)
    }
    if (([IO.File]::ReadAllLines($trace) -join ',') -cne 'vmstat 1 5,uptime -p,df -h') {
        throw 'Browsing prior suggestions launched an SSH command'
    }
    Start-Sample -Partial
    Click 'Keep partial'
    $null = Wait-Until 'the third result is local and available for review' {
        (Find-Element '3 results') -and (Find-Element 'View result' $button) -and
            !(Find-Element 'Scratchpad results' $edit) -and !(Find-Element $send $button)
    }
    $null = Wait-CheckBox 'Include scratchpad result 3' Off
    Release-LateOutput 'partial-run'
    Click 'View result'
    $null = Wait-Until 'the partial check kept both streams without a late success status' {
        $text = Read-AnalysisField 'Scratchpad result 3'
        $text.Contains('Partial output') -and $text.Contains('mpstat 1 5') -and
            $text.Contains('mpstat-private') -and $text.Contains('partial-private') -and
            !$text.Contains('late-private') -and !$text.Contains('exit 0')
    }
    Set-Field 'Ask a follow-up' 'What do both results mean?'
    $null = Wait-Until 'the default attachment allowance is 256 KiB' {
        (Get-NativeTextLabels) -like '*bytes selected*256 KiB limit*'
    }
    $null = Select-NativeComboItem 'Input limit for this analysis' '512 KiB' -Close
    $null = Wait-Until 'the current review can use a larger allowance' {
        (Get-NativeTextLabels) -like '*bytes selected*512 KiB limit*'
    }
    Click $include
    $null = Wait-Until 'both commands, stdout, stderr and exit status are editable before sharing' {
        $text = Read-AnalysisField 'Scratchpad results'
        $text.Contains('uptime -p') -and $text.Contains('uptime-result') -and $text.Contains('df -h') -and
            $text.Contains('disk-result') -and $text.Contains('disk-warning') -and $text.Contains('exit 7') -and
            !$text.Contains('not a command') -and !$text.Contains('-private') -and
            !$text.Contains('vmstat 1 5') -and !$text.Contains('mpstat 1 5') -and
            !$text.Contains('Partial output') -and !(Find-Element $send $button)
    }
    Click 'Review follow-up'
    Send-Reviewed 1
    $null = Wait-Until 'combined evidence reached the model' { Find-Element 'Combined results reviewed' }
    Set-Field 'Ask a follow-up' 'Keep this question'
    # The second reply is prose. Use the original suggestions without
    # branching or expanding Earlier replies, then cancel before execution.
    $beforeEarlier = [IO.File]::ReadAllText($trace)
    Click 'Choose checks from reply'
    $null = Wait-CheckBox $loadCheck Off
    $null = Wait-CheckBox $diskCheck Off
    $null = Wait-Until 'the earlier group retains its exact command result' {
        $disk = Find-Element $diskCheck ([System.Windows.Automation.ControlType]::CheckBox)
        $disk -and $disk.Current.HelpText -ceq ('Reply 1 ' + [char]0xb7 + ' Result 2 ' + [char]0xb7 + ' exit 7') -and
            ((Get-NativeTextLabels) -contains 'Reply 1')
    }
    $filter = 'Filter suggested checks'
    Set-Field $filter 'exit 7'
    $null = Wait-Until 'filtering by the prior result narrows the list to the disk check' {
        !(Find-Element $loadCheck) -and (Find-Element $diskCheck) -and ((Get-NativeTextLabels) -contains '1 match')
    }
    (Wait-CheckBox $diskCheck Off).Toggle()
    $null = Wait-CheckBox $diskCheck On
    Set-Field $filter 'uptime'
    $null = Wait-Until 'the disk selection survives filtering to a different check' {
        !(Find-Element $diskCheck) -and (Find-Element $loadCheck) -and
            ((Get-NativeTextLabels) -like '1 match*1 selected outside this list')
    }
    Set-Field $filter ''
    $null = Wait-CheckBox $diskCheck On
    $null = Wait-CheckBox $loadCheck Off
    Click 'Review commands'
    $null = Wait-Until 'earlier suggestion opens a new editable single-command review' {
        (Find-Element 'Run on SSH' $button) -and !(Find-Element 'Scratchpad command 2' $edit) -and
            (Read-AnalysisField 'Scratchpad command') -ceq 'df -h'
    }
    Click 'Cancel'
    $null = Wait-Until 'the current answer and question survive reviewing an earlier check' {
        !(Find-Element 'Scratchpad command' $edit) -and (Find-Element 'Combined results reviewed') -and
            (Read-AnalysisField 'Ask a follow-up') -ceq 'Keep this question'
    }
    if ([IO.File]::ReadAllText($trace) -cne $beforeEarlier) { throw 'Reviewing an earlier reply ran a check' }
    Click 'New SSH scratchpad check'
    Set-Field 'Scratchpad command' 'never-run'
    Click 'Cancel'
    $null = Wait-Until 'cancelling a custom check keeps the question and existing results' {
        (Read-AnalysisField 'Ask a follow-up') -ceq 'Keep this question' -and
            !(Find-Element 'Scratchpad command' $edit) -and (Find-Element 'Edit scratchpad result 1' $button)
    }

    foreach ($n in 1..3) {
        $null = Wait-CheckBox "Include scratchpad result $n" Off
    }
    $null = Wait-Until 'no previous results are staged or available for automatic inclusion' {
        !(Find-Element 'Scratchpad results' $edit) -and !(Find-Element $include $button)
    }
    (Wait-CheckBox 'Include scratchpad result 2' Off).Toggle()
    $null = Wait-CheckBox 'Include scratchpad result 2' On
    Click $include
    $null = Wait-Until 'only the reselected disk check is staged for another follow-up' {
        $text = Read-AnalysisField 'Scratchpad results'
        $text.Contains('df -h') -and $text.Contains('disk-result') -and
            $text.Contains('disk-warning') -and $text.Contains('exit 7') -and
            $text -notmatch 'uptime|vmstat|mpstat|Partial output|-private' -and !(Find-Element $send $button)
    }

    $maskedDisk = (Read-AnalysisField 'Scratchpad results').Replace('disk-result', '[masked]')
    Set-Field 'Scratchpad results' $maskedDisk
    Click 'Edit scratchpad result 1'
    $addFirst = 'Add full scratchpad result 1'
    $null = Wait-Until 'a full result can be added independently of the checkboxes' { Find-Element $addFirst $button }
    Click 'Review follow-up'
    $null = Wait-Until 'the masked attachment is ready to send' { Find-Element $send $button }
    Click $addFirst
    $null = Wait-Until 'appending a single result preserves the masked attachment and retires approval' {
        $text = Read-AnalysisField 'Scratchpad results'
        $text.StartsWith($maskedDisk) -and ($text -split 'uptime-result').Count -eq 2 -and
            $text -notmatch 'disk-result|partial-private' -and !(Find-Element $send $button) -and
            !(Find-Element $addFirst $button) -and (Read-AnalysisField 'Ask a follow-up') -ceq 'Keep this question'
    }
    $null = Wait-CheckBox 'Include scratchpad result 1' Off
    Click 'Remove scratchpad results'
    $null = Wait-Until 'the full attachment is removed' { !(Find-Element 'Scratchpad results' $edit) }
    # Leave another result checked. Attaching a match must copy just its preview.
    (Wait-CheckBox 'Include scratchpad result 1' Off).Toggle()
    $null = Wait-CheckBox 'Include scratchpad result 1' On
    Click 'Edit scratchpad result 2'
    $disk = @(
        ('Command ' + [char]0xb7 + ' df -h'), 'exit 7', 'stdout', 'disk-result', 'first-before',
        'needle-first', 'first-after', 'unrelated', 'unrelated', 'private-before',
        'second-before-two', 'second-before-one', 'NEEDLE-second', 'second-after-one',
        'second-after-two', 'private-after', 'disk-warning'
    ) -join "`r"
    Set-Field 'Scratchpad result 2' $disk
    Click 'Find in scratchpad result 2'
    Set-Field 'Find in scratchpad output' 'needle'
    $null = Wait-Until 'the first match is selected' {
        (Read-ScratchpadPreview).Contains('6: needle-first')
    }
    Click 'Next scratchpad match'
    $second = Wait-Until 'the second match keeps exactly two rows on both sides' {
        $text = Read-ScratchpadPreview
        if ($text.Contains('[Earlier text omitted]') -and $text.Contains('[Later text omitted]') -and
            $text.Contains('11: second-before-two') -and $text.Contains('12: second-before-one') -and
            $text.Contains('13: NEEDLE-second') -and $text.Contains('14: second-after-one') -and
            $text.Contains('15: second-after-two') -and $text -notmatch 'needle-first|private-|df -h|disk-warning') { $text }
    }
    Click 'Previous scratchpad match'
    $null = Wait-Until 'the previous match restores the first preview' {
        (Read-ScratchpadPreview).Contains('6: needle-first')
    }
    Click 'Next scratchpad match'
    $null = Wait-Until 'the second preview is ready to attach' {
        (Read-ScratchpadPreview) -ceq $second -and !(Find-Element 'Scratchpad results' $edit)
    }
    Click 'Attach match'
    $null = Wait-Until 'only the preview is staged and the question and full result survive' {
        $text = Read-AnalysisField 'Scratchpad results'
        ($text -replace '\r\n?', "`n") -ceq $second -and
            (Read-AnalysisField 'Ask a follow-up') -ceq 'Keep this question' -and
            (Read-AnalysisField 'Scratchpad result 2') -ceq $disk -and !(Find-Element $send $button)
    }
    # Appending another match must keep the edited attachment, including its redaction.
    $editedSecond = $second.Replace('second-before-one', '[masked]')
    Set-Field 'Scratchpad results' ($editedSecond.Replace("`n", "`r"))
    Click 'Previous scratchpad match'
    $first = Wait-Until 'the first match is available to add to the edited attachment' {
        $text = Read-ScratchpadPreview
        if ($text.Contains('6: needle-first') -and !$text.Contains('NEEDLE-second') -and
            (Find-Element 'Add match' $button)) { $text }
    }
    Click 'Add match'
    $null = Wait-Until 'the first match is appended once without restoring masked text or sending' {
        $text = (Read-AnalysisField 'Scratchpad results') -replace '\r\n?', "`n"
        $text -ceq ($editedSecond + "`n`n" + $first) -and
            (Read-AnalysisField 'Ask a follow-up') -ceq 'Keep this question' -and
            !(Find-Element 'Add match' $button) -and !(Find-Element $send $button)
    }

    # Reuse the edited command that actually ran, even after its model reply
    # is no longer current. No more provider requests are permitted.
    Click 'Remove scratchpad results'
    Click 'Edit scratchpad result 1'
    $original = Read-AnalysisField 'Scratchpad result 1'
    if (!$original.Contains('uptime-result')) { throw 'Expected the original uptime result' }
    $again = 'Review scratchpad check 1 again'
    Click $again
    $null = Wait-Until 'repeat offers the actual command rather than the suggested uptime' {
        (Read-AnalysisField 'Scratchpad command') -ceq 'uptime -p' -and
            (Find-Element 'Run on SSH' $button).Current.IsEnabled
    }
    Set-Field 'Scratchpad command' 'never-run'
    Click 'Cancel'
    $null = Wait-Until 'cancelling the repeat leaves the original result and draft intact' {
        !(Find-Element 'Scratchpad command' $edit) -and (Find-Element '3 results') -and
            (Read-AnalysisField 'Scratchpad result 1') -ceq $original -and
            (Read-AnalysisField 'Ask a follow-up') -ceq 'Keep this question'
    }
    Click $again
    $null = Wait-Until 'the cancelled edit is discarded' {
        (Read-AnalysisField 'Scratchpad command') -ceq 'uptime -p'
    }
    Set-Field 'Scratchpad command' 'df -h'
    if (([IO.File]::ReadAllLines($trace) -join ',') -cne 'vmstat 1 5,uptime -p,df -h,mpstat 1 5') {
        throw 'A repeat reached SSH before approval'
    }
    Click 'Run on SSH'
    $null = Wait-Until 'approving the edited repeat appends a new result without changing its source' {
        (Find-Element '4 results') -and (Find-Element 'View result' $button) -and
            (Read-AnalysisField 'Scratchpad result 1') -ceq $original -and
            !(Find-Element 'Scratchpad results' $edit) -and !(Find-Element $send $button)
    }
    Click 'View result'
    $fourth = 'Review scratchpad check 4 again'
    $result = Wait-Until 'the fourth result belongs to the explicitly approved disk check' {
        $text = Read-AnalysisField 'Scratchpad result 4'
        if ($text.Contains('df -h') -and $text.Contains('disk-warning') -and
            $text.Contains('exit 7') -and (Find-Element $fourth $button)) { $text }
    }
    # Recreating the command header in editable evidence cannot grant a new
    # execution shortcut after that entry lost its original command.
    Set-Field 'Scratchpad result 4' 'disk-result'
    $null = Wait-Until 'removing the command revokes repeat for this entry' {
        (Find-Element 'Find in scratchpad result 4' $button) -and !(Find-Element $fourth $button)
    }
    Set-Field 'Scratchpad result 4' $result
    Click 'Edit scratchpad result 4'
    $null = Wait-Until 'fourth check is collapsed' { !(Find-Element 'Scratchpad result 4' $edit) }
    Click 'Edit scratchpad result 4'
    $null = Wait-Until 'restored text stays editable' {
        (Find-Element 'Find in scratchpad result 4' $button) -and
            (Read-AnalysisField 'Scratchpad result 4') -ceq $result
    }
    if (Find-Element $fourth $button) { throw 'Restoring edited text resurrected the repeat shortcut' }

    # Compare two edited disk checks, omitting shared rows and the original output.
    $compare = 'Compare selected results'
    foreach ($n in 1,2,4) { $null = Wait-CheckBox "Include scratchpad result $n" On }
    if (Find-Element $compare $button) { throw 'Three checked results are ambiguous' }
    (Wait-CheckBox 'Include scratchpad result 1' On).Toggle()
    $null = Wait-CheckBox 'Include scratchpad result 1' Off
    $before = @(
        ('Command ' + [char]0xb7 + ' df -h'), 'exit 7', 'stdout', 'Filesystem Size Used Avail Use% Mounted on',
        '/dev/vda1 100G 41G 59G 41% /', 'tmpfs 8G 0 8G 0% /run', 'stderr', 'private-shared-warning'
    ) -join "`r"
    $after = $before.Replace('41G 59G 41%', '87G 13G 87%')
    Set-Field 'Scratchpad result 4' $after
    Click 'Edit scratchpad result 2'
    Set-Field 'Scratchpad result 2' ($before.Replace('41G 59G 41%', '31G 69G 31%'))
    Click $compare
    $null = Wait-Until 'an initial comparison is available' {
        (Read-ScratchpadPreview 'scratchpad-differences').Contains('31G 69G 31%') -and
            (Find-Element 'Attach differences' $button)
    }
    Set-Field 'Scratchpad result 2' $before
    $null = Wait-Until 'editing a selected result retires the old comparison and attachment action' {
        !(Find-Element 'Attach differences' $button) -and !(Read-ScratchpadPreview 'scratchpad-differences')
    }
    Click $compare
    $diff = Wait-Until 'the review contains only the changed disk row from each edited result' {
        $text = Read-ScratchpadPreview 'scratchpad-differences'
        if ($text.Contains('- result 2') -and $text.Contains('+ result 4') -and
            $text.Contains('- 5: /dev/vda1 100G 41G 59G 41% /') -and
            $text.Contains('+ 5: /dev/vda1 100G 87G 13G 87% /') -and
            $text -notmatch 'tmpfs|Filesystem Size|private|disk-warning|uptime|needle|31G 69G' -and
            !(Find-Element 'Scratchpad results' $edit) -and !(Find-Element $send $button)) { $text }
    }
    Click 'Swap scratchpad comparison sides'
    $diff = Wait-Until 'a baseline imported last can be the minus side without changing the readings' {
        $text = Read-ScratchpadPreview 'scratchpad-differences'
        if ($text.Contains('- result 4') -and $text.Contains('+ result 2') -and
            $text.Contains('- 5: /dev/vda1 100G 87G 13G 87% /') -and
            $text.Contains('+ 5: /dev/vda1 100G 41G 59G 41% /') -and
            $text -notmatch 'tmpfs|Filesystem Size|private|disk-warning|uptime|needle|31G 69G' -and
            !(Find-Element 'Scratchpad results' $edit) -and !(Find-Element $send $button)) { $text }
    }
    Click 'Attach differences'
    $null = Wait-Until 'only the reviewed differences are staged, preserving the follow-up' {
        ((Read-AnalysisField 'Scratchpad results') -replace '\r\n?', "`n") -ceq $diff -and
            (Read-AnalysisField 'Ask a follow-up') -ceq 'Keep this question' -and !(Find-Element $send $button)
    }
    foreach ($n in 2,4) { $null = Wait-CheckBox "Include scratchpad result $n" On }
    foreach ($n in 1,3) { $null = Wait-CheckBox "Include scratchpad result $n" Off }

    # Search the edits, independently of which full results are checked.
    Click 'Remove scratchpad results'
    $null = Wait-Until 'the differences are detached' { !(Find-Element 'Scratchpad results' $edit) }
    (Wait-CheckBox 'Include scratchpad result 4' On).Toggle()
    $null = Wait-CheckBox 'Include scratchpad result 4' Off
    Click 'Find across scratchpad results'
    Set-Field 'Find in scratchpad output' '/DEV/VDA1'
    $diskPreview = Wait-Until 'the first disk match uses the latest edit and omits the private tail' {
        $text = Read-ScratchpadPreview
        if ($text.StartsWith('Scratchpad result 2 ') -and $text.Contains('5: /dev/vda1 100G 41G 59G 41% /') -and
            $text.Contains('3: stdout') -and $text.Contains('7: stderr') -and $text -notmatch 'private|31G|87G|df -h') { $text }
    }
    $null = Select-NativeComboItem 'Scratchpad excerpt' 'Matching lines in checked results' -Close
    $checkedDisk = Wait-Until 'the checked mode excludes the unchecked reading and neighboring lines' {
        $text = Read-ScratchpadPreview
        if ($text -like 'Scratchpad result 2 *Matching lines*5: /dev/vda1 100G 41G 59G 41% /' -and
            $text -notmatch 'private|31G|87G|df -h|stdout|stderr' -and (Find-Element 'Attach lines' $button)) { $text }
    }
    (Wait-CheckBox 'Include scratchpad result 4' Off).Toggle()
    $checkedBoth = Wait-Until 'checking the other sample updates the exact preview without attaching' {
        $text = Read-ScratchpadPreview
        $other = $checkedDisk.Replace('result 2 ', 'result 4 ').Replace('41G 59G 41%', '87G 13G 87%')
        if ($text -ceq ($checkedDisk + "`n`n" + $other) -and !(Find-Element 'Scratchpad results' $edit)) { $text }
    }
    Click 'Attach lines'
    $null = Wait-Until 'one click stages only the checked matching lines without sending' {
        ((Read-AnalysisField 'Scratchpad results') -replace '\r\n?', "`n") -ceq $checkedBoth -and
            (Read-AnalysisField 'Ask a follow-up') -ceq 'Keep this question' -and
            !(Find-Element 'Add lines' $button) -and !(Find-Element $send $button)
    }
    Click 'Remove scratchpad results'
    $null = Wait-Until 'detaching restores the checked preview' {
        (Read-ScratchpadPreview) -ceq $checkedBoth -and !(Find-Element 'Scratchpad results' $edit)
    }
    (Wait-CheckBox 'Include scratchpad result 4' On).Toggle()
    $null = Wait-Until 'unchecking removes the second excerpt again' { (Read-ScratchpadPreview) -ceq $checkedDisk }
    $null = Select-NativeComboItem 'Scratchpad excerpt' 'With context' -Close
    $null = Wait-Until 'individual search resumes at the original occurrence' { (Read-ScratchpadPreview) -ceq $diskPreview }
    Click 'Previous scratchpad match'
    $repeatPreview = Wait-Until 'previous wraps to the unchecked disk check without selecting it' {
        $text = Read-ScratchpadPreview
        if ($text -ceq $diskPreview.Replace('result 2 ', 'result 4 ').Replace('41G 59G 41%', '87G 13G 87%') -and
            ((Get-NativeTextLabels) -like 'Result 4 *Unchecked*2 of 4 results matched*') -and
            !(Find-Element 'Scratchpad results' $edit)) { $text }
    }
    Click 'Attach match'
    $null = Wait-Until 'only the unchecked preview is staged' {
        ((Read-AnalysisField 'Scratchpad results') -replace '\r\n?', "`n") -ceq $repeatPreview -and
            !(Find-Element 'Add match' $button) -and !(Find-Element $send $button)
    }
    $masked = $repeatPreview.Replace('87G 13G 87%', '[masked]')
    Set-Field 'Scratchpad results' ($masked.Replace("`n", "`r"))
    Click 'Next scratchpad match'
    $null = Wait-Until 'next wraps to the first disk preview in the same search' {
        (Read-ScratchpadPreview) -ceq $diskPreview -and (Find-Element 'Add match' $button)
    }
    Click 'Add match'
    $null = Wait-Until 'appending a different result preserves the mask and question without duplicating or sending' {
        ((Read-AnalysisField 'Scratchpad results') -replace '\r\n?', "`n") -ceq ($masked + "`n`n" + $diskPreview) -and
            (Read-AnalysisField 'Ask a follow-up') -ceq 'Keep this question' -and
            !(Find-Element 'Add match' $button) -and !(Find-Element $send $button)
    }
    $null = Wait-CheckBox 'Include scratchpad result 2' On
    foreach ($n in 1,3,4) { $null = Wait-CheckBox "Include scratchpad result $n" Off }
} catch {
    throw "$_ $script:diagnostic"
} finally {
    Close-FixtureApp $app
}
