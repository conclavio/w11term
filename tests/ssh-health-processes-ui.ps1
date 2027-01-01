[CmdletBinding()]
param([Parameter(Mandatory)][string]$Gui, [Parameter(Mandatory)][string]$Cli,
      [Parameter(Mandatory)][string]$State)
. (Join-Path $PSScriptRoot 'support/mixed-tab-layout.ps1')
. (Join-Path $PSScriptRoot 'support/ssh-log-follow.ps1')
. (Join-Path $PSScriptRoot 'support/log-snapshot.ps1')
. (Join-Path $PSScriptRoot 'support/profile-controls.ps1')
Add-Type -Path (Join-Path $PSScriptRoot 'support/save-dialog.cs')
$env:W11TERM_EXPORT_SMOKE_DIR = $State
$env:W11TERM_HEALTH_PICKER_SMOKE_DIR = $State
$appearance = Get-Content -Raw -LiteralPath $env:W11TERM_SETTINGS_PATH | ConvertFrom-Json
$appearance | Add-Member -NotePropertyName ssh_health_width -NotePropertyValue 272
[IO.File]::WriteAllText($env:W11TERM_SETTINGS_PATH, ($appearance | ConvertTo-Json -Depth 8))

$fixture = [IO.File]::ReadAllText((Join-Path $State 'fixture-root'))
$value = [System.Windows.Automation.ValuePattern]::Pattern
$editType = [System.Windows.Automation.ControlType]::Edit
$dot = ' ' + [char]0xb7 + ' '
$bootId = '90a364b8-a5d7-405f-8d04-920a94650d99'
$rebootedId = 'b742b517-2a66-4036-8456-55dbe60a2bed'

function Click-ProcessView([string]$Name) {
    $null = Wait-ProfileControl $Name $button -Invoke
}

function Expand-ProcessView([string]$Name) {
    $null = Wait-ProfileControl $Name
    Set-NativeExpansion $Name $true
}

function Filter-Processes([string]$Query) {
    $null = Wait-Until "process filter accepts '$Query'" {
        $field = Find-Element 'Filter processes' $editType
        if (!$field) { return }
        $entry = $field.GetCurrentPattern($value)
        if ($entry.Current.Value -ceq $Query) { return $true }
        $entry.SetValue($Query)
    }
}

function Invoke-ServiceTimeJump([string]$Timestamp) {
    $null = Wait-Until "jump to $Timestamp in the detached service journal" {
        try {
            $inputBox = Find-ReaderItem 'Log line number or timestamp'
            if (!$inputBox) { return }
            $entry = $inputBox.GetCurrentPattern($value)
            if ($entry.Current.Value -cne $Timestamp) {
                $entry.SetValue($Timestamp)
                return
            }
            $go = Find-ReaderItem 'Go to time'
            if ($go -and $go.Current.IsEnabled) {
                Invoke-Button $go
                $true
            }
        } catch {
            if (!(Test-RetiredNativeProvider $_)) { throw }
        }
    }
}

function Wait-ServiceTimeDestination([int]$Line, [int]$Last, [string]$Message) {
    $expected = (($Line - 2)..$Last) -join ','
    $null = Wait-Until "line $Line with two earlier lines and cleared jump and filter fields" {
        try {
            $visible = Read-DisplayedHealthLog $readerWindow
            if (!$visible) { return }
            $rows = [regex]::Matches($visible, '(\d+)\s+\d{4}-\d\d-\d\dT') | ForEach-Object { $_.Groups[1].Value }
            $filterBox = Find-ReaderItem 'Filter log snapshot'
            $jumpBox = Find-ReaderItem 'Log line number or timestamp'
            ($rows -join ',') -ceq $expected -and $visible -match "\b$Line\s+\S+ worker\[42\] $Message\b" -and
                $filterBox -and $filterBox.GetCurrentPattern($value).Current.Value -ceq '' -and
                $jumpBox -and $jumpBox.GetCurrentPattern($value).Current.Value -ceq ''
        } catch {
            if (!(Test-RetiredNativeProvider $_)) { throw }
        }
    }
}

function Save-HandleReport([string]$Kind, [string]$Name = "$Kind.json", [switch]$FromPair) {
    if ($FromPair) {
        Click-ProcessView ('Save reopenable SSH process handle comparison' + [char]0x2026)
    } else {
        Invoke-NativeMenuAction 'Save open files and handles' ("Save $Kind" + [char]0x2026)
    }
    $dialog = Wait-OwnedDialog 'Save SSH process handles'
    $path = Join-Path $State $Name
    $null = Wait-Until "enter the $Kind destination" {
        [FixtureDialog]::SetCommonDialogFilename($dialog, $path) -or
            [FixtureDialog]::SetTimestampedFilename($dialog, $path, "ssh-handles-$Kind-42.json")
    }
    $null = Wait-Until "save the $Kind" { [FixtureDialog]::ClickButton($dialog, 1) }
    $null = Wait-Until "the $Kind file was committed" { [IO.File]::Exists($path) }
    [IO.File]::ReadAllText($path) | ConvertFrom-Json
}

function Save-MemoryReport([string]$Path, [scriptblock]$WhileOpen = {}) {
    Click-ProcessView ('Save process memory report' + [char]0x2026)
    $dialog = Wait-OwnedDialog 'Save SSH process memory report'
    & $WhileOpen
    $null = Wait-Until 'enter the process memory report filename' {
        [FixtureDialog]::SetCommonDialogFilename($dialog, $Path) -or
            [FixtureDialog]::SetTimestampedFilename($dialog, $Path, 'ssh-process-memory-42.json')
    }
    $null = Wait-Until 'save the process memory report' { [FixtureDialog]::ClickButton($dialog, 1) }
    $null = Wait-Until 'process memory report was committed' { [IO.File]::Exists($Path) }
}

function Assert-MemoryHistoryMarkdown([string]$Archive, [string]$Before, [string]$After, [string]$Label) {
    $stem = Join-Path $State "$Label memory summary"
    $guiFile = "$stem.md"
    $cliFile = Join-Path $State "$Label CLI memory summary.md"
    Click-ProcessView ('Export memory history comparison as Markdown' + [char]0x2026)
    $dialog = Wait-OwnedDialog 'Export SSH process memory history comparison as Markdown'
    $null = Wait-Until 'name the Markdown export without an extension' {
        [FixtureDialog]::SetCommonDialogFilename($dialog, $stem) -or
            [FixtureDialog]::SetTimestampedFilename($dialog, $stem, 'ssh-process-memory-history-comparison.md')
    }
    $null = Wait-Until 'export the Markdown comparison' { [FixtureDialog]::ClickButton($dialog, 1) }
    $null = Wait-Until 'the Markdown export has the default extension' { [IO.File]::Exists($guiFile) }

    $null = & $Cli compare-ssh-process-memory-histories $Archive --format markdown --output-file $cliFile
    if ($LASTEXITCODE -ne 0 -or
        [Convert]::ToBase64String([IO.File]::ReadAllBytes($guiFile)) -cne [Convert]::ToBase64String([IO.File]::ReadAllBytes($cliFile))) {
        throw 'The exported Markdown differs from the comparison CLI for the same archive'
    }
    $content = [IO.File]::ReadAllText($guiFile)
    $beforeLine = ($content -split "`n" | Where-Object { $_.StartsWith('- **Before** ') })
    $afterLine = ($content -split "`n" | Where-Object { $_.StartsWith('- **After** ') })
    if (!$beforeLine.Contains($Before) -or !$afterLine.Contains($After) -or $content.Contains($State) -or
        !$content.Contains('## RSS') -or !$content.Contains('## PSS') -or !$content.Contains('## Private swap') -or !$content.Contains('## Cgroup ')) {
        throw 'The Markdown did not include the displayed source order and complete metric sections'
    }
}

function Open-MemoryJournal([string]$Reading, [string]$Source, [DateTimeOffset]$Time, [string]$Event,
                            [string]$MenuName = ('Journal around memory peak' + [char]0x2026)) {
    $scroll = @{ scroll = $null }
    $reveal = {
        $trigger = Find-Element $menuName $button
        if ($trigger) { Move-NativeControlIntoView $trigger $scroll }
    }.GetNewClosure()
    Invoke-Button (Get-NativeMenuAction $MenuName "$Reading${dot}$Source" -VisibleItem -Reveal $reveal)
    $format = 'yyyy-MM-dd HH:mm:ss zzz'
    $start = $Time.AddSeconds(-150).ToLocalTime().ToString($format)
    $end = $Time.AddSeconds(150).ToLocalTime().ToString($format)
    $null = Wait-Until "$Source at the recorded $Reading" {
        (Find-Element "From $start${dot}Before $end") -and
            (Find-Element "$Source${dot}historical range") -and
            ((Read-DisplayedHealthLog $window) -like "*$Event*")
    }
    Click-ProcessView 'Back to memory history'
}

function Compare-LiveMemoryRecording([string]$RecordingPath) {
    $compare = 'Compare with saved process memory history' + [char]0x2026
    $pickerTitle = 'Choose baseline SSH process memory history'
    $invalid = Join-Path $State 'invalid memory baseline.json'
    [IO.File]::WriteAllText($invalid, '{}')
    $baseline = Join-Path $State 'smaller memory baseline.json'
    $baselineHistory = [IO.File]::ReadAllText((Join-Path $State 'process memory history.json')) | ConvertFrom-Json
    $baselineHistory.buckets[1].reading = $baselineHistory.buckets[1].reading.Replace("VmRSS`t8192", "VmRSS`t6144")
    $pssPeak = [DateTimeOffset]::Parse('2026-11-01T01:20:00-07:00')
    $rssPeak = $pssPeak.AddSeconds(5)
    $baselineHistory.buckets[0].sampled_at = $pssPeak.ToString('o')
    $baselineHistory.buckets[1].sampled_at = $rssPeak.ToString('o')
    [IO.File]::WriteAllText($baseline, ($baselineHistory | ConvertTo-Json -Depth 8))

    Click-ProcessView $compare
    $picker = Wait-OwnedDialog $pickerTitle
    $null = Wait-Until 'cancel choosing a memory baseline' { [FixtureDialog]::ClickButton($picker, 2) }
    $null = Wait-Until 'cancel returns to the same sample and allows another comparison' {
        $action = Find-Element $compare $button
        (Find-Element 'Process memory recording') -and (Find-Element '1.5 MiB') -and
            $action -and $action.Current.IsEnabled
    }
    Click-ProcessView $compare
    $picker = Wait-OwnedDialog $pickerTitle
    Enter-OpenDialogPath $picker $invalid
    $null = Wait-Until 'select an invalid memory baseline' { [FixtureDialog]::ClickButton($picker, 1) }
    $null = Wait-Until 'an invalid baseline reports an error beside the original sample' {
        (Find-Element '1.5 MiB') -and (Get-NativeTextLabels | Where-Object { $_.StartsWith('Could not open the memory baseline') })
    }

    Click-ProcessView $compare
    $picker = Wait-OwnedDialog $pickerTitle
    Enter-OpenDialogPath $picker $baseline
    $null = Wait-Until 'select the saved memory baseline' { [FixtureDialog]::ClickButton($picker, 1) }
    $null = Wait-Until 'the saved profile is Before and the current recording is After' {
        (Find-Element 'SSH process memory history comparison') -and (Find-Element 'Current recording') -and
            (Find-Element "Before RSS history${dot}Peak 6.0 MiB") -and (Find-Element "After RSS history${dot}Peak 8.0 MiB")
    }
    if ([IO.File]::Exists($RecordingPath)) { throw 'Comparing the completed recording created a standalone file' }
    Expand-ProcessView 'Memory budgets'
    $peak = Wait-Until 'live comparison peak budget' { Find-Element 'Max RSS peak increase (bytes)' $editType }
    $peak.GetCurrentPattern($value).SetValue('0')
    $null = Wait-Until 'the live comparison exceeds its zero-growth budget' { Find-Element 'Memory budget exceeded' }

    $journalMode = Join-Path $fixture 'log-history-mode'
    $journalTrace = Join-Path $fixture 'log-history-trace'
    [IO.File]::WriteAllText($journalTrace, '')
    [IO.File]::WriteAllText($journalMode, 'journal-windows')
    $pssSecond = $pssPeak.ToUnixTimeSeconds()
    $rssSecond = $rssPeak.ToUnixTimeSeconds()
    [IO.File]::WriteAllLines((Join-Path $fixture 'log-history-journal-windows'), @(
        "--since=@$($pssSecond - 150) --until=@$($pssSecond + 149).999999 --system",
        "--since=@$($rssSecond - 150) --until=@$($rssSecond + 149).999999 --system -- _TRANSPORT=kernel"
    ))
    [IO.File]::WriteAllText((Join-Path $fixture 'log-history-journal-window-0'), "2026-11-01T08:20:00+0000 memory PSS peak event`n")
    [IO.File]::WriteAllText((Join-Path $fixture 'log-history-journal-window-1'), "2026-11-01T08:20:05+0000 memory RSS peak event`n")
    Open-MemoryJournal 'Before PSS peak' 'System journal' $pssPeak 'memory PSS peak event'
    $null = Wait-Until 'journal Back restores the live comparison budget' {
        (Find-Element 'Memory budget exceeded') -and (Find-Element 'Current recording')
    }

    Click-ProcessView 'Swap Before and After memory histories'
    $null = Wait-Until 'swapping the live comparison reverses the charts and rechecks the draft' {
        (Find-Element "Before RSS history${dot}Peak 8.0 MiB") -and (Find-Element "After RSS history${dot}Peak 6.0 MiB") -and
            (Find-Element 'Memory budgets passed')
    }
    Open-MemoryJournal 'After RSS peak' 'Kernel journal' $rssPeak 'memory RSS peak event'
    $null = Wait-Until 'journal Back preserves the swapped order and budget' {
        (Find-Element "Before RSS history${dot}Peak 8.0 MiB") -and (Find-Element 'Memory budgets passed')
    }
    $journalCalls = @(Read-LiveLogTrace $journalTrace)
    $interactiveChannel = [IO.File]::ReadAllText((Join-Path $fixture 'pty-trace')).Trim()
    if ($journalCalls.Count -ne 2 -or ($journalCalls | Where-Object { $_.StartsWith("$interactiveChannel ") })) {
        throw 'Memory peak journals did not use two tool channels beside the original SSH shell'
    }
    [IO.File]::Delete($journalMode)

    $archive = Join-Path $State 'live memory history comparison.json'
    Click-ProcessView ('Save reopenable memory history comparison' + [char]0x2026)
    $dialog = Wait-OwnedDialog 'Save SSH process memory history comparison'
    $null = Wait-Until 'name the live memory comparison archive' {
        [FixtureDialog]::SetCommonDialogFilename($dialog, $archive) -or
            [FixtureDialog]::SetTimestampedFilename($dialog, $archive, 'ssh-process-memory-history-comparison.json')
    }
    $null = Wait-Until 'save the live memory comparison archive' { [FixtureDialog]::ClickButton($dialog, 1) }
    $null = Wait-Until 'the live memory comparison archive was written' { [IO.File]::Exists($archive) }
    $pair = [IO.File]::ReadAllText($archive) | ConvertFrom-Json
    if ($pair.before.name -cne 'Current recording' -or $pair.after.name -cne 'smaller memory baseline.json') {
        throw 'The live memory comparison archive did not preserve the displayed order'
    }
    [IO.File]::Move($baseline, "$baseline.moved")
    $budget = & $Cli check-ssh-process-memory-histories $archive --max-rss-peak-increase-bytes 0 | ConvertFrom-Json
    if ($LASTEXITCODE -ne 0 -or $budget.outcome -cne 'passed' -or
        $budget.checks[0].before.sample.bytes -ne 8388608 -or $budget.checks[0].after.sample.bytes -ne 6291456) {
        throw 'The comparison did not keep both histories after the baseline moved'
    }
    Assert-MemoryHistoryMarkdown $archive 'Current recording' 'smaller memory baseline.json' 'live'

    Click-ProcessView 'Return to process memory recording'
    $null = Wait-Until 'back restores the recording and its selected sample' {
        (Find-Element 'Process memory recording') -and (Find-Element '1.5 MiB') -and !(Find-Element 'Memory budgets')
    }
}

function Test-MemorySampleJournal([string]$Path) {
    $history = [IO.File]::ReadAllText($Path) | ConvertFrom-Json
    $first = [DateTimeOffset]::Parse($history.buckets[0].sampled_at)
    $last = [DateTimeOffset]::Parse($history.buckets[1].sampled_at)
    $from = $first.ToUnixTimeSeconds()
    $to = $last.ToUnixTimeSeconds()
    $journalMode = Join-Path $fixture 'log-history-mode'
    $journalTrace = Join-Path $fixture 'log-history-trace'
    [IO.File]::WriteAllText($journalTrace, '')
    [IO.File]::WriteAllText($journalMode, 'journal-windows')
    [IO.File]::WriteAllLines((Join-Path $fixture 'log-history-journal-windows'), @(
        "--since=@$from --until=@${to}.999999 --system -- _TRANSPORT=kernel",
        "--since=@$from --until=@${to}.999999 --system",
        "--since=@$($from - 150) --until=@$($from + 149).999999 --system"
    ))
    $stamp = $last.UtcDateTime.ToString('yyyy-MM-ddTHH:mm:ss')
    [IO.File]::WriteAllText((Join-Path $fixture 'log-history-journal-window-0'), "${stamp}+0000 sample kernel event`n")
    [IO.File]::WriteAllText((Join-Path $fixture 'log-history-journal-window-1'), "${stamp}+0000 sample system event`n")
    $selectedStamp = $first.UtcDateTime.ToString('yyyy-MM-ddTHH:mm:ss')
    [IO.File]::WriteAllText((Join-Path $fixture 'log-history-journal-window-2'), "${selectedStamp}+0000 selected memory event`n")

    Select-NativeComboItem 'Process memory history sample' "+5 s${dot}RSS 8.0 MiB" -Close
    Click-ProcessView 'Use memory sample as baseline'
    $null = Wait-Until 'later memory sample pinned' { Find-Element "Baseline${dot}+5 s${dot}RSS 8.0 MiB" }
    Select-NativeComboItem 'Process memory history sample' "+0 s${dot}RSS 4.0 MiB" -Close
    $null = Wait-Until 'the earlier sample is selected' { Find-Element '1.5 MiB' }
    Open-MemoryJournal 'Selected sample' 'System journal' $first 'selected memory event' 'Journal around selected memory sample'
    $null = Wait-Until 'Back preserves the selected reading and the later baseline' {
        (Find-Element '1.5 MiB') -and (Find-Element "Baseline${dot}+5 s${dot}RSS 8.0 MiB") -and
            (Find-Element 'Compare memory samples' $button)
    }
    Click-ProcessView 'Compare memory samples'
    $menuName = 'Journal between memory samples' + [char]0x2026
    $format = 'yyyy-MM-dd HH:mm:ss zzz'
    $start = $first.ToLocalTime().ToString($format)
    $end = $last.AddSeconds(1).ToLocalTime().ToString($format)
    foreach ($scope in @('Kernel', 'System')) {
        $scroll = @{ scroll = $null }
        $reveal = {
            $trigger = Find-Element $menuName $button
            if ($trigger) { Move-NativeControlIntoView $trigger $scroll }
        }.GetNewClosure()
        Invoke-Button (Get-NativeMenuAction $menuName "Compared range${dot}$scope journal" -VisibleItem -Reveal $reveal)
        $null = Wait-Until "$scope journal contains both sample seconds" {
            (Find-Element "From $start${dot}Before $end") -and
                (Find-Element "$scope journal${dot}historical range") -and
                ((Read-DisplayedHealthLog $window) -like "*sample $scope event*")
        }
        Click-ProcessView 'Back to memory history'
        $expected = if ($scope -eq 'Kernel') { 'Before 8.0 MiB*After 4.0 MiB*' } else { 'Before 4.0 MiB*After 8.0 MiB*' }
        $null = Wait-Until 'return to the same ordered memory comparison' {
            (Find-Element $menuName $button) -and ((Get-NativeTextLabels) -like $expected)
        }
        if ($scope -eq 'Kernel') {
            Click-ProcessView 'Swap Before and After memory reports'
            $null = Wait-Until 'the displayed samples swap' { (Get-NativeTextLabels) -like 'Before 4.0 MiB*After 8.0 MiB*' }
        }
    }
    $journalCalls = @(Read-LiveLogTrace $journalTrace)
    $interactiveChannel = [IO.File]::ReadAllText((Join-Path $fixture 'pty-trace')).Trim()
    if ($journalCalls.Count -ne 3 -or ($journalCalls | Where-Object { $_.StartsWith("$interactiveChannel ") })) {
        throw 'Expected three tool requests for the selected memory sample and the two comparison ranges'
    }
    [IO.File]::Delete($journalMode)
    Click-ProcessView 'Back to memory samples'
    $null = Wait-Until 'journal round trip keeps the selected sample and pin' {
        (Find-Element '1.5 MiB') -and (Find-Element "Baseline${dot}+5 s${dot}RSS 8.0 MiB")
    }
}

function Test-LiveMemoryRecording([uint64]$Pane, [string]$Path) {
    $record = 'Record process memory'
    $save = 'Save process memory recording' + [char]0x2026
    $mode = Join-Path $fixture 'process-memory-mode'
    $trace = Join-Path $fixture 'process-memory-trace'
    [IO.File]::WriteAllText($mode, 'changed')
    Invoke-Button (Get-NativeMenuAction $record 'Record for 5 seconds' -VisibleItem)
    $null = Wait-Until 'the live recorder rejects a reused PID before exposing a result' {
        (Get-NativeTextLabels | Where-Object { $_.Contains('belongs to a different process') }) -and
            !(Find-Element $save $button)
    }
    [IO.File]::WriteAllText($mode, 'full')
    [IO.File]::WriteAllText($trace, '')
    Invoke-Button (Get-NativeMenuAction $record 'Record for 115 seconds' -VisibleItem)
    $null = Wait-Until 'the live memory recording has started' {
        (Find-Element 'Process memory recording progress' ([System.Windows.Automation.ControlType]::ProgressBar)) -and
            (@(Read-LiveLogTrace $trace) -contains 'full')
    }
    Click-ProcessView 'Cancel process memory recording'
    $null = Wait-Until 'a canceled memory recording has no result to save' {
        (Find-Element 'Process memory recording canceled') -and !(Find-Element $save $button)
    }

    [IO.File]::WriteAllText($trace, '')
    Invoke-Button (Get-NativeMenuAction $record 'Record for 5 seconds' -VisibleItem)
    $null = Wait-Until 'the first memory reading uses the selected process' {
        @(Read-LiveLogTrace $trace) -contains 'full'
    }
    [IO.File]::WriteAllText($mode, 'resident')
    $marker = 'source-shell-live-during-memory-recording'
    $null = Control @('send-text','--pane',"$Pane",'--no-paste',$marker)
    $null = Control @('wait-for-text','--pane',"$Pane",'--timeout','3',$marker)
    $null = Wait-Until 'the live memory recording reports both readings and the peak' {
        (Find-Element 'Process memory recording ready') -and (Find-Element "2 of 2 samples${dot}Peak RSS 8.0 MiB")
    }
    if (Find-OwnedDialog 'Save SSH process memory history') {
        throw 'Finishing the recording opened a save dialog automatically'
    }
    Click-ProcessView 'Inspect process memory recording'
    $null = Wait-Until 'the completed history opens at its peak with the original process identity' {
        (Find-Element 'Process memory recording') -and (Find-Element 'Current recording') -and
            (Find-Element "PID 42${dot}Start tick 7") -and (Find-Element "RSS history${dot}Peak 8.0 MiB")
    }
    Select-NativeComboItem 'Process memory history sample' "+0 s${dot}RSS 4.0 MiB" -Close
    $null = Wait-Until 'the first live recording sample retains its proportional reading' { Find-Element '1.5 MiB' }
    Click-ProcessView 'Use memory sample as baseline'
    $null = Wait-Until 'pin the first measured reading on the completed recording' {
        (Find-Element "Baseline${dot}+0 s${dot}RSS 4.0 MiB") -and !(Find-Element 'Compare memory samples' $button)
    }
    Select-NativeComboItem 'Process memory history sample' "+5 s${dot}RSS 8.0 MiB" -Close
    Click-ProcessView 'Compare memory samples'
    $null = Wait-Until 'compare the two live samples before saving' {
        (Find-Element 'SSH process memory comparison') -and
            (Find-Element "Sample 1${dot}+0 s") -and (Find-Element "Sample 2${dot}+5 s") -and
            ((Get-NativeTextLabels) -like 'Before 4.0 MiB*After 8.0 MiB*')
    }
    Click-ProcessView 'Back to memory samples'
    $null = Wait-Until 'return to the completed recording and preserve the baseline and selected reading' {
        (Find-Element 'Current recording') -and (Find-Element '8.0 MiB') -and
            (Find-Element "Baseline${dot}+0 s${dot}RSS 4.0 MiB")
    }
    Click-ProcessView 'Clear memory sample baseline'
    Select-NativeComboItem 'Process memory history sample' "+0 s${dot}RSS 4.0 MiB" -Close
    $null = Wait-Until 'the original live sample and history actions remain available' {
        (Find-Element '1.5 MiB') -and (Find-Element 'Use memory sample as baseline' $button)
    }
    Compare-LiveMemoryRecording $Path
    Click-ProcessView $save
    $dialog = Wait-OwnedDialog 'Save SSH process memory history'
    $null = Wait-Until 'enter the process memory recording filename' {
        [FixtureDialog]::SetCommonDialogFilename($dialog, $Path) -or
            [FixtureDialog]::SetTimestampedFilename($dialog, $Path, 'ssh-process-memory-history-42.json')
    }
    $null = Wait-Until 'save the process memory recording' { [FixtureDialog]::ClickButton($dialog, 1) }
    $null = Wait-Until 'the process memory recording was committed' { [IO.File]::Exists($Path) }
    $catalogPath = Join-Path $env:W11TERM_DATA_DIR 'recent-diagnostics.json'
    $null = Wait-Until 'saving registers the process memory recording in Recent files' {
        $catalog = Read-AtomicFixtureJson $catalogPath
        if (!$catalog) { return }
        $catalog.entries | Where-Object {
            $_.kind -ceq 'health-process-memory-history' -and
                $_.paths.Count -eq 1 -and [FixtureDialog]::SameFile($Path, $_.paths[0])
        }
    }
    $summary = & $Cli summarize-ssh-process-memory-history $Path | ConvertFrom-Json
    if ($LASTEXITCODE -ne 0 -or $summary.process.pid -ne 42 -or $summary.process.start_time_ticks -ne 7 -or
        $summary.resident.first.bytes -ne 4194304 -or $summary.resident.peak.bytes -ne 8388608 -or
        $summary.resident.peak.seconds -ne 5 -or $summary.proportional.measured_buckets -ne 1) {
        throw 'The saved GUI recording did not round-trip through the offline CLI'
    }
    Test-MemorySampleJournal $Path

    Click-ProcessView 'Return to SSH Health'
    $null = Wait-Until 'returning to Health restores the live memory inspector' {
        (Find-Element 'Refresh process memory' $button) -and (Find-Element 'Process memory recording ready')
    }
    [IO.File]::WriteAllText($mode, 'full')
}

function Test-MemoryHistoryBudgets([string]$Archive, [uint64]$WindowId) {
    $peak = 'Max RSS peak increase (bytes)'
    $ending = 'Max RSS ending increase (bytes)'
    $swap = 'Max Private swap ending increase (bytes)'
    $minimum = 'Minimum peak samples per recording'
    $save = 'Save memory budget report' + [char]0x2026
    $setField = {
        param([string]$Name, [string]$InputValue)
        $field = Wait-Until "the '$Name' budget field" { Find-Element $Name $editType }
        $field.GetCurrentPattern($value).SetValue($InputValue)
    }
    if (Find-Element ('Journal around memory peak' + [char]0x2026) $button) {
        throw 'The offline memory comparison offered a journal without a matching active SSH pane'
    }
    Expand-ProcessView 'Memory budgets'
    & $setField $peak '0'
    & $setField $ending '2097152'
    & $setField $swap '0'
    $null = Wait-Until 'default peak coverage is strict while ending checks pass' {
        (Find-Element 'Memory budget check inconclusive') -and (Find-Element "RSS peak${dot}Inconclusive") -and
            (Find-Element "RSS ending${dot}Passed") -and (Find-Element "Private swap ending${dot}Passed") -and
            (Find-Element "Before 2 measured / 2 required${dot}After 2 measured / 3 required")
    }
    & $setField $minimum '2'
    $null = Wait-Until 'an explicit sample count allows the peak and ending checks to pass' {
        (Find-Element 'Memory budgets passed') -and (Find-Element "RSS peak${dot}Passed")
    }
    & $setField $ending '2097151'
    $null = Wait-Until 'an ending increase one byte above the limit is a regression' {
        (Find-Element 'Memory budget exceeded') -and (Find-Element "RSS ending${dot}Exceeded") -and
            (Find-Element "Increase 2097152 B${dot}Limit 2097151 B")
    }

    $guiBudget = Join-Path $State 'gui memory budget.json'
    $cliBudget = Join-Path $State 'cli memory budget.json'
    Click-ProcessView $save
    $budgetDialog = Wait-OwnedDialog 'Save SSH process memory budget report'
    $null = Wait-Until 'choose the memory budget report path' {
        [FixtureDialog]::SetCommonDialogFilename($budgetDialog, $guiBudget) -or
            [FixtureDialog]::SetTimestampedFilename($budgetDialog, $guiBudget, 'ssh-process-memory-history-budget.json')
    }
    $null = Wait-Until 'save the memory budget report' { [FixtureDialog]::ClickButton($budgetDialog, 1) }
    $null = Wait-Until 'the memory budget report was written' { [IO.File]::Exists($guiBudget) }
    $checkArgs = @('check-ssh-process-memory-histories', $Archive, '--max-rss-peak-increase-bytes', '0',
        '--max-rss-last-increase-bytes', '2097151', '--max-private-swap-last-increase-bytes', '0',
        '--min-peak-samples', '2', '--output-file', $cliBudget)
    $null = & $Cli @checkArgs
    if ($LASTEXITCODE -ne 2 -or
        [Convert]::ToBase64String([IO.File]::ReadAllBytes($guiBudget)) -cne [Convert]::ToBase64String([IO.File]::ReadAllBytes($cliBudget))) {
        throw 'The Diagnostics budget report differs from the CLI result'
    }

    Click-ProcessView 'Swap Before and After memory histories'
    $null = Wait-Until 'swapping re-evaluates the same budgets in the new order' {
        (Find-Element "RSS peak${dot}Exceeded") -and (Find-Element "RSS ending${dot}Passed")
    }
    & $setField $minimum '25'
    $null = Wait-Until 'invalid coverage clears the result and save action' {
        (Find-Element 'Minimum peak samples must be from 1 to 24.') -and
            !(Find-Element 'Memory budget exceeded') -and !(Find-Element $save $button)
    }

    $null = Control @('open-diagnostic','--window',"$WindowId",'--kind','health-process-memory-history-comparison','--file',$Archive)
    Expand-ProcessView 'Memory budgets'
    $null = Wait-Until 'reopening the archive starts a fresh budget' {
        (Find-Element 'Enter one or more byte limits.') -and !(Find-Element $save $button)
    }
}

function Assert-WindowsSampleTime([string]$Timestamp) {
    if ($Timestamp -cnotmatch '^\d{4}-\d{2}-\d{2}T\d{2}:\d{2}:\d{2}\.\d{3}[+-]\d{2}:\d{2}$') {
        throw "Expected a timestamp with an explicit Windows offset, got $Timestamp"
    }
    $sample = [DateTimeOffset]::Parse($Timestamp, [Globalization.CultureInfo]::InvariantCulture)
    if ($sample.Offset -ne [TimeZoneInfo]::Local.GetUtcOffset($sample.UtcDateTime)) {
        throw "Unexpected Windows offset in $Timestamp"
    }
}

function Test-ControlMemorySnapshots([uint64]$RemotePane, [uint64]$Generation, [uint64]$ActivePane) {
    $mode = Join-Path $fixture 'process-memory-mode'
    $beforePath = Join-Path $State 'control-memory-before.json'
    $afterPath = Join-Path $State 'control-memory-after.json'
    $invalidPath = Join-Path $State 'rejected-process-memory.json'
    $process = @('ssh-process-memory-snapshot','--pane',"$RemotePane",'--process-pid','42','--process-start-ticks','7')
    $request = $process + @('--connection-generation',"$Generation")
    $text = (Control @('get-text','--pane',"$RemotePane")).text
    [IO.File]::WriteAllText($mode, 'full')
    $receipt = Control ($request + @('--output-file',$beforePath))
    if ($receipt.pane -ne $RemotePane -or $receipt.connection_generation -ne $Generation -or
        ![FixtureDialog]::SameFile($receipt.report_path, $beforePath)) {
        throw 'The process memory capture receipt did not identify its source or output'
    }
    $data = [IO.File]::ReadAllText($beforePath)
    $report = $data | ConvertFrom-Json
    $inline = Control $request
    Assert-WindowsSampleTime $report.sampled_at
    Assert-WindowsSampleTime $inline.report.sampled_at
    if ($report.kind -cne 'w11term-ssh-process-memory' -or $report.schema_version -ne 1 -or
        $report.process.pid -ne 42 -or $report.process.start_time_ticks -ne 7 -or $report.stale -or
        !$report.reading.Contains('cgroup.memory.max' + [char]9 + 'max') -or
        $inline.report.kind -cne $report.kind -or $inline.report.reading -cne $report.reading) {
        throw 'Inline and saved capture did not preserve the process memory reading'
    }
    $collision = & $Cli --pid $app.Id @request --output-file $beforePath | ConvertFrom-Json
    if ($LASTEXITCODE -eq 0 -or $collision.ok -or $collision.error -notmatch 'destination already exists' -or
        [IO.File]::ReadAllText($beforePath) -cne $data) {
        throw 'The capture overwrote an existing memory report'
    }
    $wrong = & $Cli --pid $app.Id @process --connection-generation ($Generation + 1) --output-file $invalidPath | ConvertFrom-Json
    if ($LASTEXITCODE -eq 0 -or $wrong.ok -or [IO.File]::Exists($invalidPath)) {
        throw 'The memory capture accepted a replacement connection generation'
    }
    [IO.File]::WriteAllText($mode, 'changed')
    $reused = & $Cli --pid $app.Id @request --output-file $invalidPath | ConvertFrom-Json
    if ($LASTEXITCODE -eq 0 -or $reused.ok -or $reused.error -notmatch 'different process' -or
        [IO.File]::Exists($invalidPath)) {
        throw 'The memory capture accepted a reused process identity'
    }
    [IO.File]::WriteAllText($mode, 'resident')
    $null = Control ($request + @('--output-file',$afterPath))
    $budget = & $Cli check-ssh-process-memory $beforePath $afterPath --max-rss-increase-bytes 4194303 | ConvertFrom-Json
    if ($LASTEXITCODE -ne 2 -or $budget.outcome -cne 'exceeded' -or
        $budget.checks[0].observed_increase -ne 4194304) {
        throw 'The two captured files did not produce the expected offline RSS budget result'
    }
    $trace = Join-Path $fixture 'process-memory-trace'
    $historyPath = Join-Path $State 'process memory history.json'
    [IO.File]::WriteAllText($trace, '')
    [IO.File]::WriteAllText($mode, 'full')
    $start = [Diagnostics.ProcessStartInfo]::new($Cli)
    $start.Arguments = @(
        '--pid', "$($app.Id)", 'ssh-process-memory-record', '--pane', "$RemotePane",
        '--connection-generation', "$Generation", '--process-pid', '42', '--process-start-ticks', '7',
        '--seconds', '5', '--output-file', ('"' + $historyPath + '"')
    ) -join ' '
    $start.UseShellExecute = $false
    $start.CreateNoWindow = $true
    $start.RedirectStandardOutput = $true
    $start.RedirectStandardError = $true
    $record = [Diagnostics.Process]::Start($start)
    try {
        $stdout = $record.StandardOutput.ReadToEndAsync()
        $stderr = $record.StandardError.ReadToEndAsync()
        $null = Wait-Until 'first process memory sample' {
            if ($record.HasExited -and $stdout.IsCompleted -and $stderr.IsCompleted) {
                throw "Memory recorder exited before the sample check (exit $($record.ExitCode)) $($stdout.GetAwaiter().GetResult()) $($stderr.GetAwaiter().GetResult())"
            }
            # Allow the SSH fixture to append while we poll, and wait for a complete row.
            @(Read-LiveLogTrace $trace) -contains 'full'
        }
        [IO.File]::WriteAllText($mode, 'resident')
        $busy = & $Cli --pid $app.Id ssh-health-record --pane $RemotePane --seconds 5 | ConvertFrom-Json
        if ($LASTEXITCODE -eq 0 -or $busy.ok -or $busy.error -notmatch 'already recording') {
            throw 'Another Health recording started during the memory capture'
        }
        $null = Wait-Until 'process memory recording finishes' {
            $record.HasExited -and $stdout.IsCompleted -and $stderr.IsCompleted
        }
        $reply = $stdout.GetAwaiter().GetResult() | ConvertFrom-Json
        if ($record.ExitCode -ne 0 -or !$reply.ok -or $reply.result.pane -ne $RemotePane -or
            $reply.result.connection_generation -ne $Generation -or
            ![FixtureDialog]::SameFile($reply.result.report_path, $historyPath)) {
            throw "Unexpected process memory recording receipt (exit $($record.ExitCode)): $($stdout.GetAwaiter().GetResult()) $($stderr.GetAwaiter().GetResult())"
        }
    } finally {
        if (!$record.HasExited) { $record.Kill(); $record.WaitForExit() }
        $record.Dispose()
    }
    $history = [IO.File]::ReadAllText($historyPath) | ConvertFrom-Json
    $summary = & $Cli summarize-ssh-process-memory-history $historyPath | ConvertFrom-Json
    if ($LASTEXITCODE -ne 0 -or $history.recording_seconds -ne 5 -or $history.buckets.Count -ne 2 -or
        $summary.kind -cne 'w11term-ssh-process-memory-history-summary' -or
        $summary.resident.measured_buckets -ne 2 -or $summary.resident.first.bytes -ne 4194304 -or
        $summary.resident.last.bytes -ne 8388608 -or $summary.resident.peak.seconds -ne 5 -or
        $null -ne $summary.buckets[1].cgroup) {
        throw 'The process memory recording did not preserve both readings and the changed RSS'
    }
    if (!(Sessions | Where-Object id -eq $ActivePane).active -or
        !(Find-Element 'Select a connected Linux SSH pane') -or
        (Control @('get-text','--pane',"$RemotePane")).text -cne $text) {
        throw 'The background capture changed the active pane, Health view, or interactive shell text'
    }
}

function Assert-DescriptorHistory($History, [int]$Count) {
    if ($History.bucket_seconds -ne 5 -or $History.boot_id -cne $bootId -or
        $History.buckets.Count -ne 24 -or $History.buckets[-1].usage.count -ne $Count -or
        !$History.buckets[-1].usage.complete) {
        throw "Expected a two-minute descriptor history ending at $Count"
    }
    Assert-WindowsSampleTime $History.buckets[-1].sampled_at
}

$app = Start-Process -FilePath $Gui -ArgumentList @('--profiles',('"' + $profiles + '"'),'--profile','palette-ssh') -WindowStyle Hidden -PassThru -RedirectStandardError (Join-Path $State 'gui.log')
try {
    $window = Wait-InputWindow
    $null = Wait-Until 'control pipe' { Test-Path -LiteralPath (Get-ControlManifestPath $app.Id) }
    $remote = (Control @('list')).sessions[0].id
    $generation = (Control @('wait-ssh-connected','--pane',"$remote",'--timeout','15')).connection_generation
    $recordPath = Join-Path $State 'recorded-descriptors.json'
    $watchFixture = Join-Path $fixture 'descriptor-watch-count'
    [IO.File]::WriteAllText($watchFixture, '3')
    $start = [Diagnostics.ProcessStartInfo]::new($Cli)
    $start.Arguments = @(
        '--pid', "$($app.Id)", 'ssh-descriptor-record', '--pane', "$remote",
        '--connection-generation', "$generation", '--process-pid', '42', '--process-start-ticks', '7',
        '--seconds', '5', '--output-file', ('"' + $recordPath + '"')
    ) -join ' '
    $start.UseShellExecute = $false
    $start.CreateNoWindow = $true
    $start.RedirectStandardOutput = $true
    $start.RedirectStandardError = $true
    $record = [Diagnostics.Process]::Start($start)
    try {
        $recordResponse = $record.StandardOutput.ReadToEndAsync()
        $recordError = $record.StandardError.ReadToEndAsync()
        $null = Wait-Until 'control descriptor recording starts with the Health sidebar closed' {
            [IO.File]::Exists((Join-Path $fixture 'descriptor-watch-trace'))
        }
        $busy = & $Cli --pid $app.Id ssh-health-record --pane $remote --seconds 5 | ConvertFrom-Json
        if ($LASTEXITCODE -eq 0 -or $busy.ok -or $busy.error -notmatch 'already recording') {
            throw 'A concurrent recording started on the same transport'
        }
        $null = Control @('send-text','--pane',"$remote",'--no-paste','descriptor-recording-ssh-still-live')
        $null = Control @('wait-for-text','--pane',"$remote",'--timeout','3','descriptor-recording-ssh-still-live')
        $null = Wait-Until 'descriptor recording finishes' {
            $record.HasExited -and $recordResponse.IsCompleted -and $recordError.IsCompleted
        }
        $replyText = $recordResponse.GetAwaiter().GetResult()
        $recordedReply = $replyText | ConvertFrom-Json
        if ($record.ExitCode -ne 0 -or !$recordedReply.ok -or $recordedReply.result.connection_generation -ne $generation -or
            !$recordedReply.result.report_path) {
            throw "Unexpected descriptor recording receipt (exit $($record.ExitCode), generation $generation): $replyText $($recordError.GetAwaiter().GetResult())"
        }
        $recorded = [IO.File]::ReadAllText($recordPath) | ConvertFrom-Json
        Assert-DescriptorHistory $recorded.current.descriptor_history 4
        if ($recorded.process.start_time_ticks -ne 7 -or
            $recorded.current.descriptor_history.buckets[-2].usage.count -ne 3 -or
            $recorded.current.handles.Count -ne 4) {
            throw "Unexpected PID ticks, first descriptor count, or final row count: $($recorded.process.start_time_ticks), $($recorded.current.descriptor_history.buckets[-2].usage.count), $($recorded.current.handles.Count)"
        }
        if (Find-Element 'SSH Health panel') { throw 'The control recording opened the sidebar' }
    } finally {
        if (!$record.HasExited) { $record.Kill(); $record.WaitForExit() }
        $record.Dispose()
    }
    $wrong = & $Cli --pid $app.Id ssh-descriptor-record --pane $remote --connection-generation ($generation + 1) --process-pid 42 --process-start-ticks 7 --seconds 5 | ConvertFrom-Json
    if ($LASTEXITCODE -eq 0 -or $wrong.ok) { throw 'Descriptor recording used a different SSH generation' }
    Invoke-NativeMenuAction 'Tab menu' 'SSH Health'
    Click-ProcessView 'Processes'
    $null = Wait-Until 'the first full process sample appears' {
        (Find-Element '28 of 28 processes') -and
            (Find-Element 'CPU for PID 42 unavailable') -and
            !(Find-Element 'Late audit task')
    }
    (Wait-CheckBox 'Process tree' Off).Toggle()
    Select-NativeComboItem 'Process order' 'PID' -Close
    $null = Wait-Until 'the tree shows two levels under the parent process' {
        $root = Find-Element 'PID 42'
        $child = Find-Element 'PID 222'
        $grandchild = Find-Element 'PID 124'
        $root -and $child -and $grandchild -and
            $root.Current.BoundingRectangle.Top -lt $child.Current.BoundingRectangle.Top -and
            $child.Current.BoundingRectangle.Top -lt $grandchild.Current.BoundingRectangle.Top -and
            (Find-Element 'Parent PID 42') -and (Find-Element 'Parent PID 222')
    }
    Click-ProcessView 'Collapse children of PID 42'
    $null = Wait-Until 'collapse hides both descendant levels' {
        (Find-Element '26 of 28 processes') -and !(Find-Element 'PID 222') -and !(Find-Element 'PID 124')
    }
    Filter-Processes 'worker PPID:42'
    $null = Wait-Until 'parent filtering reveals the direct child and its collapsed parent' {
        (Find-Element "1 of 28 processes${dot}1 parent row") -and
            (Find-Element 'PID 222') -and (Find-Element 'PID 42') -and !(Find-Element 'PID 124')
    }
    Filter-Processes 'AUDIT late'
    $null = Wait-Until 'tree filtering reveals a matching descendant and keeps its ancestors' {
        (Find-Element "1 of 28 processes${dot}2 parent rows") -and
            (Find-Element 'PID 42') -and (Find-Element 'PID 222') -and (Find-Element 'Late audit task')
    }
    Filter-Processes ''
    $null = Wait-Until 'clearing the filter restores the collapsed branch' {
        (Find-Element 'Expand children of PID 42' $button) -and !(Find-Element 'PID 222')
    }
    Click-ProcessView 'Expand children of PID 42'
    $null = Wait-Until 'expanding the branch returns both descendants' {
        (Find-Element 'PID 222') -and (Find-Element 'PID 124')
    }
    (Wait-CheckBox 'Process tree' On).Toggle()
    Select-NativeComboItem 'Process order' 'CPU usage' -Close
    $null = Wait-Until 'the flat process view is restored' { !(Find-Element 'Late audit task') }
    Click-ProcessView 'Next page'
    $null = Wait-Until 'the second page includes a process outside the top rows' {
        (Find-Element 'Late audit task') -and (Find-Element '2 / 2')
    }

    Filter-Processes 'ppid:42'
    $null = Wait-Until 'flat parent filtering finds only direct children across pages' {
        (Find-Element '1 of 28 processes') -and (Find-Element 'PID 222') -and
            !(Find-Element 'PID 42') -and !(Find-Element 'PID 124') -and !(Find-Element 'Next page' $button)
    }
    Filter-Processes 'AUDIT late'
    $null = Wait-Until 'name filtering searches every page case-insensitively' {
        (Find-Element '1 of 28 processes') -and (Find-Element 'Late audit task') -and
            !(Find-Element 'Next page' $button)
    }
    Filter-Processes 'worker'
    Select-NativeComboItem 'Process order' 'Resident memory' -Close
    $null = Wait-Until 'resident memory order brings the larger worker first' {
        $small = Find-Element 'PID 42'
        $large = Find-Element 'PID 222'
        $small -and $large -and $large.Current.BoundingRectangle.Top -lt $small.Current.BoundingRectangle.Top
    }
    Filter-Processes '42'
    $null = Wait-Until 'numeric input matches the exact PID' {
        (Find-Element '1 of 28 processes') -and (Find-Element 'PID 42') -and !(Find-Element 'PID 222')
    }

    $marker = 'shell-live-with-process-browser/'
    $crlf = [string][char]13 + [char]10
    $payload = [Convert]::ToBase64String([Text.Encoding]::ASCII.GetBytes("$crlf$marker$crlf"))
    $null = Control @('send-text','--pane',"$remote",'--no-paste','--base64',$payload)
    $null = Control @('wait-for-text','--pane',"$remote",'--timeout','3',$marker)

    # Advance the fixture clock and counters on both manual and automatic polls.
    Filter-Processes 'worker'
    Select-NativeComboItem 'Process order' 'Major page faults' -Close
    [IO.File]::WriteAllText((Join-Path $fixture 'advance-process-samples'), '')
    Click-ProcessView 'Refresh processes'
    $null = Wait-Until 'refresh reports interval CPU and ranks major faults in the filtered sample' {
        $idle = Find-Element "Major page faults for PID 42${dot}0.000 faults/s"
        $active = Find-Element "Major page faults for PID 222${dot}4.000 faults/s"
        $idle -and $active -and $active.Current.BoundingRectangle.Top -lt $idle.Current.BoundingRectangle.Top -and
            (Find-Element "CPU for PID 42${dot}160.0%") -and (Find-Element '2 of 28 processes') -and
            (Find-Element 'Partial process sample')
    }
    $field = Find-Element 'Filter processes'
    if ($field.GetCurrentPattern($value).Current.Value -cne 'worker') { throw 'Refresh lost the query' }

    Filter-Processes '444'
    $null = Wait-Until 'a replacement PID gets a new row without an inherited CPU reading' {
        (Find-Element 'replacement process') -and (Find-Element 'CPU for PID 444 unavailable') -and
            (Find-Element "Major page faults for PID 444${dot}Major page fault rate unavailable") -and
            !(Find-Element 'old process')
    }

    $local = (Control @('open','--profile','Palette PowerShell','--activate')).pane
    $null = Wait-Until 'switching away retires the previous host processes' {
        (Sessions | Where-Object id -eq $local).active -and
            (Find-Element 'Select a connected Linux SSH pane') -and
            !(Find-Element 'Filter processes') -and !(Find-Element 'replacement process')
    }
    Test-ControlMemorySnapshots $remote $generation $local

    $null = Control @('focus-pane','--pane',"$remote")
    Wait-Focus $remote
    $null = Wait-Until 'the SSH process filter and matching row return after PowerShell' {
        $field = Find-Element 'Filter processes' $editType
        $field -and $field.GetCurrentPattern($value).Current.Value -ceq '444' -and
            (Find-Element '1 of 28 processes') -and (Find-Element 'replacement process') -and
            (Find-Element 'Inspect PID 444' $button)
    }
    Filter-Processes '42'
    Select-NativeComboItem 'Process order' 'Resident memory' -Close
    # The first match is outside the 32-line tail. Search must use the
    # entire snapshot, and clearing must restore the exact original range.
    $journalRows = @('2026-07-01T00:00:00Z worker[42] INFO Starting service')
    $journalRows += 1..38 | ForEach-Object {
        $severity = if ($_ -eq 13) { 'WARNING Queue depth above threshold' }
                    elseif ($_ -eq 15) { 'ERROR Retry budget exceeded' }
                    else { "INFO Completed job $_" }
        '2026-07-01T00:00:{0:00}Z worker[42] {1}' -f $_, $severity
    }
    $journalRows += '2026-07-01T00:00:39Z worker[42] INFO Confirmed worker service log'
    [IO.File]::WriteAllText((Join-Path $fixture 'journal-output'), ($journalRows -join "`n") + "`n")
    Click-ProcessView 'Service journal for PID 42'
    $null = Wait-Until 'process lookup opens the exact service journal' {
        $log = Find-Element 'Service journal'
        if ($log) {
            $text = $log.GetCurrentPattern([System.Windows.Automation.TextPattern]::Pattern).DocumentRange.GetText(-1)
            $text.Contains('Confirmed worker service log') -and
                (Find-Element 'worker@demo.service') -and (Find-Element 'From PID 42')
        }
    }
    Click-ProcessView 'Pop out log snapshot'
    $reader = Wait-LogSnapshot 'Service journal*worker@demo.service*PID 42' 'Confirmed worker service log'
    try {
        Assert-ReaderContrast $reader
        $readerWindow = [IntPtr]$reader.Current.NativeWindowHandle
        $tailPage = Read-DisplayedHealthLog $readerWindow
        if ($tailPage -like '*Starting service*' -or $tailPage -notlike '*Completed job 8*') {
            throw 'The service reader lost the exact tail of the drawer'
        }
        Set-ReaderFilter 'Starting service'
        $null = Wait-Until 'service search includes lines outside the displayed tail' {
            $found = Read-DisplayedHealthLog $readerWindow
            $found -like '*Starting service*' -and $found -notlike '*Confirmed worker service log*'
        }
        Set-ReaderFilter ''
        $null = Wait-Until 'clearing service search restores the same tail' {
            (Read-DisplayedHealthLog $readerWindow) -ceq $tailPage
        }
        Set-ReaderFilter 'Queue depth above threshold'
        $filtered = Wait-Until 'the service warning is isolated on its original line 14' {
            $visible = Read-DisplayedHealthLog $readerWindow
            if ($visible -match '^\s*14\s+' -and $visible -like '*Queue depth above threshold*' -and
                $visible -notlike '*Retry budget exceeded*') { $visible }
        }
        $pastEnd = '2026-07-01T00:00:40Z'
        Invoke-ServiceTimeJump $pastEnd
        $null = Wait-Until 'no later timestamp preserves the filtered text and both fields' {
            try {
                $kind = [System.Windows.Automation.PropertyCondition]::new(
                    [System.Windows.Automation.AutomationElement]::ControlTypeProperty, [System.Windows.Automation.ControlType]::Text)
                $notices = $reader.FindAll([System.Windows.Automation.TreeScope]::Descendants, $kind) |
                    Where-Object { $_.Current.Name -like '*No timestamped entry at or after*Latest captured timestamp*' }
                $filterBox = Find-ReaderItem 'Filter log snapshot'
                $jumpBox = Find-ReaderItem 'Log line number or timestamp'
                $notices -and (Read-DisplayedHealthLog $readerWindow) -ceq $filtered -and
                    $filterBox -and $filterBox.GetCurrentPattern($value).Current.Value -ceq 'Queue depth above threshold' -and
                    $jumpBox -and $jumpBox.GetCurrentPattern($value).Current.Value -ceq $pastEnd
            } catch {
                if (!(Test-RetiredNativeProvider $_)) { throw }
            }
        }
        # Exercise wall-clock input without assuming this Windows machine's UTC offset.
        $invariant = [Globalization.CultureInfo]::InvariantCulture
        $localTarget = [DateTimeOffset]::Parse('2026-07-01T00:00:15Z', $invariant).ToLocalTime()
        Invoke-ServiceTimeJump ($localTarget.ToString('yyyy-MM-dd HH:mm:ss', $invariant))
        Wait-ServiceTimeDestination 16 40 'ERROR Retry budget exceeded'

        # 03.250 seconds UTC falls between rows 4 and 5. Row 5 is outside
        # the original tail and the first entry at or after the requested time.
        Invoke-ServiceTimeJump '2026-07-01T05:30:03.250+05:30'
        Wait-ServiceTimeDestination 5 34 'INFO Completed job 4'
    } finally {
        $reader.GetCurrentPattern([System.Windows.Automation.WindowPattern]::Pattern).Close()
    }
    $journalMarker = 'shell-live-with-process-service-journal/'
    $journalPayload = [Convert]::ToBase64String([Text.Encoding]::ASCII.GetBytes("$crlf$journalMarker$crlf"))
    $null = Control @('send-text','--pane',"$remote",'--no-paste','--base64',$journalPayload)
    $null = Control @('wait-for-text','--pane',"$remote",'--timeout','3',$journalMarker)
    Click-ProcessView 'Back to processes'
    $null = Wait-Until 'return keeps the exact PID filter' {
        $field = Find-Element 'Filter processes' $editType
        $field -and $field.GetCurrentPattern($value).Current.Value -ceq '42' -and
            (Find-Element 'PID 42') -and !(Find-Element 'PID 222')
    }
    Filter-Processes 'worker'
    $null = Wait-Until 'return keeps resident memory order' {
        $small = Find-Element 'PID 42'
        $large = Find-Element 'PID 222'
        $small -and $large -and $large.Current.BoundingRectangle.Top -lt $small.Current.BoundingRectangle.Top
    }
    Filter-Processes '42'
    [IO.File]::WriteAllText((Join-Path $fixture 'process-service-current-start'), '60')
    Click-ProcessView 'Service journal for PID 42'
    $null = Wait-Until 'a reused PID cannot open the old service journal' {
        (Get-NativeTextLabels | Where-Object { $_.Contains('This PID now belongs to a different process.') }) -and
            !(Find-Element 'Service journal')
    }
    Click-ProcessView 'Back to processes'
    Click-ProcessView 'Inspect PID 42'
    $null = Wait-Until 'process details include owner, parent, executable and argument boundaries' {
        (Find-Element 'Real UID') -and (Find-Element '1000') -and
            (Find-Element 'Parent PID') -and (Find-Element '10') -and
            (Find-Element '/usr/bin/worker') -and (Find-Element '/work area') -and
            (Find-Element 'worker') -and (Find-Element '--label') -and (Find-Element 'two words') -and
            (Find-Element 'Empty argument') -and (Find-Element 'Copy argument 3' $button)
    }
    [IO.File]::WriteAllText((Join-Path $State 'process-toolbar-dpi'), [string](Assert-ProcessToolRow))
    $memoryMode = Join-Path $fixture 'process-memory-mode'
    [IO.File]::WriteAllText($memoryMode, 'full')
    Click-ProcessView 'Inspect process memory'
    $null = Wait-Until 'process memory shows distinct resident and proportional counters' {
        (Find-Element 'Resident (RSS)') -and (Find-Element '4.0 MiB') -and
            (Find-Element 'Anonymous RSS') -and (Find-Element 'File-backed RSS') -and
            (Find-Element 'Shared-memory RSS') -and (Find-Element 'Proportional resident (PSS)') -and
            (Find-Element '1.5 MiB') -and (Find-Element 'Private anonymous swap') -and (Find-Element '0 B')
    }
    $null = Wait-Until 'the process memory reading identifies the cgroup' {
        Find-Element '/system.slice/test-worker.service'
    }
    Expand-ProcessView 'Cgroup v2 memory'
    $null = Wait-Until 'the selected process shows group usage, configured limits and local OOM counters' {
        (Find-Element '/system.slice/test-worker.service') -and
            (Find-Element 'Group memory used') -and (Find-Element '15.0 MiB') -and
            (Find-Element 'Group memory high threshold') -and (Find-Element '16.0 MiB') -and
            (Find-Element 'Group memory hard limit') -and (Find-Element 'Unlimited') -and
            (Find-Element 'Local memory events') -and (Find-Element 'OOM events') -and
            (Find-Element '3') -and (Find-Element 'Processes killed by OOM')
    }
    $null = Wait-Until 'pressure and closest margins use the selected group or the applicable parent' {
        (Find-Element 'Tightest measured limit margins') -and
            (Find-Element "10.0 MiB below${dot}/system.slice") -and
            (Find-Element "1.0 MiB below${dot}/system.slice/test-worker.service") -and
            (Find-Element "At limit${dot}/system.slice") -and
            (Find-Element 'Cgroup memory pressure') -and
            (Find-Element "10 s 1.25%${dot}1 min 0.50%${dot}5 min 0.10%") -and
            (Find-Element "10 s 0.00%${dot}1 min 0.00%${dot}5 min 0.00%")
    }
    Expand-ProcessView 'Group memory breakdown'
    $null = Wait-Until 'the group breakdown displays byte counters separately from reclaim event counts' {
        (Find-Element 'Anonymous memory') -and (Find-Element '7.0 MiB') -and
            (Find-Element 'File cache including shared memory') -and (Find-Element '5.0 MiB') -and
            (Find-Element 'Kernel memory') -and (Find-Element '3.0 MiB') -and
            (Find-Element 'Shared memory and tmpfs') -and (Find-Element '2.0 MiB') -and
            (Find-Element 'Cumulative reclaim and fault counts') -and
            (Find-Element 'Major page faults') -and (Find-Element '0') -and
            (Find-Element 'Pages reclaimed') -and (Find-Element '17')
    }
    Set-NativeExpansion 'Group memory breakdown' $false
    Expand-ProcessView 'Parent cgroup limits'
    $null = Wait-Until 'the inherited cap is visible when the selected group has an unlimited hard limit' {
        (Find-Element "Tightest visible parent cap 32.0 MiB${dot}/system.slice") -and
            (Find-Element 'Read through the visible mount root') -and
            (Find-Element '/system.slice') -and (Find-Element '22.0 MiB') -and
            (Find-Element '32.0 MiB') -and (Find-Element 'Group swap hard limit')
    }
    Set-NativeExpansion 'Parent cgroup limits' $false
    Set-NativeExpansion 'Cgroup v2 memory' $false
    $uiMemoryHistory = Join-Path $State 'GUI process memory recording.json'
    Test-LiveMemoryRecording $remote $uiMemoryHistory
    $memoryPath = Join-Path $State 'process-memory.json'
    Save-MemoryReport $memoryPath {
        [IO.File]::WriteAllText($memoryMode, 'resident')
    }
    $memoryReport = [IO.File]::ReadAllText($memoryPath) | ConvertFrom-Json
    Assert-WindowsSampleTime $memoryReport.sampled_at
    $memoryTime = [DateTimeOffset]::Parse($memoryReport.sampled_at).ToLocalTime().ToString('yyyy-MM-dd HH:mm:ss zzz')
    if ($memoryReport.kind -cne 'w11term-ssh-process-memory' -or $memoryReport.schema_version -ne 1 -or
        $memoryReport.process.pid -ne 42 -or $memoryReport.process.start_time_ticks -ne 7 -or
        $memoryReport.stale -or !(Find-Element "Sampled${dot}$memoryTime")) {
        throw 'The memory report did not keep the visible process identity and sample time'
    }
    Click-ProcessView 'Refresh process memory'
    $null = Wait-Until 'resident counters remain usable when the proportional rollup is unavailable' {
        (Find-Element '8.0 MiB') -and (Find-Element 'Proportional memory unavailable') -and
            (Find-Element 'Cgroup v2 memory unavailable') -and
            !(Find-Element 'Proportional resident (PSS)') -and
            !(Get-NativeExpanderElement 'Parent cgroup limits') -and
            !(Find-Element '/system.slice/test-worker.service')
    }
    $afterMemoryPath = Join-Path $State 'process-memory-after.json'
    Save-MemoryReport $afterMemoryPath
    [IO.File]::WriteAllText($memoryMode, 'changed')
    Click-ProcessView 'Refresh process memory'
    $null = Wait-Until 'a reused PID leaves the previous memory reading visible' {
        (Find-Element '8.0 MiB') -and
            (Get-NativeTextLabels | Where-Object { $_.StartsWith("Previous reading${dot}") -and $_.Contains('belongs to a different process') })
    }
    Click-ProcessView 'Back to process details'
    [IO.File]::WriteAllText((Join-Path $fixture 'process-threads-mode'), 'sample')
    Click-ProcessView 'Inspect process threads'
    $threadFilter = Wait-Until 'thread view ranks comparable CPU and leaves a reused TID unmeasured' {
        $hot = Find-Element "hot worker${dot}TID 43"
        $leader = Find-Element "worker${dot}TID 42"
        if ($hot -and $leader -and $hot.Current.BoundingRectangle.Top -lt $leader.Current.BoundingRectangle.Top -and
            (Find-Element "CPU 60.0%${dot}Running${dot}Last CPU 2") -and
            (Find-Element "CPU 0.0%${dot}Sleeping${dot}Last CPU 3") -and
            (Find-Element "CPU unavailable${dot}Sleeping${dot}Last CPU 1") -and
            (Find-Element "Thread scan was partial${dot}At most 256 threads sampled")) {
            Find-Element 'Filter process threads' $editType
        }
    }
    $threadFilter.GetCurrentPattern($value).SetValue('44')
    $null = Wait-Until 'thread filtering by TID excludes the other rows' {
        (Find-Element '1 of 3 threads') -and (Find-Element "reused after${dot}TID 44") -and
            !(Find-Element "hot worker${dot}TID 43")
    }
    Click-ProcessView 'Refresh process threads'
    $null = Wait-Until 'refresh preserves the TID filter' {
        (Find-Element '1 of 3 threads') -and (Find-Element "reused after${dot}TID 44") -and
            !(Find-Element ('Measuring thread CPU usage' + [char]0x2026))
    }
    Click-ProcessView 'Back to process details'
    $ioMode = Join-Path $fixture 'process-io-mode'
    [IO.File]::WriteAllText($ioMode, 'full')
    Click-ProcessView 'Inspect process I/O'
    $null = Wait-Until 'process I/O shows independently measured storage and call rates' {
        (Find-Element 'I/O rates over 1.00 s') -and (Find-Element 'Storage reads') -and
            (Find-Element "4.0 KiB/s${dot}8.0 KiB total") -and
            (Find-Element 'Storage writes accounted') -and (Find-Element "16.0 KiB/s${dot}24.0 KiB total") -and
            (Find-Element 'Cancelled writeback') -and (Find-Element "32.0 KiB/s${dot}32.0 KiB total") -and
            (Find-Element "64.0 KiB/s${dot}128.0 KiB total") -and (Find-Element "2.0 calls/s${dot}12 calls total")
    }
    [IO.File]::WriteAllText($ioMode, 'rollback')
    Click-ProcessView 'Refresh process I/O'
    $null = Wait-Until 'a decreasing counter keeps the total and suppresses only its rate' {
        (Find-Element "Rate unavailable${dot}100 B total") -and (Find-Element "16.0 KiB/s${dot}24.0 KiB total")
    }
    [IO.File]::WriteAllText($ioMode, 'denied')
    Click-ProcessView 'Refresh process I/O'
    $null = Wait-Until 'a denied I/O refresh preserves the last reading' {
        (Find-Element "Rate unavailable${dot}100 B total") -and
            (Get-NativeTextLabels | Where-Object { $_.StartsWith("Previous reading${dot}") -and $_.Contains('I/O counters are unavailable') })
    }
    Click-ProcessView 'Back to process details'
    $handleGate = Join-Path $fixture 'hold-process-handles-reply'
    $handleTrace = Join-Path $fixture 'process-handles-trace'
    $priorRequests = @(Get-Content -LiteralPath $handleTrace).Count
    [IO.File]::WriteAllText($handleGate, '')
    try {
        Click-ProcessView 'Open files and handles'
        $null = Wait-Until 'the open files request is waiting on the fixture reply' {
            (@(Get-Content -LiteralPath $handleTrace).Count -gt $priorRequests) -and
                (Find-Element ('Reading open files and handles' + [char]0x2026)) -and
                !(Find-Element 'Trace this process' $button)
        }
        Click-ProcessView 'Inspect process memory recording'
        $null = Wait-Until 'the saved memory recording overlays the live open files view' {
            (Find-Element 'Current recording') -and (Find-Element 'Return to SSH Health' $button) -and
                !(Find-Element 'Refresh open files and handles' $button -Visible)
        }
    } finally {
        [IO.File]::Delete($handleGate)
    }
    # The snapshot uses the same connection's Health lock, behind the held read.
    $null = Control @('ssh-health-snapshot','--pane',"$remote")
    if (!(Find-Element 'Current recording')) {
        throw 'The live descriptor reply closed the saved recording'
    }
    Select-NativeComboItem 'Process memory history sample' "+0 s${dot}RSS 4.0 MiB" -Close
    $null = Wait-Until 'the recording can still display its first sample' { Find-Element '1.5 MiB' }
    Click-ProcessView 'Return to SSH Health'
    $handles = Wait-Until 'file descriptor paths, kernel objects and metadata' {
        if ((Find-Element '4 of 4 handles') -and (Find-Element "Open descriptors${dot}4") -and
            (Find-Element "Open-file limits${dot}Soft 64${dot}Hard Unlimited") -and (Find-Element "FD 3${dot}Path") -and
            (Find-Element '/var/log/worker.log (deleted)') -and (Find-Element 'pipe:[84]') -and
            (Find-Element "FD 7${dot}TCP${dot}Established") -and
            (Find-Element "Local 127.0.0.1:8080${dot}Peer 192.0.2.1:49153") -and
            (Find-Element "FD 8${dot}Socket") -and (Find-Element 'socket:[91]') -and
            (Find-Element "Offset 12${dot}Flags 0100000${dot}Mount ID 20${dot}Inode 22")) {
            Find-Element 'Filter open files and handles' $editType
        }
    }
    Click-ProcessView 'Dismiss process memory recording'
    [IO.File]::WriteAllText($watchFixture, '4')
    Click-ProcessView 'Watch descriptor count'
    $null = Wait-Until 'first count from the watch channel' { Find-Element "Latest watched count${dot}4" }
    [IO.File]::WriteAllText((Join-Path $fixture 'skip-descriptor-count'), '')
    [IO.File]::WriteAllText($watchFixture, '7')
    $null = Wait-Until 'descriptor history recovers after an idle count channel without refreshing the snapshot' {
        [IO.File]::Exists((Join-Path $fixture 'skipped-descriptor-count')) -and
            (Find-Element "Latest watched count${dot}7") -and (Find-Element "Descriptor count history${dot}Peak 7") -and
            (Find-Element "Open descriptors${dot}4")
    } 25
    Click-ProcessView 'Pause descriptor history'
    $null = Wait-Until 'paused descriptor history kept its most recent sample' {
        (Find-Element 'Resume descriptor history' $button) -and (Find-Element "Latest watched count${dot}7")
    }
    $handles = Find-Element 'Filter open files and handles' $editType
    $handles.GetCurrentPattern($value).SetValue('192.0.2.1')
    $null = Wait-Until 'filter by peer socket address' {
        (Find-Element '1 of 4 handles') -and (Find-Element 'socket:[90]') -and !(Find-Element 'socket:[91]')
    }
    $snapshot = Save-HandleReport 'snapshot'
    Assert-WindowsSampleTime $snapshot.current.sampled_at
    Assert-DescriptorHistory $snapshot.current.descriptor_history 7
    $seenFour = $false
    $gap = $false
    $recovered = $false
    foreach ($bucket in $snapshot.current.descriptor_history.buckets) {
        if ($null -eq $bucket) {
            if ($seenFour) { $gap = $true }
        } elseif ($bucket.usage.count -eq 4) {
            $seenFour = $true
            $gap = $false
        } elseif ($bucket.usage.count -eq 7 -and $gap) {
            $recovered = $true
        }
    }
    if (!$recovered) { throw 'Expected a missing descriptor sample between counts 4 and 7' }
    $check = & $Cli check-ssh-descriptor-history $recordPath (Join-Path $State 'snapshot.json') --max-peak-increase 3 | ConvertFrom-Json
    if ($LASTEXITCODE -ne 0 -or $check.outcome -ne 'passed' -or $check.minimum_observed_peak_increase -ne 3) {
        throw 'The CLI could not compare the background recording to a saved snapshot'
    }
    if ($snapshot.kind -cne 'w11term-ssh-process-handles' -or $snapshot.schema_version -ne 1 -or
        $snapshot.process.pid -ne 42 -or $snapshot.process.start_time_ticks -ne 7 -or
        $snapshot.current.descriptor_limit_reached -or $snapshot.current.socket_scan_limit_reached -or
        $snapshot.current.handles.Count -ne 4 -or $null -ne $snapshot.comparison -or $snapshot.current.boot_id -cne $bootId -or
        $snapshot.current.descriptor_usage.count -ne 4 -or !$snapshot.current.descriptor_usage.complete -or
        $snapshot.current.descriptor_usage.soft_limit.value -ne 64 -or
        $snapshot.current.descriptor_usage.hard_limit.kind -cne 'unlimited' -or
        $snapshot.current.handles[0].flags_octal -cne '0100000' -or
        $snapshot.current.handles[2].socket.peer -cne '192.0.2.1:49153' -or
        $snapshot.current.handles[2].socket.state -cne 'Established') {
        throw 'The snapshot did not retain the complete unfiltered descriptor list'
    }
    $handles = Find-Element 'Filter open files and handles' $editType
    $handles.GetCurrentPattern($value).SetValue('')
    Click-ProcessView 'Set baseline'
    $null = Wait-Until 'the baseline starts with zero observed changes' {
        Find-Element "0 added${dot}0 removed${dot}0 changed target"
    }
    [IO.File]::WriteAllText($watchFixture, '9')
    Click-ProcessView 'Resume descriptor history'
    $null = Wait-Until 'the live watch moves past the pinned baseline' { Find-Element "Latest watched count${dot}9" }
    Click-ProcessView 'Pause descriptor history'
    (Wait-CheckBox 'Changes only' Off).Toggle()
    [IO.File]::Copy((Join-Path $fixture 'process-handles-updated'), (Join-Path $fixture 'process-handles-output'), $true)
    Click-ProcessView 'Refresh open files and handles'
    $null = Wait-Until 'comparison distinguishes one added, removed, and replaced target' {
        (Find-Element "1 added${dot}1 removed${dot}1 changed target") -and
            (Find-Element "Open descriptors${dot}Before 4${dot}After 4${dot}Change +0") -and
            (Find-Element "Open-file limits${dot}Soft 128${dot}Hard Unlimited") -and
            (Find-Element '3 of 5 descriptor numbers') -and
            (Find-Element "FD 3${dot}Changed target") -and
            (Find-Element "Before${dot}/var/log/worker.log (deleted)${dot}Mount ID 20${dot}Inode 22") -and
            (Find-Element "FD 5${dot}Removed") -and (Find-Element "FD 11${dot}Added") -and
            !(Find-Element 'socket:[90]')
    }
    $afterSnapshot = Save-HandleReport 'snapshot' 'after-handles.json'
    Assert-DescriptorHistory $afterSnapshot.current.descriptor_history 9
    if ($afterSnapshot.current.handles[0].inode -ne 23 -or $null -ne $afterSnapshot.comparison) {
        throw 'The second standalone snapshot did not capture the refreshed descriptors'
    }
    $handles = Find-Element 'Filter open files and handles' $editType
    $handles.GetCurrentPattern($value).SetValue('pipe:[84]')
    $null = Wait-Until 'filter finds a removed handle from the baseline' {
        (Find-Element '1 of 5 descriptor numbers') -and (Find-Element 'pipe:[84]')
    }
    [IO.File]::WriteAllText((Join-Path $fixture 'process-handles-mode'), 'changed')
    Click-ProcessView 'Refresh open files and handles'
    $null = Wait-Until 'refresh refuses a changed PID and identifies the previous result' {
        (Get-NativeTextLabels | Where-Object { $_.Contains("Previous result${dot}") -and $_.Contains('This PID now belongs to a different process.') }) -and
            !(Find-Element 'Trace this process' $button) -and
            (Find-Element "1 added${dot}1 removed${dot}1 changed target") -and
            (Find-Element '1 of 5 descriptor numbers') -and (Find-Element 'pipe:[84]')
    }
    $comparison = Save-HandleReport 'comparison'
    Assert-WindowsSampleTime $comparison.current.sampled_at
    Assert-DescriptorHistory $comparison.current.descriptor_history 9
    Assert-DescriptorHistory $comparison.comparison.baseline.descriptor_history 7
    $changes = @($comparison.comparison.descriptors | ForEach-Object { "$($_.number)=$($_.change)" }) -join ','
    if ($comparison.comparison.baseline.sampled_at -cne $snapshot.current.sampled_at -or
        [DateTimeOffset]::Parse($comparison.current.sampled_at) -le [DateTimeOffset]::Parse($snapshot.current.sampled_at) -or
        $comparison.comparison.baseline.handles.Count -ne 4 -or $comparison.current.handles.Count -ne 4 -or
        $comparison.comparison.baseline.descriptor_usage.soft_limit.value -ne 64 -or
        $comparison.current.descriptor_usage.soft_limit.value -ne 128 -or
        $comparison.current.handles[0].inode -ne 23 -or
        $changes -cne '3=target_changed,5=removed,7=unchanged,8=unchanged,11=added') {
        throw 'The comparison did not retain all observations after a filtered, unsuccessful refresh'
    }
    $handleFixture = Join-Path $fixture 'process-handles-output'
    [IO.File]::WriteAllText($handleFixture, [IO.File]::ReadAllText($handleFixture).Replace($bootId, $rebootedId))
    [IO.File]::WriteAllText((Join-Path $fixture 'process-handles-mode'), 'ok')
    Click-ProcessView 'Refresh open files and handles'
    $null = Wait-Until 'a boot ID change keeps the last successful live comparison visible' {
        (Find-Element "Previous result${dot}The host boot changed. Select a current process in SSH Health.") -and
            (Find-Element "1 added${dot}1 removed${dot}1 changed target")
    }
    Click-ProcessView 'Clear baseline'
    $null = Wait-Until 'clearing the baseline returns to the current snapshot' {
        (Find-Element '0 of 4 handles') -and !(Find-Element 'pipe:[84]') -and
            !(Find-Element 'Changes only')
    }
    Click-ProcessView 'Back to process details'
    $null = Wait-Until 'Back restores the selected process details' { Find-Element '/usr/bin/worker' }
    Click-ProcessView 'Back to processes'
    $null = Wait-Until 'closing process details restores the PID filter' {
        $field = Find-Element 'Filter processes' $editType
        $field -and $field.GetCurrentPattern($value).Current.Value -ceq '42'
    }
    $detailsMode = Join-Path $fixture 'process-details-mode'
    [IO.File]::WriteAllText($detailsMode, 'other-filesystem')
    Click-ProcessView 'Inspect PID 42'
    $null = Wait-Until 'a different filesystem view displays the path without offering navigation' {
        (Find-Element '/work area') -and (Find-Element 'This path is unavailable in SSH Files') -and
            !(Find-Element 'Open working directory in Files' $button)
    }
    [IO.File]::WriteAllText($detailsMode, 'same-directory')
    Click-ProcessView 'Refresh process details'
    $null = Wait-Until 'refresh rechecks the inspected PID and enables its newly accessible directory' {
        (Find-Element 'Open working directory in Files' $button) -and
            (Find-Element 'Back to processes' $button) -and !(Find-Element 'This path is unavailable in SSH Files')
    }
    Click-ProcessView 'Open working directory in Files'
    $null = Wait-Until 'Files opens the literal working directory on the same SSH pane' {
        (Find-Element 'working-note.txt') -and !(Find-Element 'Back to processes' $button)
    }
    Click-ProcessView 'Close files'
    $null = Wait-Until 'closing Files returns directly to the inspected process' {
        (Find-Element '/usr/bin/worker') -and (Find-Element 'Open working directory in Files' $button) -and
            (Find-Element 'Back to processes' $button) -and !(Find-Element 'Close files' $button)
    }
    [IO.File]::WriteAllText($handleFixture, [IO.File]::ReadAllText($handleFixture).Replace($rebootedId, $bootId).Replace('/var/log/worker.log (deleted)', '/work area/working-note.txt'))
    $pathMode = Join-Path $fixture 'process-handle-path-mode'
    [IO.File]::WriteAllText($pathMode, 'stale')
    Click-ProcessView 'Open files and handles'
    Click-ProcessView 'Show FD 3 in SSH Files'
    $null = Wait-Until 'a stale descriptor leaves the Health snapshot visible' {
        (Get-NativeTextLabels | Where-Object { $_.Contains('Could not show FD 3 in SSH Files') -and $_.Contains('no longer resolves to the captured path') }) -and
            (Find-Element '4 of 4 handles')
    }
    Click-ProcessView 'Follow FD 3 in SSH Files'
    $null = Wait-Until 'a stale descriptor cannot start a log follow' {
        (Get-NativeTextLabels | Where-Object { $_.Contains('Could not follow FD 3') -and $_.Contains('no longer resolves to the captured path') }) -and
            (Find-Element '4 of 4 handles') -and !(Find-Element 'Log lines')
    }
    [IO.File]::WriteAllText($pathMode, 'valid')
    Click-ProcessView 'Set baseline'
    $handles = Wait-Until 'filter the new baseline' {
        if (Find-Element 'Clear baseline' $button) { Find-Element 'Filter open files and handles' $editType }
    }
    $handles.GetCurrentPattern($value).SetValue('working-note')
    $null = Wait-Until 'one file matches the pinned baseline' { Find-Element '1 of 4 descriptor numbers' }
    $priorRequests = @(Get-Content -LiteralPath $handleTrace).Count
    Click-ProcessView 'Show FD 3 in SSH Files'
    $null = Wait-Until 'a verified descriptor selects the captured file in its directory' {
        $actions = Find-Element 'Selected entry actions' $button
        (Find-Element '/work area') -and (Find-Element 'working-note.txt') -and
            $actions -and $actions.Current.IsEnabled -and !(Find-Element 'Back to process details' $button)
    }
    function Wait-DescriptorBaseline {
        $null = Wait-Until 'the descriptor baseline and filter are intact' {
            $field = Find-Element 'Filter open files and handles' $editType
            $field -and $field.GetCurrentPattern($value).Current.Value -ceq 'working-note' -and
                (Find-Element '1 of 4 descriptor numbers') -and (Find-Element 'Clear baseline' $button) -and
                (Find-Element "0 added${dot}0 removed${dot}0 changed target") -and (Find-Element 'Show FD 3 in SSH Files' $button)
        }
    }
    function Close-DescriptorFiles {
        Click-ProcessView 'Close files'
        Wait-DescriptorBaseline
    }
    Close-DescriptorFiles
    Click-ProcessView 'Follow FD 3 in SSH Files'
    $null = Wait-Until 'following a verified file opens its log at the current end' {
        $text = Read-NativeDocumentText (Find-Element 'Log lines')
        $text -and $text.Contains('process directory fixture') -and (Find-Element 'Pause follow' $button)
    }
    [IO.File]::AppendAllText((Join-Path $fixture 'work area/working-note.txt'), "`nworker event after follow`n")
    $null = Wait-Until 'the log receives a live append without a manual refresh' {
        $text = Read-NativeDocumentText (Find-Element 'Log lines')
        $text -and $text.Contains('worker event after follow')
    }
    Click-ProcessView 'Pause follow'
    $null = Wait-Until 'following the descriptor can be paused' { Find-Element 'Follow log' $button }
    Click-ProcessView 'Close log'
    $null = Wait-Until 'closing the log returns to its directory' {
        (Find-Element '/work area') -and (Find-Element 'working-note.txt' $button) -and !(Find-Element 'Close log' $button)
    }
    Close-DescriptorFiles
    if (@(Get-Content -LiteralPath $handleTrace).Count -ne $priorRequests) {
        throw 'Returning from Files read the descriptor snapshot again'
    }
    Click-ProcessView 'Watch descriptor count'
    $null = Wait-Until 'the filtered comparison has a count sample' { Find-Element "Latest watched count${dot}9" }
    Click-ProcessView 'Pause descriptor history'
    $null = Wait-Until 'pause the watch before tracing' { Find-Element 'Resume descriptor history' $button }
    $watchTrace = Join-Path $fixture 'descriptor-watch-trace'
    $priorCounts = @(Get-Content -LiteralPath $watchTrace).Count
    Click-ProcessView 'Trace this process'
    $null = Wait-Until 'open handles pins the process for syscall review without starting a trace' {
        (Find-Element 'Linux process ID: 42') -and (Find-Element 'Review syscall capture' $button) -and
            !(Find-Element 'Syscall capture target') -and !(Find-Element ('Trace and save' + [char]0x2026) $button)
    }
    Click-ProcessView 'Go back in active view'
    Wait-Focus $remote
    Wait-DescriptorBaseline
    $null = Wait-Until 'Back restores the paused watch and its count' {
        (Find-Element 'Resume descriptor history' $button) -and (Find-Element "Latest watched count${dot}9")
    }
    if (@(Get-Content -LiteralPath $handleTrace).Count -ne $priorRequests -or
        @(Get-Content -LiteralPath $watchTrace).Count -ne $priorCounts -or
        [IO.File]::Exists((Join-Path $fixture 'syscall-started'))) {
        throw 'Opening the trace draft started a capture or reread the handles or descriptor count'
    }

    # The watch reports its own limit of 64. The separate full snapshot
    # above reports 128, so only the live count can trip this one-shot alert.
    $limitCheck = 'Pause at 90% of soft limit'
    $limitEvents = @('events','--pane',"$remote",'--kind','ssh-descriptor-limit','--timeout','0')
    Click-ProcessView 'Resume descriptor history'
    (Wait-CheckBox $limitCheck Off).Toggle()
    $null = Wait-CheckBox $limitCheck On
    [IO.File]::WriteAllText($watchFixture, '58')
    try {
        $null = Wait-Until '58 of 64 descriptors pauses history and disarms the threshold' {
            $box = Find-Element $limitCheck ([System.Windows.Automation.ControlType]::CheckBox)
            $box -and $box.GetCurrentPattern([System.Windows.Automation.TogglePattern]::Pattern).Current.ToggleState -eq 'Off' -and
                (Find-Element 'Resume descriptor history' $button) -and (Find-Element "Latest watched count${dot}58")
        } 20
        $entries = @((Control $limitEvents).journal.events)
        if ($entries.Count -ne 1 -or $entries[0].data.pid -ne 42 -or $entries[0].data.count -ne 58 -or
            $entries[0].data.soft_limit -ne 64 -or $entries[0].data.connection -ne $generation) {
            throw 'Expected one descriptor alert for PID 42 at 58 of 64 on the original SSH connection'
        }

        # The label is already 58. Wait for a second request to prove the
        # first resumed reading did not immediately pause the watch again.
        $held = @(Get-Content -LiteralPath $watchTrace).Count
        Click-ProcessView 'Resume descriptor history'
        $null = Wait-Until 'descriptor history keeps sampling above the threshold after resume' {
            @(Get-Content -LiteralPath $watchTrace).Count -ge ($held + 2) -and
                (Find-Element 'Pause descriptor history' $button) -and (Find-Element "Latest watched count${dot}58")
        } 20
        $null = Wait-CheckBox $limitCheck Off
        Click-ProcessView 'Pause descriptor history'
        $null = Wait-Until 'manually paused after resuming' { Find-Element 'Resume descriptor history' $button }
        if (@((Control $limitEvents).journal.events).Count -ne 1) {
            throw 'Resuming the descriptor watch repeated the alert'
        }
    } finally {
        [IO.File]::WriteAllText($watchFixture, '9')
    }

    Click-ProcessView 'Back to process details'
    Click-ProcessView 'Back to processes'
    $null = Wait-Until 'all Files visits preserve the original process filter' {
        $field = Find-Element 'Filter processes' $editType
        $field -and $field.GetCurrentPattern($value).Current.Value -ceq '42' -and (Find-Element 'Inspect PID 42' $button)
    }
    $captureScroll = @{ scroll = $null }
    $revealCapture = {
        $trigger = Find-Element 'Capture for PID 42' $button
        if ($trigger) { Move-NativeControlIntoView $trigger $captureScroll }
    }
    $traceItem = Get-NativeMenuAction 'Capture for PID 42' ('Syscall trace' + [char]0x2026) -VisibleItem -Reveal $revealCapture
    # Allow a delayed process probe to recover while the original menu stays open.
    # One poll (5s), two probe deadlines (7s each) and a retry (15s) can take 34s.
    $sampleTimeout = 40
    $sample = Wait-Until 'timestamp underneath the process menu' {
        Get-NativeTextLabels | Where-Object { $_ -like 'Last sampled *' } | Select-Object -First 1
    } $sampleTimeout
    $null = Wait-Until 'a live sample arrives while the capture menu stays open' {
        Get-NativeTextLabels | Where-Object { $_ -like 'Last sampled *' -and $_ -ne $sample }
    } $sampleTimeout
    Invoke-Button $traceItem
    $null = Wait-Until 'the row opens a pinned syscall draft without starting it' {
        (Find-Element 'Linux process ID: 42') -and (Find-Element 'Review syscall capture' $button) -and
            !(Find-Element 'Syscall capture target') -and !(Find-Element ('Trace and save' + [char]0x2026) $button)
    }
    Click-ProcessView 'Go back in active view'
    Wait-Focus $remote
    $null = Wait-Until 'Back keeps the exact process filter' {
        $field = Find-Element 'Filter processes' $editType
        $field -and $field.GetCurrentPattern($value).Current.Value -ceq '42' -and (Find-Element 'Capture for PID 42' $button)
    }
    $captureScroll = @{ scroll = $null }
    Invoke-Button (Get-NativeMenuAction 'Capture for PID 42' ('CPU profile' + [char]0x2026) -Reveal $revealCapture)
    $null = Wait-Until 'the selected PID is pinned in the flame graph form' {
        (Find-Element 'Linux process ID: 42') -and !(Find-Element 'Record CPU profile' $button)
    }
    $duration = Wait-Until 'CPU profile duration' { Find-Element 'Duration in seconds' $editType }
    $duration.GetCurrentPattern($value).SetValue('2')
    Click-ProcessView 'Review CPU profile'
    $null = Wait-Until 'the live identity matches the sampled process and permits recording' {
        (Find-Element "PID 42${dot}worker") -and (Find-Element 'Record CPU profile' $button)
    }
    $null = Control @('focus-pane','--pane',"$local")
    Wait-Focus $local
    $null = Wait-Until 'another pane cannot record the reviewed process' {
        $record = Find-Element 'Record CPU profile' $button
        $record -and !$record.Current.IsEnabled
    }

    $null = Control @('focus-pane','--pane',"$remote")
    Wait-Focus $remote
    [IO.File]::WriteAllText((Join-Path $fixture 'profile-start-ticks'), '60')
    Click-ProcessView 'Review CPU profile'
    $null = Wait-Until 'PID reuse invalidates the selected process and clears approval' {
        (Find-Element 'This PID now belongs to a different process. Select a current process in SSH Health.') -and
            !(Find-Element 'Record CPU profile' $button)
    }

    $null = Control @('close-pane','--pane',"$remote")
    $null = Wait-Until 'the SSH pane is closed before reading saved files' {
        !(Sessions | Where-Object id -eq $remote)
    }
    Wait-Focus $local
    Run-Palette 'Diagnostics overview'
    Click-ProcessView ('Open saved diagnostic' + [char]0x2026)
    $openReport = Wait-OwnedDialog 'Open saved diagnostic'
    Enter-OpenDialogPath $openReport (Join-Path $State 'comparison.json')
    $null = Wait-Until 'open the saved process handle comparison' { [FixtureDialog]::ClickButton($openReport, 1) }
    $beforeTime = [DateTimeOffset]::Parse($comparison.comparison.baseline.sampled_at).ToLocalTime().ToString('yyyy-MM-dd HH:mm:ss zzz')
    $afterTime = [DateTimeOffset]::Parse($comparison.current.sampled_at).ToLocalTime().ToString('yyyy-MM-dd HH:mm:ss zzz')
    $watchTime = [DateTimeOffset]::Parse($comparison.current.descriptor_history.buckets[-1].sampled_at).ToLocalTime().ToString('yyyy-MM-dd HH:mm:ss zzz')
    $null = Wait-Until 'the offline comparison shows both histories, times, and retained socket observations' {
        (Find-Element 'Saved SSH process handle comparison') -and (Find-Element '5 of 5 descriptor numbers') -and
            (Find-Element "Before descriptor count history${dot}Peak 7") -and
            (Find-Element "After descriptor count history${dot}Peak 9") -and
            (Find-Element "Latest watched count${dot}9${dot}$watchTime") -and
            (Find-Element "Open descriptors${dot}Before 4${dot}After 4${dot}Change +0") -and
            (Find-Element "Open-file limits${dot}Soft 128${dot}Hard Unlimited") -and
            (Find-Element "Baseline${dot}$beforeTime") -and (Find-Element "Sampled${dot}$afterTime") -and
            (Find-Element "Local 127.0.0.1:8080${dot}Peer 192.0.2.1:49153") -and
            !(Find-Element 'Prepare packet capture for FD 7' $button) -and !(Find-Element 'Replace baseline' $button) -and
            !(Find-Element 'Trace this process' $button) -and
            !(Find-Element 'Show FD 3 in SSH Files' $button) -and !(Find-Element 'Follow FD 3 in SSH Files' $button)
    }
    (Wait-CheckBox 'Changes only' Off).Toggle()
    $offlineFilter = Find-Element 'Filter open files and handles' $editType
    $offlineFilter.GetCurrentPattern($value).SetValue('pipe:[84]')
    $null = Wait-Until 'the offline filter finds the removed target' {
        (Find-Element '1 of 5 descriptor numbers') -and (Find-Element "FD 5${dot}Removed")
    }

    $windowId = ((Control @('list-windows')).windows | Select-Object -First 1).window_id
    $openHandles = @('open-diagnostic','--window',"$windowId",'--kind','health-process-handles','--file')
    $openedComparison = Control ($openHandles + (Join-Path $State 'comparison.json'))
    $openedSnapshot = Control ($openHandles + (Join-Path $State 'snapshot.json'))
    if ($openedComparison.kind -cne 'health-process-handles' -or $openedComparison.comparison -ne $true -or
        $openedSnapshot.kind -cne 'health-process-handles' -or $openedSnapshot.comparison -ne $false) {
        throw 'The control receipts did not distinguish between a snapshot and a comparison'
    }
    $null = Wait-Until 'the control request reopens the saved snapshot in the same window' {
        (Find-Element 'Saved SSH process handles') -and (Find-Element '4 of 4 handles') -and
            !(Find-Element 'Trace this process' $button) -and
            (Find-Element "Descriptor count history${dot}Peak 7") -and !(Find-Element 'Watch descriptor count' $button) -and
            (Find-Element 'pipe:[84]') -and !(Find-Element 'Changes only')
    }
    Click-ProcessView 'Return to diagnostics overview'
    Invoke-NativeMenuAction 'More diagnostic file actions' ('Compare saved diagnostics' + [char]0x2026)
    foreach ($source in @(@{Title='Choose baseline diagnostic'; Name='snapshot.json'},
                          @{Title='Choose after SSH process handles'; Name='after-handles.json'})) {
        $picker = Wait-OwnedDialog $source.Title
        Enter-OpenDialogPath $picker (Join-Path $State $source.Name)
        $null = Wait-Until "submit $($source.Name)" { [FixtureDialog]::ClickButton($picker, 1) }
    }
    $null = Wait-Until 'two standalone reports compare offline in the requested order' {
        (Find-Element 'Saved SSH process handle comparison') -and (Find-Element "FD 5${dot}Removed") -and
            (Find-Element "FD 11${dot}Added") -and (Find-Element 'Swap Before and After handle snapshots' $button)
    }
    Click-ProcessView 'Swap Before and After handle snapshots'
    $null = Wait-Until 'swapping the files reverses added and removed descriptors' {
        (Find-Element "FD 5${dot}Added") -and (Find-Element "FD 11${dot}Removed") -and
            (Find-Element "Before descriptor count history${dot}Peak 9") -and
            (Find-Element "After descriptor count history${dot}Peak 7")
    }
    $paired = Save-HandleReport 'comparison' 'paired-handles.json' -FromPair
    Assert-DescriptorHistory $paired.comparison.baseline.descriptor_history 9
    Assert-DescriptorHistory $paired.current.descriptor_history 7
    if ($paired.comparison.baseline.sampled_at -cne $afterSnapshot.current.sampled_at -or
        $paired.current.sampled_at -cne $snapshot.current.sampled_at) {
        throw 'The bundled comparison did not preserve the swapped order'
    }
    $openedPair = Control ($openHandles + @((Join-Path $State 'snapshot.json'),'--compare-with',(Join-Path $State 'after-handles.json')))
    if (!$openedPair.comparison) { throw 'The control reply did not identify the two-file comparison' }
    $null = Wait-Until 'the control pair uses the specified Before and After order' {
        (Find-Element "FD 5${dot}Removed") -and (Find-Element "FD 11${dot}Added")
    }
    $otherBoot = Join-Path $State 'after-different-boot.json'
    $afterSnapshot.current.boot_id = $rebootedId
    $afterSnapshot.current.descriptor_history.boot_id = $rebootedId
    [IO.File]::WriteAllText($otherBoot, (ConvertTo-Json -InputObject $afterSnapshot -Depth 16))
    $differentBoot = & $Cli --pid $app.Id open-diagnostic --window $windowId --kind health-process-handles --file (Join-Path $State 'snapshot.json') --compare-with $otherBoot | ConvertFrom-Json
    if ($LASTEXITCODE -eq 0 -or $differentBoot.ok -or $differentBoot.error -notmatch 'different Linux boots') {
        throw 'The control comparison accepted snapshots from different boots'
    }
    $legacyFile = Join-Path $State 'after-legacy.json'
    $afterSnapshot.current.PSObject.Properties.Remove('boot_id')
    $afterSnapshot.current.PSObject.Properties.Remove('descriptor_history')
    [IO.File]::WriteAllText($legacyFile, (ConvertTo-Json -InputObject $afterSnapshot -Depth 16))
    $null = Control ($openHandles + @((Join-Path $State 'snapshot.json'),'--compare-with',$legacyFile))
    $null = Wait-Until 'older snapshots still compare with boot coverage visible' {
        (Find-Element 'Linux boot identity unavailable for one or both samples') -and (Find-Element "FD 11${dot}Added")
    }
    foreach ($name in @('snapshot.json','after-handles.json')) {
        $original = Join-Path $State $name
        [IO.File]::Move($original, "$original.moved")
    }
    $null = Control ($openHandles + (Join-Path $State 'paired-handles.json'))
    $null = Wait-Until 'the bundled comparison reopens after both original snapshots move' {
        (Find-Element 'Saved SSH process handle comparison') -and (Find-Element "FD 5${dot}Added") -and
            (Find-Element "FD 11${dot}Removed") -and
            (Find-Element "Before descriptor count history${dot}Peak 9") -and
            (Find-Element "After descriptor count history${dot}Peak 7")
    }

    $openedMemory = Control @('open-diagnostic','--window',"$windowId",'--kind','health-process-memory','--file',$memoryPath)
    if ($openedMemory.comparison) { throw 'The memory report was opened as a comparison' }
    $null = Wait-Until 'saved process memory reopens offline with the original sample and counters' {
        (Find-Element 'Saved SSH process memory') -and (Find-Element "PID 42${dot}Start tick 7") -and
            (Find-Element "Sampled${dot}$memoryTime") -and (Find-Element '4.0 MiB') -and
            (Find-Element '1.5 MiB') -and !(Find-Element '8.0 MiB') -and
            !(Find-Element 'Refresh process memory' $button)
    }
    Expand-ProcessView 'Cgroup v2 memory'
    Expand-ProcessView 'Group memory breakdown'
    $null = Wait-Until 'saved memory retains unlimited, zero, group pressure, parent limits and reclaim' {
        (Find-Element 'Unlimited') -and (Find-Element '7.0 MiB') -and (Find-Element 'Major page faults') -and
            (Find-Element "10 s 0.00%${dot}1 min 0.00%${dot}5 min 0.00%") -and
            (Find-Element "Tightest visible parent cap 32.0 MiB${dot}/system.slice")
    }
    $pair = Control @('open-diagnostic','--window',"$windowId",'--kind','health-process-memory',
        '--file',$memoryPath,'--compare-with',$afterMemoryPath)
    if (!$pair.comparison) { throw 'The memory pair was not opened as a comparison' }
    $null = Wait-Until 'the offline pair shows RSS growth and keeps a measured zero' {
        (Find-Element 'SSH process memory comparison') -and
            (Find-Element "Before 4.0 MiB${dot}After 8.0 MiB${dot}Change +4.0 MiB") -and
            (Find-Element 'Private anonymous swap') -and
            (Find-Element "Before 0 B${dot}After 0 B${dot}Change 0 B")
    }
    Expand-ProcessView 'Proportional and private memory'
    $null = Wait-Until 'missing proportional memory shows as unavailable' {
        Find-Element "Before 1.5 MiB${dot}After Unavailable"
    }
    (Wait-CheckBox 'Changes only' Off).Toggle()
    $null = Wait-Until 'changes only drops unchanged zero and retains changed coverage' {
        !(Find-Element 'Private anonymous swap') -and (Find-Element "Before 1.5 MiB${dot}After Unavailable")
    }
    Click-ProcessView 'Swap Before and After memory reports'
    $minus = [char]0x2212
    $null = Wait-Until 'swapping preserves the filter and reverses RSS growth and coverage' {
        (Find-Element "Before 8.0 MiB${dot}After 4.0 MiB${dot}Change ${minus}4.0 MiB") -and
            (Find-Element "Before Unavailable${dot}After 1.5 MiB") -and !(Find-Element 'Private anonymous swap')
    }
    [IO.File]::Move($memoryPath, "$memoryPath.moved")
    [IO.File]::Move($afterMemoryPath, "$afterMemoryPath.moved")
    Click-ProcessView ('Save reopenable process memory comparison' + [char]0x2026)
    $archiveDialog = Wait-OwnedDialog 'Save SSH process memory comparison'
    $memoryArchive = Join-Path $State 'archived-memory.json'
    $null = Wait-Until 'enter the memory comparison archive filename' {
        [FixtureDialog]::SetCommonDialogFilename($archiveDialog, $memoryArchive) -or
            [FixtureDialog]::SetTimestampedFilename($archiveDialog, $memoryArchive, 'ssh-process-memory-comparison.json')
    }
    $null = Wait-Until 'save the process memory comparison archive' { [FixtureDialog]::ClickButton($archiveDialog, 1) }
    $null = Wait-Until 'memory comparison archive was committed' { [IO.File]::Exists($memoryArchive) }
    $archive = [IO.File]::ReadAllText($memoryArchive) | ConvertFrom-Json
    if ($archive.kind -cne 'w11term-ssh-process-memory-comparison-archive' -or
        $archive.before.name -cne 'process-memory-after.json' -or $archive.after.name -cne 'process-memory.json') {
        throw 'The memory archive did not keep the loaded reports in the swapped order'
    }
    $restored = Control @('open-diagnostic','--window',"$windowId",'--kind','health-process-memory-comparison',
        '--file',$memoryArchive)
    if (!$restored.comparison) { throw 'The memory archive was not opened as a comparison' }
    $null = Wait-Until 'the archive reopens the two original readings after both files move' {
        (Find-Element 'SSH process memory comparison') -and
            (Find-Element 'process-memory-after.json') -and (Find-Element 'process-memory.json') -and
            (Find-Element "Before 8.0 MiB${dot}After 4.0 MiB${dot}Change ${minus}4.0 MiB") -and
            (Find-Element 'Private anonymous swap')
    }

    $recordedMemory = Join-Path $State 'process memory history.json'
    $gapHistory = Join-Path $State 'process memory with gap.json'
    $history = [IO.File]::ReadAllText($recordedMemory) | ConvertFrom-Json
    $firstSample = $history.buckets[0]
    $lastSample = $history.buckets[1]
    $firstSample.sampled_at = '2026-11-01T01:59:58.123-07:00'
    $lastSample.sampled_at = '2026-11-01T01:00:08.250-08:00'
    $history.recording_seconds = 10
    $history.buckets = @($firstSample, $null, $lastSample)
    [IO.File]::WriteAllText($gapHistory, ($history | ConvertTo-Json -Depth 8))
    $firstLocal = [DateTimeOffset]::Parse($firstSample.sampled_at).ToLocalTime().ToString('yyyy-MM-dd HH:mm:ss zzz')
    $lastLocal = [DateTimeOffset]::Parse($lastSample.sampled_at).ToLocalTime().ToString('yyyy-MM-dd HH:mm:ss zzz')

    Click-ProcessView 'Return to diagnostics overview'
    Click-ProcessView ('Open saved diagnostic' + [char]0x2026)
    $openHistory = Wait-OwnedDialog 'Open saved diagnostic'
    Enter-OpenDialogPath $openHistory $gapHistory
    $null = Wait-Until 'submit the saved process memory history' { [FixtureDialog]::ClickButton($openHistory, 1) }
    $null = Wait-Until 'offline history opens at the RSS peak with local time and coverage' {
        (Find-Element 'Saved SSH process memory history') -and
            (Find-Element "10 s${dot}2 of 3 samples${dot}Every 5 s") -and
            (Find-Element "RSS history${dot}Peak 8.0 MiB") -and (Find-Element "Sampled${dot}$lastLocal") -and
            (Find-Element '8.0 MiB') -and !(Find-Element 'Refresh process memory' $button) -and
            !(Find-Element 'Journal around selected memory sample' $button)
    }
    Select-NativeComboItem 'Process memory history sample' "+5 s${dot}No reading" -Close
    $null = Wait-Until 'selecting a gap clears the previous sample counters' {
        (Find-Element 'No reading was recorded for this sample.') -and !(Find-Element '8.0 MiB') -and
            !(Find-Element 'Journal around selected memory sample' $button)
    }
    Select-NativeComboItem 'Process memory history sample' "+0 s${dot}RSS 4.0 MiB" -Close
    $null = Wait-Until 'the initial sample retains its time and proportional memory' {
        (Find-Element "Sampled${dot}$firstLocal") -and (Find-Element '1.5 MiB')
    }
    Expand-ProcessView 'Cgroup usage by path'
    $null = Wait-Until 'group summary measures memory and preserves zero swap' {
        (Find-Element '/system.slice/test-worker.service') -and
            (Find-Element "Swap${dot}1 measured${dot}First 0 B at +0 s${dot}Peak 0 B at +0 s${dot}Last 0 B at +0 s")
    }

    Click-ProcessView 'Return to diagnostics overview'
    Click-ProcessView 'Reopen process memory with gap.json'
    $null = Wait-Until 'the memory recording reopens from Recent diagnostics' {
        (Find-Element 'Saved SSH process memory history') -and (Find-Element "Sampled${dot}$lastLocal")
    }
    $receipt = Control @('open-diagnostic','--window',"$windowId",'--kind','health-process-memory-history','--file',$recordedMemory)
    if ($receipt.kind -cne 'health-process-memory-history' -or $receipt.comparison -ne $false) {
        throw 'The control receipt did not identify a standalone memory history'
    }
    $null = Wait-Until 'the control request opens the original recording offline' {
        (Find-Element "5 s${dot}2 of 2 samples${dot}Every 5 s") -and (Find-Element '8.0 MiB')
    }
    $catalogPath = Join-Path $env:W11TERM_DATA_DIR 'recent-diagnostics.json'
    $waitForRecentHistory = {
        param([string]$Expected)
        $null = Wait-Until "one recent entry for $([IO.Path]::GetFileName($Expected)) at the top" {
            $catalog = Read-AtomicFixtureJson $catalogPath
            if (!$catalog) { return }
            $matching = @($catalog.entries | Where-Object {
                $_.kind -ceq 'health-process-memory-history' -and [FixtureDialog]::SameFile($Expected, $_.paths[0])
            })
            $recent = $catalog.entries | Where-Object { !$_.pinned } | Select-Object -First 1
            $matching.Count -eq 1 -and $recent.paths[0] -ceq $matching[0].paths[0]
        }
    }
    & $waitForRecentHistory $recordedMemory
    $openHistoryArgs = @('open-diagnostic','--window',"$windowId",'--kind','health-process-memory-history','--file')
    $null = Control ($openHistoryArgs + @($gapHistory))
    & $waitForRecentHistory $gapHistory
    $recordingAlias = if ($recordedMemory.StartsWith('\\?\')) { $recordedMemory.Substring(4) } else { '\\?\' + $recordedMemory }
    $null = Control ($openHistoryArgs + @($recordingAlias))
    & $waitForRecentHistory $recordedMemory

    # Earlier Diagnostics operations can evict this recording from the bounded Recent files list.
    $null = Control ($openHistoryArgs + @($uiMemoryHistory))
    & $waitForRecentHistory $uiMemoryHistory
    Click-ProcessView 'Return to diagnostics overview'
    Click-ProcessView 'Reopen GUI process memory recording.json'
    $null = Wait-Until 'the GUI recording reopens offline from Recent files' {
        (Find-Element 'Saved SSH process memory history') -and (Find-Element "RSS history${dot}Peak 8.0 MiB")
    }

    $afterHistoryPath = Join-Path $State 'process memory comparison after.json'
    $afterHistory = [IO.File]::ReadAllText($uiMemoryHistory) | ConvertFrom-Json
    $afterReading = $afterHistory.buckets[0].reading.Replace("VmRSS`t4096", "VmRSS`t9216")
    $afterHistory.buckets[0].reading = $afterReading.Replace("cgroup.memory.current`t15728640", "cgroup.memory.current`t17825792")
    $afterHistory.buckets[1].reading = $afterHistory.buckets[1].reading.Replace("VmRSS`t8192", "VmRSS`t6144")
    [IO.File]::WriteAllText($afterHistoryPath, ($afterHistory | ConvertTo-Json -Depth 8))
    Click-ProcessView 'Return to diagnostics overview'
    Invoke-NativeMenuAction 'More diagnostic file actions' ('Compare saved diagnostics' + [char]0x2026)
    foreach ($source in @(@{Title='Choose baseline diagnostic'; File=$gapHistory},
                          @{Title='Choose after SSH process memory history'; File=$afterHistoryPath})) {
        $historyPicker = Wait-OwnedDialog $source.Title
        Enter-OpenDialogPath $historyPicker $source.File
        $null = Wait-Until "submit $($source.Title)" { [FixtureDialog]::ClickButton($historyPicker, 1) }
    }
    $null = Wait-Until 'the paired histories distinguish higher peak RSS from lower ending RSS' {
        (Find-Element 'SSH process memory history comparison') -and
            (Find-Element "10 s${dot}2 of 3 samples${dot}Every 5 s") -and
            (Find-Element "5 s${dot}2 of 2 samples${dot}Every 5 s") -and
            (Find-Element "Before RSS history${dot}Peak 8.0 MiB") -and
            (Find-Element "After RSS history${dot}Peak 9.0 MiB") -and
            (Find-Element "Before 8.0 MiB at +10 s${dot}After 9.0 MiB at +0 s${dot}Change +1.0 MiB") -and
            (Find-Element "Before 8.0 MiB at +10 s${dot}After 6.0 MiB at +5 s${dot}Change ${minus}2.0 MiB")
    }
    Expand-ProcessView 'Compare cgroup usage by path'
    $null = Wait-Until 'matching groups show the measured change in usage' {
        (Find-Element '/system.slice/test-worker.service') -and
            (Find-Element "Before 15.0 MiB at +0 s${dot}After 17.0 MiB at +0 s${dot}Change +2.0 MiB")
    }
    Click-ProcessView 'Swap Before and After memory histories'
    $swappedPeak = "Before 9.0 MiB at +0 s${dot}After 8.0 MiB at +10 s${dot}Change ${minus}1.0 MiB"
    $null = Wait-Until 'swapping reverses the comparison and keeps the group section open' {
        (Find-Element $swappedPeak) -and
            (Find-Element "Before 17.0 MiB at +0 s${dot}After 15.0 MiB at +0 s${dot}Change ${minus}2.0 MiB")
    }
    Click-ProcessView 'Return to diagnostics overview'
    $arrow = [char]0x2192
    Click-ProcessView "Reopen comparison SSH process memory histories${dot}process memory comparison after.json $arrow process memory with gap.json"
    $null = Wait-Until 'Recent comparisons remembers the swapped history order' { Find-Element $swappedPeak }
    $historyPair = Control @('open-diagnostic','--window',"$windowId",'--kind','health-process-memory-history',
        '--file',$gapHistory,'--compare-with',$afterHistoryPath)
    if ($historyPair.kind -cne 'health-process-memory-history' -or !$historyPair.comparison) {
        throw 'The control receipt did not identify the history comparison'
    }
    $null = Wait-Until 'the control request compares the histories in supplied order' {
        (Find-Element "Before RSS history${dot}Peak 8.0 MiB") -and (Find-Element "After RSS history${dot}Peak 9.0 MiB")
    }
    Click-ProcessView 'Swap Before and After memory histories'
    $null = Wait-Until 'the archive will save the swapped order' { Find-Element $swappedPeak }
    $historyArchive = Join-Path $State 'portable memory history comparison.json'
    Click-ProcessView ('Save reopenable memory history comparison' + [char]0x2026)
    $historyArchiveDialog = Wait-OwnedDialog 'Save SSH process memory history comparison'
    $null = Wait-Until 'choose the history comparison archive path' {
        [FixtureDialog]::SetCommonDialogFilename($historyArchiveDialog, $historyArchive) -or
            [FixtureDialog]::SetTimestampedFilename($historyArchiveDialog, $historyArchive, 'ssh-process-memory-history-comparison.json')
    }
    $null = Wait-Until 'save the history comparison archive' { [FixtureDialog]::ClickButton($historyArchiveDialog, 1) }
    $null = Wait-Until 'the portable history comparison exists' { [IO.File]::Exists($historyArchive) }
    $packedHistory = [IO.File]::ReadAllText($historyArchive) | ConvertFrom-Json
    if ($packedHistory.kind -cne 'w11term-ssh-process-memory-history-comparison-archive' -or
        $packedHistory.before.name -cne 'process memory comparison after.json' -or
        $packedHistory.after.name -cne 'process memory with gap.json' -or
        $null -ne $packedHistory.after.history.buckets[1]) {
        throw 'The history comparison archive did not keep the displayed order or the sample gap'
    }
    foreach ($file in @($gapHistory, $afterHistoryPath)) { [IO.File]::Move($file, "$file.moved") }
    Click-ProcessView 'Return to diagnostics overview'
    Click-ProcessView 'Reopen portable memory history comparison.json'
    $null = Wait-Until 'the archive reopens offline after the recordings move' {
        (Find-Element $swappedPeak) -and (Find-Element 'process memory with gap.json') -and
            (Find-Element 'process memory comparison after.json')
    }
    Click-ProcessView 'Swap Before and After memory histories'
    $null = Wait-Until 'the archived histories can still swap' {
        (Find-Element "Before RSS history${dot}Peak 8.0 MiB") -and (Find-Element "After RSS history${dot}Peak 9.0 MiB")
    }
    $archiveReply = Control @('open-diagnostic','--window',"$windowId",'--kind','health-process-memory-history-comparison','--file',$historyArchive)
    if ($archiveReply.kind -cne 'health-process-memory-history-comparison' -or !$archiveReply.comparison) {
        throw 'The control reply did not recognize the history comparison archive'
    }
    $null = Wait-Until 'opening the archive restores its saved order' { Find-Element $swappedPeak }
    Assert-MemoryHistoryMarkdown $historyArchive 'process memory comparison after.json' 'process memory with gap.json' 'offline'
    $budget = & $Cli check-ssh-process-memory-histories $historyArchive --max-rss-last-increase-bytes 2097151 | ConvertFrom-Json
    if ($LASTEXITCODE -ne 2 -or $budget.outcome -cne 'exceeded' -or
        $budget.checks[0].observed_increase_bytes -ne 2097152 -or $budget.checks[0].after.sample.seconds -ne 10) {
        throw 'The budget check did not detect ending RSS growth in the portable comparison'
    }
    $partialPeak = & $Cli check-ssh-process-memory-histories $historyArchive --max-rss-peak-increase-bytes 0 | ConvertFrom-Json
    if ($LASTEXITCODE -ne 1 -or $partialPeak.outcome -cne 'inconclusive' -or
        $partialPeak.checks[0].reason -cne 'insufficient-peak-samples') {
        throw 'The budget check treated a partial peak as fully measured'
    }
    Test-MemoryHistoryBudgets $historyArchive $windowId
} catch {
    throw "$($_.Exception.Message)$([char]10)$($_.ScriptStackTrace)$([char]10)Visible text: $((Get-NativeTextLabels) -join ' | ')"
} finally {
    Close-FixtureApp $app
}
