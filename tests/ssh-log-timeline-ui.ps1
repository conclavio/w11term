[CmdletBinding()]
param([Parameter(Mandatory)][string]$Gui, [Parameter(Mandatory)][string]$Cli,
      [Parameter(Mandatory)][string]$State)
. (Join-Path $PSScriptRoot 'support/mixed-tab-layout.ps1')
. (Join-Path $PSScriptRoot 'support/analysis.ps1')
. (Join-Path $PSScriptRoot 'support/ssh-log-follow.ps1')
Add-Type -Path (Join-Path $PSScriptRoot 'support/save-dialog.cs')
$env:W11TERM_HEALTH_PICKER_SMOKE_DIR = $State
$env:W11TERM_EXPORT_SMOKE_DIR = $State
$dropFixture = Join-Path $State 'diagnostic-drop.json'
$env:W11TERM_TEST_DIAGNOSTIC_DROP = $dropFixture
$bundlePause = Join-Path $State 'pause-bundle'
$env:W11TERM_TEST_TIMELINE_BUNDLE_PAUSE = $bundlePause
$journal = Join-Path $State 'journal.txt'
$source = Join-Path $State 'application.txt'
$report = Join-Path $State 'incident.w11timeline'
$restoreParent = Join-Path $State 'native timeline imports'
$null = [IO.Directory]::CreateDirectory($restoreParent)
$env:W11TERM_TIMELINE_RESTORE_SMOKE_DIR = $restoreParent
$dash = [char]0x2013
$dot = [char]0xb7
$related = 'Open another source at this time' + [char]0x2026
$compareSources = 'Compare all sources at this time'
$journalChoice = "journal.txt ${dot} user@journal:22 ${dot} Source 1"
$anchor = Local-LogTimestamp '2026-11-01T10:30:12Z'
$actual = Local-LogTimestamp '2026-11-01T10:30:13Z'

function Click-Timeline([string]$Name) {
    $scroll = @{ scroll = $null }
    Invoke-Button (Wait-Until "enabled '$Name'" {
        $item = Find-Element $Name $button
        if (!$item -or !$item.Current.IsEnabled) { return }
        if ($item.Current.IsOffscreen) { Move-NativeControlIntoView $item $scroll }
        else { $item }
    })
}

function Write-TimelineField([string]$Name, [string[]]$Text) {
    $field = Wait-Until "editable '$Name'" {
        $item = Find-Element $Name ([System.Windows.Automation.ControlType]::Edit)
        if ($item -and $item.Current.IsEnabled) { $item }
    }
    $value = $field.GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern)
    foreach ($edit in $Text) { $value.SetValue($edit) }
}

$utf8 = [Text.UTF8Encoding]::new($false)
function Save-TimelineReport([string]$Path, [string]$Choice) {
    Invoke-NativeMenuAction 'Export SSH log timeline' $Choice
    $dialog = Wait-OwnedDialog 'Save SSH log timeline'
    $null = Wait-Until 'enter the timeline destination' {
        [FixtureDialog]::SetCommonDialogFilename($dialog, $Path) -or
            [FixtureDialog]::SetTimestampedFilename($dialog, $Path, 'ssh-log-timeline.w11timeline')
    }
    $null = Wait-Until 'accept the timeline destination' { [FixtureDialog]::ClickButton($dialog, 1) }
}

function Save-TimelineMarkdown([string]$Stem, [string]$Choice) {
    Invoke-NativeMenuAction 'Export SSH log timeline' $Choice
    $picker = Wait-OwnedDialog 'Export SSH log timeline as Markdown'
    $null = Wait-Until 'enter the Markdown destination' {
        [FixtureDialog]::SetCommonDialogFilename($picker, $Stem) -or
            [FixtureDialog]::SetTimestampedFilename($picker, $Stem, 'ssh-log-timeline.md')
    }
    $null = Wait-Until 'save the timeline Markdown' { [FixtureDialog]::ClickButton($picker, 1) }
    $path = "$Stem.md"
    $null = Wait-Until 'the timeline Markdown is written' { [IO.File]::Exists($path) }
    [IO.File]::ReadAllText($path)
}

function Locate-TimelineSource([int]$Index, [string]$Path) {
    Click-Timeline "Locate timeline source $Index"
    $picker = Wait-OwnedDialog 'Locate SSH log snapshot'
    Enter-OpenDialogPath $picker $Path
    $null = Wait-Until 'accept the candidate snapshot' { [FixtureDialog]::ClickButton($picker, 1) }
}

$extra = @(
    '2026-11-01T10:30:13Z error journal lowercase decoy',
    '2026-11-01T10:30:14Z ERROR journal continuation',
    '2026-11-01T10:30:15Z ERROR journal outside the bound'
)
[IO.File]::AppendAllText($journal, ($extra -join [char]10) + [char]10, $utf8)
$expression = '^2026-11-01T10:30:[0-9]{2}Z ERROR (journal|application)'
$searchArgs = @(
    'search-ssh-logs', $journal, $source, '--timeline', '--context', '1', '--limit', '13',
    '--regex', '--match-case', '--original-timestamps', '--from', '2026-11-01T10:30:00Z',
    '--before', '2026-11-01T10:30:15Z', '--output-file', $report, $expression
)
$saved = & $Cli @searchArgs | ConvertFrom-Json
if ($LASTEXITCODE -ne 0 -or !$saved.ok -or ![FixtureDialog]::SameFile($report, $saved.result.path)) {
    throw 'CLI did not save the timeline at the requested path'
}
$bookmarks = Join-Path $State 'source bookmarks.w11bookmarks'
$hasher = [Security.Cryptography.SHA256]::Create()
try {
    $snapshotHash = [BitConverter]::ToString($hasher.ComputeHash([IO.File]::ReadAllBytes($source)))
} finally {
    $hasher.Dispose()
}
$bookmarkData = [ordered]@{
    format = 'w11term-ssh-log-bookmarks'
    schema_version = 1
    snapshot_sha256 = $snapshotHash.Replace('-', '').ToLowerInvariant()
    bookmarks = @(
        @{line = 1; label = 'Review application context'},
        @{line = 2; label = 'Review application failure'}
    )
}
[IO.File]::WriteAllText($bookmarks, ($bookmarkData | ConvertTo-Json -Depth 4), $utf8)
$imported = & $Cli import-ssh-log-bookmarks $source $bookmarks | ConvertFrom-Json
if ($LASTEXITCODE -ne 0 -or !$imported.ok -or $imported.result.added -ne 2) {
    throw 'The bookmark fixture did not import into the source snapshot'
}
$app = Start-Process -FilePath $Gui -ArgumentList @('--open-health-log-timeline',('"' + $report + '"')) -WindowStyle Hidden -PassThru -RedirectStandardError (Join-Path $State 'gui.log')
try {
    $window = Wait-InputWindow
    $null = Wait-Until 'the offline timeline has two pages' {
        (Find-Element 'Saved SSH log timeline') -and (Find-Element "Entries 1${dash}12 of 13 saved")
    }
    $null = Wait-Until 'the control pipe' { Test-Path -LiteralPath (Get-ControlManifestPath $app.Id) }
    if ((Control @('list')).sessions.Count -ne 0) { throw 'Opening a timeline created a terminal session' }

    $filter = 'Filter timeline entries'
    $previousFilter = '^journal.txt'
    $tailWitness = 'timeline-tail-witness'
    $latestFilter = "^application.txt $tailWitness"
    Write-TimelineField $filter @($previousFilter, $latestFilter)
    $null = Wait-Until 'the latest filter finds a hit beyond the rendered excerpt and keeps its entry number' {
        $excerpt = Get-NativeTextLabels | Where-Object { $_.Contains('application failure') }
        (Find-Element "Matches 1${dash}1 of 1 ${dot} 13 saved") -and
            (Find-Element 'Inspect timeline entry 13' $button) -and
            $excerpt -and !($excerpt | Where-Object { $_.Contains($tailWitness) }) -and
            !(Find-Element 'Inspect timeline entry 1' $button)
    }
    $saveMatchingMarkdown = 'Save matching entries as Markdown' + [char]0x2026
    $filtered = Save-TimelineMarkdown (Join-Path $State 'filtered search handoff') $saveMatchingMarkdown
    $fullLine = 'application failure ' + ('x' * 192) + " $tailWitness"
    if (!$filtered.Contains($latestFilter) -or $filtered.Contains($previousFilter) -or
        !$filtered.Contains('1 of 13 saved entries') -or !$filtered.Contains('**Entry 13**') -or
        !$filtered.Contains('**Source 2**') -or !$filtered.Contains($fullLine) -or
        $filtered.Contains('**Source 1**') -or $filtered.Contains('journal.txt') -or
        $filtered.Contains('## Saved context') -or $filtered.Contains('retry detail')) {
        throw 'The filtered export did not preserve the latest query and its full matching line'
    }
    Click-Timeline 'Inspect timeline entry 13'
    Click-Timeline 'Measure from this timeline event'
    Select-NativeComboItem 'Timeline time window' ([string][char]0xb1 + '5 s')
    Write-TimelineField $filter @($previousFilter)
    $null = Wait-Until 'the journal window ends just before the filtered application reference' {
        (Find-Element "Matches 1${dash}5 of 5 ${dot} 13 saved") -and
            (Find-Element 'Inspect timeline entry 8' $button) -and !(Find-Element 'Inspect timeline entry 13' $button)
    }
    $timed = Save-TimelineMarkdown (Join-Path $State 'nearby journal') $saveMatchingMarkdown
    if (!$timed.Contains('Within 5 s of event 13') -or !$timed.Contains($previousFilter) -or
        !$timed.Contains('5 of 13 saved entries') -or !$timed.Contains('**Entry 8**') -or
        !$timed.Contains('**Entry 12**') -or $timed.Contains('**Entry 7**') -or
        $timed.Contains('**Source 2**') -or $timed.Contains('application.txt') -or
        $timed.Contains('application failure') -or $timed.Contains('## Saved context')) {
        throw 'The timed export lost a boundary or included a hidden source'
    }
    Click-Timeline 'Clear timeline time reference'
    Write-TimelineField $filter @($latestFilter)
    $null = Wait-Until 'the original application filter works after clearing the clock' {
        (Find-Element "Matches 1${dash}1 of 1 ${dot} 13 saved") -and (Find-Element 'Inspect timeline entry 13' $button)
    }
    Click-Timeline 'Inspect timeline entry 13'
    Invoke-Button (Get-ScrollableMenuAction $related $compareSources)
    $null = Wait-Until 'the comparison places both captured sources beside the selected time' {
        (Find-Element 'SSH log source comparison') -and
            (Find-Element "Timeline entry 13 ${dot} $anchor") -and
            (Find-Element "$actual ${dot} +1000 ms ${dot} Line 53") -and
            (Find-Element "$anchor ${dot} +0 ms ${dot} Line 2")
    }
    $frozenJournal = Join-Path $State 'journal moved during comparison.txt'
    Move-Item -LiteralPath $journal -Destination $frozenJournal
    try {
        $saveComparison = 'Export SSH log source comparison as Markdown'
        Click-Timeline $saveComparison
        $dialog = Wait-OwnedDialog $saveComparison
        $comparisonStem = Join-Path $State 'source comparison handoff'
        $null = Wait-Until 'enter the comparison Markdown destination' {
            [FixtureDialog]::SetCommonDialogFilename($dialog, $comparisonStem) -or
                [FixtureDialog]::SetTimestampedFilename($dialog, $comparisonStem, 'ssh-log-source-comparison.md')
        }
        $null = Wait-Until 'save the already-computed source comparison' { [FixtureDialog]::ClickButton($dialog, 1) }
        $markdown = Wait-Until 'the comparison handoff is written after the source moved' {
            if ([IO.File]::Exists("$comparisonStem.md")) { [IO.File]::ReadAllText("$comparisonStem.md") }
        }
        if (!$markdown.StartsWith('# SSH log source comparison') -or !$markdown.Contains('**Timeline entry 13**') -or
            !$markdown.Contains('Line 53') -or !$markdown.Contains('+1000 ms') -or !$markdown.Contains('lowercase decoy') -or
            !$markdown.Contains('application failure') -or $markdown.Contains($State)) {
            throw 'The exported comparison did not preserve both verified sources without their local paths'
        }
        Click-Timeline 'Open matched line in source 1'
        $null = Wait-Until 'the comparison opens the exact verified log line after a rename' {
            (Find-Element 'Opened at line 53') -and
                (Find-Element "Timeline entry time $anchor") -and
                (Find-Element "Opened at timestamp $actual") -and
                (Read-DisplayedHealthLog $window) -like '*lowercase decoy*'
        }
        Click-Timeline 'Return to SSH log source comparison'
        $null = Wait-Until 'return restores the same comparison' {
            (Find-Element 'SSH log source comparison') -and (Find-Element 'Open matched line in source 1' $button)
        }
    } finally {
        Move-Item -LiteralPath $frozenJournal -Destination $journal
    }
    Click-Timeline 'Return to SSH log timeline'
    $null = Wait-Until 'return from comparison restores the active timeline filter and hit' {
        (Find-Element "Matches 1${dash}1 of 1 ${dot} 13 saved") -and
            (Find-Element 'Open original log line' $button)
    }
    Write-TimelineField $filter '^application.txt !failure'
    $null = Wait-Until 'excluded text removes the remaining hit' {
        (Find-Element 'No matching timeline entries') -and !(Find-Element 'Inspect timeline entry 13' $button)
    }
    Write-TimelineField $filter ''
    $null = Wait-Until 'clearing restores the first saved page' {
        (Find-Element "Entries 1${dash}12 of 13 saved") -and (Find-Element 'Inspect timeline entry 1' $button)
    }

    function Save-TimelineBundle([string]$Stem, [switch]$IncludeBookmarks) {
        Invoke-NativeMenuAction 'Export SSH log timeline' ('Save portable bundle' + [char]0x2026)
        $saveBundle = Wait-OwnedDialog 'Save portable SSH log timeline'
        $option = 'Include saved bookmarks'
        $null = Wait-Until 'bookmarks start unchecked on the save dialog' {
            [FixtureDialog]::CheckButtonState($saveBundle, $option) -eq 0
        }
        if ($IncludeBookmarks) {
            $null = Wait-Until 'include the bookmarked entries in the bundle' {
                [FixtureDialog]::SetCheckButton($saveBundle, $option)
            }
        }
        $null = Wait-Until 'enter the portable timeline destination' {
            [FixtureDialog]::SetCommonDialogFilename($saveBundle, $Stem) -or
                [FixtureDialog]::SetTimestampedFilename($saveBundle, $Stem, 'ssh-log-timeline.w11timelinebundle')
        }
        $null = Wait-Until 'save the portable timeline' { [FixtureDialog]::ClickButton($saveBundle, 1) }
    }
    $cancelSaveFolder = Join-Path $State 'canceled save output'
    $null = [IO.Directory]::CreateDirectory($cancelSaveFolder)
    [IO.File]::WriteAllText($bundlePause, 'pause', $utf8)
    Save-TimelineBundle (Join-Path $cancelSaveFolder 'canceled')
    $null = Wait-Until 'bundle save reports copying progress' {
        @(Get-NativeTextLabels) -like 'Saving portable SSH log timeline*Copying 0%'
    }
    Click-Timeline 'Cancel portable timeline save'
    $null = Wait-Until 'the canceled bundle save finishes' {
        Find-Element 'Portable timeline save canceled' $button
    }
    [IO.File]::Delete($bundlePause)
    if (@([IO.Directory]::GetFileSystemEntries($cancelSaveFolder)).Count -ne 0) {
        throw 'A canceled bundle save left an output or staging file'
    }

    $bundlePath = Join-Path $State 'incident.w11timelinebundle'
    Save-TimelineBundle (Join-Path $State 'incident') -IncludeBookmarks
    $null = Wait-Until 'the GUI publishes the bundle with its default extension' {
        [IO.File]::Exists($bundlePath)
    }

    $cliFolder = Join-Path $State 'CLI timeline restore'
    $cliRestored = & $Cli unpack-ssh-log-timeline $bundlePath --output-dir $cliFolder | ConvertFrom-Json
    if ($LASTEXITCODE -ne 0 -or !$cliRestored.ok -or ![IO.File]::Exists($cliRestored.result.report)) {
        throw 'The CLI could not open a bundle saved by Diagnostics'
    }
    $restoredMarks = @($cliRestored.result.bookmark_files)
    if ($restoredMarks.Count -ne 1 -or $restoredMarks[0].bookmark_count -ne 2 -or
        ![FixtureDialog]::SameFile($restoredMarks[0].snapshot, (Join-Path $cliFolder 'snapshot-02.txt'))) {
        throw 'The bundle did not associate its bookmark file with the SFTP snapshot'
    }
    $restoredFile = [IO.File]::ReadAllText($restoredMarks[0].path) | ConvertFrom-Json
    if ($restoredFile.bookmarks[1].label -cne 'Review application failure' -or $restoredFile.bookmarks[1].line -ne 2) {
        throw 'The bundled bookmark lost its original line or label'
    }

    Click-Timeline 'Next timeline page'
    $null = Wait-Until 'the last hit is on page two' { Find-Element "Entries 13${dash}13 of 13 saved" }
    Click-Timeline 'Inspect timeline entry 13'
    $null = Wait-Until 'the SFTP hit shows its captured context' {
        (Read-NativeDocumentText (Find-Element 'Timeline source context')) -like '*untimestamped source context*application failure*retry detail*'
    }
    Invoke-Button (Get-ScrollableMenuAction $related $journalChoice)
    $null = Wait-Until 'the other source opens at the nearest following time, including entries outside the search' {
        (Find-Element 'Opened at line 53') -and
            (Find-Element "Timeline entry time $anchor") -and
            (Find-Element "Opened at timestamp $actual") -and
            (Read-DisplayedHealthLog $window) -like '*53  *lowercase decoy*'
    }
    $correlated = & $Cli correlate-ssh-log-timeline $report --entry 13 | ConvertFrom-Json
    $journalResult = $correlated.result.sources[0]
    if ($LASTEXITCODE -ne 0 -or !$correlated.ok -or $correlated.result.anchor.timestamp -cne $anchor -or
        $journalResult.line -ne 53 -or $journalResult.timestamp -cne $actual -or $journalResult.delta_ms -ne 1000) {
        throw 'The CLI resolved a different captured line or timestamp than the Windows timeline viewer'
    }
    Click-Timeline 'Return to SSH log timeline'
    $null = Wait-Until 'return from a related source restores the active hit' {
        (Find-Element "Entries 13${dash}13 of 13 saved") -and (Find-Element 'Open original log line' $button)
    }

    $originalJournal = [IO.File]::ReadAllText($journal)
    try {
        [IO.File]::WriteAllText($journal, $originalJournal.Replace('ERROR journal 0', 'ERROR different'), $utf8)
        Invoke-Button (Get-ScrollableMenuAction $related $journalChoice)
        $null = Wait-Until 'a snapshot with a changed recorded hit is rejected' {
            @(Get-NativeTextLabels) -like '*does not match the saved entry at line 41*'
        }
        Click-Timeline 'Return to SSH log timeline'
        Invoke-Button (Get-ScrollableMenuAction $related $compareSources)
        $null = Wait-Until 'the comparison keeps a verified match beside an unavailable source' {
            (@(Get-NativeTextLabels) -like 'Source unavailable*does not match the saved entry at line 41*') -and
                (Find-Element 'Open matched line in source 2' $button)
        }
        Click-Timeline 'Return to SSH log timeline'
    } finally {
        [IO.File]::WriteAllText($journal, $originalJournal, $utf8)
    }
    Click-Timeline 'Open original log line'
    $null = Wait-Until 'the original SFTP log opens at line two' {
        (Find-Element 'Saved SSH log snapshot') -and (Find-Element 'Opened at line 2') -and
            (Read-DisplayedHealthLog $window) -like '*application failure*'
    }
    Click-Timeline 'Return to SSH log timeline'
    $null = Wait-Until 'return restores the same page and selected hit' {
        (Find-Element "Entries 13${dash}13 of 13 saved") -and (Find-Element 'Open original log line' $button)
    }
    Click-Timeline 'Measure from this timeline event'
    $clock = 'Go to timeline time reference'
    $null = Wait-Until 'the reference is the selected application entry' {
        (Find-Element $clock $button).Current.IsEnabled -and (Find-Element '0 s')
    }
    Click-Timeline 'Edit SSH log search'
    $query = Wait-Until 'edit the query stored by the CLI' {
        Find-Element 'SSH log search text' ([System.Windows.Automation.ControlType]::Edit)
    }
    if ($query.GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern).Current.Value -cne $expression) {
        throw 'Missing saved search expression'
    }
    $whole = Wait-Until 'timeline whole word checkbox' { Find-Element 'Whole word' ([System.Windows.Automation.ControlType]::CheckBox) }
    $whole.GetCurrentPattern([System.Windows.Automation.TogglePattern]::Pattern).Toggle()
    Write-TimelineField 'SSH log search text' 'journal 1'
    Click-Timeline 'Saved searches'
    Click-Timeline ('Save current' + [char]0x2026)
    Write-TimelineField 'Saved search name' 'Journal code'
    Click-Timeline 'Save search'
    $null = Wait-Until 'saved timeline query' { Find-Element 'Use saved search Journal code' $button }
    Click-Timeline 'Close saved searches'
    Write-TimelineField 'SSH log search text' 'absent'
    $whole = Wait-Until 'clear whole words before loading' { Find-Element 'Whole word' ([System.Windows.Automation.ControlType]::CheckBox) }
    $whole.GetCurrentPattern([System.Windows.Automation.TogglePattern]::Pattern).Toggle()
    Click-Timeline 'Saved searches'
    Click-Timeline 'Use saved search Journal code'
    $null = Wait-Until 'the library loads all flags without launching a search' {
        $option = Find-Element 'Whole word' ([System.Windows.Automation.ControlType]::CheckBox)
        $option -and $option.GetCurrentPattern([System.Windows.Automation.TogglePattern]::Pattern).Current.ToggleState -eq [System.Windows.Automation.ToggleState]::On -and
            (Find-Element 'Search SSH logs' $button)
    }
    Click-Timeline 'Search SSH logs'
    $null = Wait-Until 'fresh run skips journal 10 and 11 and starts at the beginning' {
        (Find-Element "Entries 1$($dash)1") -and
            (Find-Element "Regex $dot Whole word $dot Match case $dot journal 1")
    }
    Click-Timeline 'Return to saved SSH log timeline'
    $null = Wait-Until 'the original page, selected hit and clock survived a new search' {
        (Find-Element "Entries 13$($dash)13 of 13 saved") -and (Find-Element 'Open original log line' $button) -and (Find-Element '0 s')
    }
    Click-Timeline 'Continue SSH log search'
    $null = Wait-Until 'the continuation respects the saved filters and advances past the saved hits' {
        (Find-Element ("Entries 14{0}14" -f $dash)) -and
            (Find-Element '+2 s') -and (Find-Element $clock $button) -and
            !(Find-Element $clock $button).Current.IsEnabled -and
            (Find-Element ("14 matching entries {0} 2 source files {0} 0 failed" -f $dot))
    }
    Click-Timeline 'Inspect timeline entry 14'
    $null = Wait-Until 'the continuation uses the saved timestamp and context options' {
        $context = Read-NativeDocumentText (Find-Element 'Timeline source context')
        $context -like '*lowercase decoy*2026-11-01T10:30:14Z ERROR journal continuation*outside the bound*' -and
            $context -notlike '*ERROR journal 11*'
    }
    Invoke-Button (Get-ScrollableMenuAction $related "application.txt ${dot} user@app:22 ${dot} Source 2")
    $null = Wait-Until 'a related snapshot with no later entry reports its coverage' {
        @(Get-NativeTextLabels) -like '*No timestamped entry at or after*Latest captured timestamp*'
    }
    Click-Timeline 'Return to SSH log timeline'
    Invoke-Button (Get-ScrollableMenuAction $related $compareSources)
    $null = Wait-Until 'the comparison shows the latest time for a source with no later entry' {
        (Find-Element "No later entry ${dot} Latest captured time $anchor") -and
            (Find-Element 'Open matched line in source 1' $button)
    }
    Click-Timeline 'Return to SSH log timeline'
    Click-Timeline 'Previous timeline page'
    $null = Wait-Until 'previous restores the saved page and its selected hit' {
        (Find-Element $clock $button).Current.IsEnabled -and (Find-Element '0 s') -and
        (Find-Element "Entries 13$($dash)13 of 13 saved") -and (Find-Element 'Open original log line' $button)
    }
    Click-Timeline 'Clear timeline time reference'

    $original = [IO.File]::ReadAllText($source)
    [IO.File]::WriteAllText($source, $original.Replace('10:30:12Z', '10:30:13Z'), [Text.UTF8Encoding]::new($false))
    Click-Timeline 'Open original log line'
    $null = Wait-Until 'a replaced entry is rejected' { Find-Element 'The source entry no longer matches the timeline timestamp' }
    Click-Timeline 'Return to SSH log timeline'
    Click-Timeline 'Continue SSH log search'
    $null = Wait-Until 'a moved anchor timestamp prevents resuming against the altered snapshot' {
        @(Get-NativeTextLabels) -like '*The original snapshot no longer contains the timeline entry at this position*'
    }
    Click-Timeline 'Return to saved SSH log timeline'
    $null = Wait-Until 'saved context remains available after the failed resume' {
        (Read-NativeDocumentText (Find-Element 'Timeline source context')) -like '*application failure*'
    }

    $relocated = Join-Path $State 'relocated-original-app'
    $wrong = Join-Path $State 'wrong-original-app'
    [IO.File]::WriteAllText($source, $original, $utf8)
    Move-Item -LiteralPath $source -Destination $relocated
    [IO.File]::WriteAllText($wrong, $original.Replace('application failure', 'different application failure'), $utf8)
    $diagnosticsWindow = (Control @('list-windows')).windows[0].window_id
    $null = Control @('open-diagnostic','--window',"$diagnosticsWindow",'--kind','health-log-timeline','--file',$report)
    Click-Timeline 'Next timeline page'
    Click-Timeline 'Inspect timeline entry 13'
    $null = Wait-Until 'the saved timeline opens and shows captured context after its source moved' {
        (Find-Element 'Saved SSH log timeline') -and
            (Read-NativeDocumentText (Find-Element 'Timeline source context')) -like '*application failure*retry detail*'
    }
    Click-Timeline 'Open original log line'
    $null = Wait-Until 'an unavailable original points back to local source relinking' {
        Get-NativeTextLabels | Where-Object { $_ -like '*The saved timeline file is unavailable as a local file. Locate and relink the snapshot.*' }
    }
    Click-Timeline 'Return to SSH log timeline'
    $expander = Wait-Until 'the timeline source list' { Find-Element 'Timeline sources' }
    $expander.GetCurrentPattern([System.Windows.Automation.ExpandCollapsePattern]::Pattern).Expand()
    Locate-TimelineSource 2 $wrong
    $null = Wait-Until 'a different message at the same timestamp is rejected' {
        try {
            @(Get-NativeTextLabels) -like '*The chosen snapshot does not match the saved entry at line 2*'
        } catch {
            if (!(Test-RetiredNativeProvider $_)) { throw }
        }
    }
    Write-TimelineField $filter '^relocated-original-app'
    $null = Wait-Until 'the new filename does not match before relinking' { Find-Element 'No matching timeline entries' }
    Locate-TimelineSource 2 $relocated
    $null = Wait-Until 'the active filter sees the relinked snapshot name' {
        # The picker can close while WinUI replaces the filtered list. Read
        # both assertions again on the next poll without reopening the picker.
        try {
            (Find-Element 'Inspect timeline entry 13' $button) -and
                (@(Get-NativeTextLabels) -like '*SSH log snapshot linked*relocated-original-app')
        } catch {
            if (!(Test-RetiredNativeProvider $_)) { throw }
        }
    }
    Click-Timeline 'Inspect timeline entry 13'
    Click-Timeline 'Open original log line'
    $null = Wait-Until 'original line navigation works with the replacement' {
        !(Test-Path -LiteralPath $source) -and (Find-Element 'Opened at line 2') -and
            (Read-DisplayedHealthLog $window) -like '*application failure*'
    }
    Click-Timeline 'Return to SSH log timeline'
    $relinkedReport = Join-Path $State 'relinked-incident.w11timeline'
    $originalBytes = [Convert]::ToBase64String([IO.File]::ReadAllBytes($report))
    Save-TimelineReport $relinkedReport ('Save relinked copy' + [char]0x2026)
    $null = Wait-Until 'the relinked copy is saved' { [IO.File]::Exists($relinkedReport) }
    $relinked = ([IO.File]::ReadAllText($relinkedReport) | ConvertFrom-Json).result
    if (![FixtureDialog]::SameFile($relocated, $relinked.files[1].path) -or
        ![FixtureDialog]::SameFile($relocated, $relinked.timeline[12].path) -or
        [Convert]::ToBase64String([IO.File]::ReadAllBytes($report)) -cne $originalBytes) {
        throw 'The saved copy did not consistently relink the source and its hit'
    }
    Click-Timeline 'Return to diagnostics overview'
    Click-Timeline ('Open saved diagnostic' + [char]0x2026)
    $picker = Wait-OwnedDialog 'Open saved diagnostic'
    Enter-OpenDialogPath $picker $relinkedReport
    $null = Wait-Until 'open the relinked copy' { [FixtureDialog]::ClickButton($picker, 1) }
    Click-Timeline 'Continue SSH log search'
    $null = Wait-Until 'the saved copy resumes using the relocated snapshot' {
        (Find-Element ("Entries 14{0}14" -f $dash)) -and
            (Find-Element ("14 matching entries {0} 2 source files {0} 0 failed" -f $dot))
    }
    Click-Timeline 'Return to saved SSH log timeline'

    Click-Timeline 'Return to diagnostics overview'
    Click-Timeline ('Open saved diagnostic' + [char]0x2026)
    $picker = Wait-OwnedDialog 'Open saved diagnostic'
    $null = Wait-Until 'choose the timeline from the picker' {
        [FixtureDialog]::SetCommonDialogFilename($picker, $report) -or [FixtureDialog]::SetFilename($picker, $report, '')
    }
    $null = Wait-Until 'open the picked report' { [FixtureDialog]::ClickButton($picker, 1) }
    $null = Wait-Until 'the diagnostic picker reopens the timeline' {
        (Find-Element 'Saved SSH log timeline') -and (Find-Element "Entries 1${dash}12 of 13 saved")
    }
    # Exercise the search workflow with two log types and enough hits to cross a scan batch.
    [IO.File]::WriteAllText($source, $original, $utf8)
    foreach ($second in 0..36) {
        [IO.File]::AppendAllText($journal, ("2026-11-01T10:29:{0:00}Z ERROR journal extra {0}" -f $second) + [char]10, $utf8)
    }
    [IO.File]::AppendAllText($journal, "2026-11-01T10:30:13Z ERROR journal excluded" + [char]10, $utf8)
    Copy-Item -LiteralPath $journal -Destination (Join-Path $State 'timeline-journal')
    Copy-Item -LiteralPath $source -Destination (Join-Path $State 'timeline-application')
    [IO.File]::WriteAllText((Join-Path $State 'timeline-invalid'), 'Not an SSH snapshot', $utf8)

    Click-Timeline 'Return to diagnostics overview'
    Invoke-NativeMenuAction 'More diagnostic file actions' ('Search saved SSH logs' + [char]0x2026)
    $picker = Wait-OwnedDialog 'Choose saved SSH log snapshots'
    Select-DialogItem $picker 'timeline-journal' -IncludeOffscreen
    Select-DialogItem $picker 'timeline-application' -Add -IncludeOffscreen
    Select-DialogItem $picker 'timeline-invalid' -Add -IncludeOffscreen
    $null = Wait-Until 'open the picked snapshots' { [FixtureDialog]::ClickButton($picker, 1) }
    $null = Wait-Until 'the search form has all three files' { Find-Element '3 selected snapshots' }

    $regex = Wait-Until 'the regex option' { Find-Element 'Regex' ([System.Windows.Automation.ControlType]::CheckBox) }
    $regex.GetCurrentPattern([System.Windows.Automation.TogglePattern]::Pattern).Toggle()
    Write-TimelineField 'SSH log search text' '^.*ERROR (journal|application)'
    Write-TimelineField 'From time' 'not a date'
    Click-Timeline 'Search SSH logs'
    $null = Wait-Until 'the rejected bound stays in the editor' {
        @(Get-NativeTextLabels) -like 'Invalid From time*'
    }
    Write-TimelineField 'From time' '2026-11-01T10:29:00Z'
    Write-TimelineField 'Before time' '2026-11-01T10:30:13Z'
    Click-Timeline 'Search SSH logs'
    $null = Wait-Until 'the first result page counts hits across both sources and reports the failed file' {
        (Find-Element "Entries 1$($dash)12") -and (@(Get-NativeTextLabels) -like '50 matching entries*1 failed')
    }
    $bundleAction = 'Save portable bundle' + [char]0x2026
    $unavailableBundle = Get-NativeMenuAction 'Export SSH log timeline' $bundleAction -AllowDisabled
    if ($unavailableBundle.Current.IsEnabled) {
        throw 'A search with an invalid source offered a complete bundle'
    }
    Close-NativeMenu $bundleAction
    foreach ($page in 2..5) {
        Click-Timeline 'Next timeline page'
        $first = ($page - 1) * 12 + 1
        $last = [Math]::Min($page * 12, 50)
        $null = Wait-Until "search result page $page" { Find-Element "Entries $first$dash$last" }
    }

    Click-Timeline 'Inspect timeline entry 50'
    $null = Wait-Until 'the final search hit exposes its local source context' {
        (Read-NativeDocumentText (Find-Element 'Timeline source context')) -like '*untimestamped source context*application failure*retry detail*'
    }
    Click-Timeline 'Open original log line'
    $null = Wait-Until 'a direct search opens the original line' {
        (Find-Element 'Opened at line 2') -and (Read-DisplayedHealthLog $window) -like '*application failure*'
    }
    Click-Timeline 'Return to SSH log timeline'
    $null = Wait-Until 'return restores the direct search result' {
        (Find-Element "Entries 49$($dash)50") -and (Find-Element 'Open original log line' $button)
    }
    $localReport = Join-Path $State 'search-results.w11timeline'
    $saveLastBatch = "Save entries 49$($dash)50" + [char]0x2026
    Save-TimelineReport (Join-Path $State 'search-results') $saveLastBatch
    $null = Wait-Until 'the timeline is saved with its default extension' { [IO.File]::Exists($localReport) }
    $originalReport = [Convert]::ToBase64String([IO.File]::ReadAllBytes($localReport))
    $export = [IO.File]::ReadAllText($localReport) | ConvertFrom-Json
    $payload = $export.result
    $application = @($payload.files | Where-Object { $_.source -eq 'SFTP log /var/log/app.log' })
    if ($export.ok -or $payload.format -ne 'w11term-ssh-log-timeline-v1' -or
        $payload.query -cne '^.*ERROR (journal|application)' -or
        $payload.failed_files -ne 1 -or $payload.match_count -ne 2 -or
        $payload.timeline.Count -ne 2 -or $payload.timeline[1].line -ne 2 -or
        $payload.timeline[1].text -notlike '*application failure*' -or
        $application.Count -ne 1 -or $application[0].retained_lines -ne 3 -or
        $application[0].time_window.untimestamped_lines -ne 2 -or
        @($application[0].context[0].lines | Where-Object { $_.text -eq 'retry detail' }).Count -ne 1) {
        throw "Unexpected timeline export $([IO.File]::ReadAllText($localReport))"
    }
    Save-TimelineReport (Join-Path $State 'search-results') $saveLastBatch
    $exportStatus = [System.Windows.Automation.PropertyCondition]::new(
        [System.Windows.Automation.AutomationElement]::AutomationIdProperty, 'text-export-status')
    $null = Wait-Until 'saving again reports that the existing report was kept' {
        $root = [System.Windows.Automation.AutomationElement]::FromHandle($window)
        $item = $root.FindFirst([System.Windows.Automation.TreeScope]::Descendants, $exportStatus)
        $item -and $item.Current.Name.StartsWith('Could not save SSH log timeline.')
    }
    if ([Convert]::ToBase64String([IO.File]::ReadAllBytes($localReport)) -cne $originalReport) {
        throw 'Saving the timeline replaced an existing report'
    }

    Click-Timeline 'Previous timeline page'
    $null = Wait-Until 'travel back across the scan boundary' { Find-Element "Entries 37$($dash)48" }
    Click-Timeline 'Edit SSH log search'
    $search = Wait-Until 'the edited search retains its previous input' {
        Find-Element 'SSH log search text' ([System.Windows.Automation.ControlType]::Edit)
    }
    if ($search.GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern).Current.Value -cne '^.*ERROR (journal|application)') {
        throw 'Editing the search lost its text'
    }
    Move-Item -LiteralPath (Join-Path $State 'timeline-application') -Destination (Join-Path $State 'moved-application')
    Click-Timeline 'Return to diagnostics overview'
    Click-Timeline ('Open saved diagnostic' + [char]0x2026)
    $picker = Wait-OwnedDialog 'Open saved diagnostic'
    Enter-OpenDialogPath $picker $localReport
    $null = Wait-Until 'reopen the GUI-written report' { [FixtureDialog]::ClickButton($picker, 1) }
    $null = Wait-Until 'the GUI-written report opens as a two-entry timeline' {
        Find-Element ("Entries 49{0}50 {1} 2 saved" -f $dash, $dot)
    }
    Click-Timeline 'Inspect timeline entry 50'
    $null = Wait-Until 'saved context remains available after moving the source' {
        (Read-NativeDocumentText (Find-Element 'Timeline source context')) -like '*untimestamped source context*application failure*retry detail*'
    }
    function Choose-TimelineRestoreFolder {
        $folderPicker = Wait-OwnedDialog 'Choose a folder for the SSH log timeline'
        $null = Wait-Until 'restore under the chosen folder' { [FixtureDialog]::ClickButton($folderPicker, 1) }
    }

    function Open-TimelineBundle([string]$Path) {
        Click-Timeline ('Open saved diagnostic' + [char]0x2026)
        $picker = Wait-OwnedDialog 'Open saved diagnostic'
        Enter-OpenDialogPath $picker $Path
        $null = Wait-Until 'open the portable bundle from Diagnostics' { [FixtureDialog]::ClickButton($picker, 1) }
        Choose-TimelineRestoreFolder
    }

    Click-Timeline 'Return to diagnostics overview'
    [IO.File]::WriteAllText($bundlePause, 'pause', $utf8)
    Open-TimelineBundle $bundlePath
    $null = Wait-Until 'bundle restore reports copying progress' {
        @(Get-NativeTextLabels) -like 'Restoring portable SSH log timeline*Copying 0%'
    }
    Click-Timeline 'Cancel portable timeline restore'
    $null = Wait-Until 'the canceled bundle restore finishes' {
        Find-Element 'Portable timeline restore canceled'
    }
    [IO.File]::Delete($bundlePause)
    if (@([IO.Directory]::GetFileSystemEntries($restoreParent)).Count -ne 0) {
        throw 'A canceled bundle restore left output or a staging folder'
    }

    $corruptPath = Join-Path $State 'corrupt.w11timelinebundle'
    $corrupt = [IO.File]::ReadAllBytes($bundlePath)
    $corrupt[$corrupt.Length - 1] = $corrupt[$corrupt.Length - 1] -bxor 1
    [IO.File]::WriteAllBytes($corruptPath, $corrupt)
    [IO.File]::WriteAllText($dropFixture, (ConvertTo-Json -InputObject @($corruptPath) -Compress), $utf8)
    Click-Timeline 'Drop fixture diagnostic'
    Choose-TimelineRestoreFolder
    $null = Wait-Until 'a dropped damaged bundle reports its checksum error' {
        @(Get-NativeTextLabels) -like '*timeline bundle checksum does not match*'
    }
    if (@([IO.Directory]::GetFileSystemEntries($restoreParent)).Count -ne 0) {
        throw 'Failed bundle import left files under the selected folder'
    }

    $catalogFolder = Join-Path $env:W11TERM_DATA_DIR 'ssh-log-bookmarks'
    [IO.File]::Delete((Join-Path $catalogFolder ($bookmarkData.snapshot_sha256 + '.json')))
    $bookmarkData.bookmarks = @(@{line = 2; label = 'My local label'})
    $local = Join-Path $State 'local bookmark.w11bookmarks'
    [IO.File]::WriteAllText($local, ($bookmarkData | ConvertTo-Json -Depth 4), $utf8)
    $localImport = & $Cli import-ssh-log-bookmarks (Join-Path $cliFolder 'snapshot-02.txt') $local | ConvertFrom-Json
    if ($LASTEXITCODE -ne 0 -or !$localImport.ok -or $localImport.result.added -ne 1) {
        throw 'The recipient label did not seed the local bookmark store'
    }

    Open-TimelineBundle $bundlePath
    $null = Wait-Until 'the restored timeline reopens' { Find-Element 'Saved SSH log timeline' }
    $folders = @([IO.Directory]::GetDirectories($restoreParent, 'ssh-log-timeline-*'))
    if ($folders.Count -ne 1 -or ![IO.File]::Exists((Join-Path $folders[0] 'timeline.w11timeline')) -or
        ![IO.File]::Exists((Join-Path $folders[0] 'snapshot-02.txt')) -or
        ![IO.File]::Exists((Join-Path $folders[0] 'snapshot-02.w11bookmarks'))) {
        throw 'Diagnostics did not publish the report, snapshots, and bookmarks under the selected folder'
    }
    Set-NativeExpansion 'Timeline sources' $true
    $null = Wait-Until 'only the source accompanied by a bookmark file offers import' {
        (Find-Element 'Import bookmarks for timeline source 2' $button) -and
            !(Find-Element 'Import bookmarks for timeline source 1' $button)
    }

    $restoredSidecar = Join-Path $folders[0] 'snapshot-02.w11bookmarks'
    $originalSidecar = [IO.File]::ReadAllText($restoredSidecar)
    $mismatch = $originalSidecar | ConvertFrom-Json
    $mismatch.snapshot_sha256 = '0' * 64
    [IO.File]::WriteAllText($restoredSidecar, ($mismatch | ConvertTo-Json -Depth 4), $utf8)
    Click-Timeline 'Import bookmarks for timeline source 2'
    $null = Wait-Until 'direct import rejects a sidecar replaced after restore' {
        (Get-NativeTextLabels) -match 'The bookmark file belongs to a different SSH log snapshot'
    }
    $listed = & $Cli list-ssh-log-bookmarks (Join-Path $folders[0] 'snapshot-02.txt') | ConvertFrom-Json
    if ($LASTEXITCODE -ne 0 -or !$listed.ok -or $listed.result.bookmarks.Count -ne 1 -or
        $listed.result.bookmarks[0].label -cne 'My local label') {
        throw 'The rejected file changed local bookmarks'
    }

    [IO.File]::WriteAllText($restoredSidecar, $originalSidecar, $utf8)
    Click-Timeline 'Import bookmarks for timeline source 2'
    $null = Wait-Until 'direct import reports the new bookmark and retained local label' {
        Find-Element ("Imported 1 {0} Already matched 0 {0} Local labels kept 1" -f $dot)
    }
    $listed = & $Cli list-ssh-log-bookmarks (Join-Path $folders[0] 'snapshot-02.txt') | ConvertFrom-Json
    if ($LASTEXITCODE -ne 0 -or !$listed.ok -or $listed.result.bookmarks.Count -ne 2 -or
        $listed.result.bookmarks[0].label -cne 'Review application context' -or
        $listed.result.bookmarks[1].label -cne 'My local label') {
        throw 'Direct import did not preserve the recipient label and add the missing line'
    }

    Click-Timeline 'Continue SSH log search'
    $null = Wait-Until 'the unpacked report continues through its own snapshots' {
        (Find-Element ("Entries 14{0}14" -f $dash)) -and
            (Find-Element ("14 matching entries {0} 2 source files {0} 0 failed" -f $dot))
    }

    Click-Timeline 'Return to saved SSH log timeline'
    Click-Timeline 'Return to diagnostics overview'
    Invoke-NativeMenuAction 'More diagnostic file actions' ('Build SSH log bookmark timeline' + [char]0x2026)
    $picker = Wait-OwnedDialog 'Choose saved SSH log snapshots'
    Enter-OpenDialogPath $picker (Join-Path $folders[0] 'snapshot-02.txt')
    $null = Wait-Until 'choose the bookmarked snapshot' { [FixtureDialog]::ClickButton($picker, 1) }
    $save = Wait-OwnedDialog 'Save SSH log timeline'
    $bookmarkTimeline = Join-Path $State 'incident bookmarks.w11timeline'
    $null = Wait-Until 'enter the bookmark timeline destination' {
        [FixtureDialog]::SetCommonDialogFilename($save, $bookmarkTimeline) -or
            [FixtureDialog]::SetTimestampedFilename($save, $bookmarkTimeline, 'ssh-log-timeline.w11timeline')
    }
    $null = Wait-Until 'save the bookmark timeline' { [FixtureDialog]::ClickButton($save, 1) }
    $null = Wait-Until 'the built timeline opens with timed and untimestamped bookmarks' {
        [IO.File]::Exists($bookmarkTimeline) -and
            (Find-Element ("2 bookmarks {0} 1 source file" -f $dot)) -and
            (Find-Element 'My local label') -and (Find-Element 'Review application context') -and
            (Find-Element ("No timestamp {0} snapshot-02.txt {0} Line 1" -f $dot))
    }
    Write-TimelineField $filter 'rvwctxt'
    $null = Wait-Until 'the label abbreviation matches the untimestamped bookmark' {
        (Find-Element "Matches 1${dash}1 of 1 ${dot} 2 saved") -and
            (Find-Element 'Review application context') -and !(Find-Element 'Inspect timeline entry 1' $button)
    }
    $markdown = Save-TimelineMarkdown (Join-Path $State 'incident handoff') ('Save as Markdown' + [char]0x2026)
    if (!$markdown.StartsWith('# SSH log bookmark timeline') -or
        !$markdown.Contains('My local label') -or !$markdown.Contains('Review application context') -or
        !$markdown.Contains('No timestamp') -or !$markdown.Contains('snapshot-02.txt') -or
        $markdown.Contains($folders[0])) {
        throw 'The Markdown export did not preserve the bookmark labels and source references'
    }
    $filteredBookmarks = Save-TimelineMarkdown (Join-Path $State 'filtered bookmark handoff') $saveMatchingMarkdown
    if (!$filteredBookmarks.Contains('rvwctxt') -or !$filteredBookmarks.Contains('**Entry 2**') -or
        !$filteredBookmarks.Contains('No timestamp') -or !$filteredBookmarks.Contains('Review application context') -or
        $filteredBookmarks.Contains('**Entry 1**') -or $filteredBookmarks.Contains('My local label')) {
        throw 'The filtered bookmark export did not preserve exactly the selected bookmark'
    }
    $cliFilteredFile = Join-Path $State 'filtered bookmark CLI handoff.md'
    $cliFiltered = & $Cli export-ssh-log-timeline-markdown $bookmarkTimeline --filter 'rvwctxt' --output-file $cliFilteredFile | ConvertFrom-Json
    if ($LASTEXITCODE -ne 0 -or !$cliFiltered.ok -or
        [IO.File]::ReadAllText($cliFilteredFile) -cne $filteredBookmarks) {
        throw 'The CLI and native filter produced different Markdown for the same bookmark query'
    }
    Click-Timeline 'Inspect timeline entry 2'
    Click-Timeline 'Open original log line'
    $null = Wait-Until 'the untimestamped bookmark opens its verified original line' {
        (Find-Element 'Opened at line 1') -and
            (Read-DisplayedHealthLog $window) -like '*untimestamped source context*'
    }
    Click-Timeline 'Return to SSH log timeline'
    $null = Wait-Until 'return restores the filter and selected entry' {
        (Find-Element "Matches 1${dash}1 of 1 ${dot} 2 saved") -and (Find-Element 'Open original log line' $button)
    }
    Click-Timeline ('Review timeline page with OpenRouter' + [char]0x2026)
    $draft = Read-AnalysisField 'OpenRouter request preview'
    if (!$draft.Contains("[event:2] Source 1 $dot Line 1 $dot time unknown $dot selected | untimestamped source context") -or
        !$draft.Contains('A local filter limits this page') -or
        $draft -match '\[event:1\]|private-label|My local label|Review application context|rvwctxt|application failure|snapshot-02|user@app|/var/log' -or
        (Find-Element 'Send reviewed request' $button) -or
        (Control @('list')).sessions.Count -ne 0) {
        throw 'Timeline review included an unselected row, local metadata, an approval or a shell'
    }
    Write-TimelineField 'OpenRouter request preview' @('Manually edited timeline evidence')
    if ((Read-AnalysisField 'OpenRouter request preview') -cne 'Manually edited timeline evidence') {
        throw 'Timeline evidence could not be edited before review'
    }
} catch {
    throw "$($_.Exception.Message)$([char]10)$($_.ScriptStackTrace)"
} finally {
    Close-FixtureApp $app
}
