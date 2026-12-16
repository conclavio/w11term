[CmdletBinding()]
param([Parameter(Mandatory)][string]$Gui, [Parameter(Mandatory)][string]$Cli,
      [Parameter(Mandatory)][string]$State)
. (Join-Path $PSScriptRoot 'support/mixed-tab-layout.ps1')
. (Join-Path $PSScriptRoot 'support/ssh-log-follow.ps1')
Add-Type -Path (Join-Path $PSScriptRoot 'support/save-dialog.cs')
$verifyClipboard = $env:GITHUB_ACTIONS -ceq 'true' -and $env:RUNNER_ENVIRONMENT -ceq 'github-hosted'
if ($verifyClipboard) {
    . (Join-Path $PSScriptRoot 'support/clipboard.ps1')
} else {
    $env:W11TERM_TEST_COPY_FILE = Join-Path $State 'copied-log-entry.txt'
}
$env:W11TERM_HEALTH_PICKER_SMOKE_DIR = $State
$env:W11TERM_EXPORT_SMOKE_DIR = $State
$saved = Join-Path $State 'saved-journal.txt'
$checkbox = [System.Windows.Automation.ControlType]::CheckBox
$edit = [System.Windows.Automation.ControlType]::Edit
$dot = ' ' + [char]0xb7 + ' '
$dash = [char]0x2013
$invariant = [Globalization.CultureInfo]::InvariantCulture

function Click-Snapshot([string]$Name) {
    $search = @{ scroll = $null }
    Invoke-Button (Wait-Until "enabled '$Name'" {
        $target = Find-Element $Name $button
        if (!$target -or !$target.Current.IsEnabled) { return }
        if ($target.Current.IsOffscreen) { Move-NativeControlIntoView $target $search }
        else { $target }
    })
}

function Open-SnapshotInPicker {
    Click-Snapshot 'Return to diagnostics overview'
    Click-Snapshot ('Open saved diagnostic' + [char]0x2026)
    $picker = Wait-OwnedDialog 'Open saved diagnostic'
    $null = Wait-Until 'enter the log snapshot path' {
        [FixtureDialog]::SetFilename($picker, $saved, '') -or [FixtureDialog]::SetCommonDialogFilename($picker, $saved)
    }
    $null = Wait-Until 'choose the log snapshot' { [FixtureDialog]::ClickButton($picker, 1) }
}

function Check-LastPage {
    $null = Wait-Until 'the saved log is indexed through the final entry' {
        (Find-Element 'Saved SSH log snapshot') -and
            (Find-Element "Lines 19970${dash}20001 of 20001") -and
            (Read-DisplayedHealthLog $window) -like '*last archived event*'
    }
}

function Click-BookmarkFileAction([string]$Name) {
    $scroll = @{ scroll = $null }
    Invoke-Button (Get-NativeMenuAction 'Bookmark files' $Name -Reveal {
        $action = Find-Element 'Bookmark files' $button
        if ($action -and $action.Current.IsOffscreen) { Move-NativeControlIntoView $action $scroll }
    })
}

function Import-BookmarkFile([string]$Path) {
    Click-BookmarkFileAction ('Import bookmarks' + [char]0x2026)
    $dialog = Wait-OwnedDialog 'Import SSH log bookmarks'
    Enter-OpenDialogPath $dialog $Path
    $null = Wait-Until 'open the portable bookmark file' { [FixtureDialog]::ClickButton($dialog, 1) }
}

$search = & $Cli search-ssh-log $saved --regex '^Startup diagnostic line marker\.$' | ConvertFrom-Json
if ($LASTEXITCODE -ne 0 -or !$search.ok -or $search.result.match_count -ne 1 -or
    $search.result.matches[0].line -ne 14350) {
    throw "Offline search failed to locate the launch target: $($search | ConvertTo-Json -Compress)"
}
$lineToOpen = $search.result.matches[0].line.ToString($invariant)
$app = Start-Process -FilePath $Gui -ArgumentList @('--open-health-log',('"' + $saved + '"'),'--line',$lineToOpen) -WindowStyle Hidden -PassThru -RedirectStandardError (Join-Path $State 'gui.log')
try {
    $window = Wait-InputWindow
    $null = Wait-Until 'control pipe' { Test-Path -LiteralPath (Get-ControlManifestPath $app.Id) }
    $null = Wait-Until 'launch opens at the original line with surrounding journal entries' {
        (Find-Element 'Opened at line 14350') -and (Find-Element "Lines 14347${dash}14378 of 20001") -and
            (Read-DisplayedHealthLog $window) -like '*14350  Startup diagnostic line marker.*'
    }
    $format = 'yyyy-MM-dd HH:mm:ss zzz'
    $from = [DateTimeOffset]::Parse('2026-01-01T00:05:00Z', $invariant).ToLocalTime().ToString($format, $invariant)
    $before = [DateTimeOffset]::Parse('2026-01-01T00:10:00Z', $invariant).ToLocalTime().ToString($format, $invariant)
    $null = Wait-Until 'source and historical bounds are visible offline' {
        (Find-Element 'SSH test@example:2222') -and (Find-Element 'Systemd journal for worker.service') -and
            (Find-Element "From $from${dot}Before $before")
    }
    Set-NativeExpansion 'Log bookmarks' $true
    Click-Snapshot 'Bookmark highlighted line'
    $name = Wait-Until 'name the bookmark for the highlighted incident entry' {
        Find-Element 'Bookmark name' $edit
    }
    $name.GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern).SetValue('Startup milestone')
    Click-Snapshot 'Save bookmark'
    $null = Wait-Until 'the named bookmark refers to the original log line' {
        (Find-Element 'Open bookmark line 14350' $button) -and
            (Find-Element "Startup milestone${dot}Line 14350")
    }
    Set-NativeExpansion 'Log bookmarks' $false
    Click-Snapshot 'Last log page'
    Check-LastPage
    Click-Snapshot 'Back in log'
    $null = Wait-Until 'history restores the CLI launch location from disk' {
        (Read-DisplayedHealthLog $window) -like '*14350  Startup diagnostic line marker.*' -and
            (Find-Element 'Copy log entry' $button)
    }
    Click-Snapshot 'Forward in log'
    Check-LastPage
    Set-NativeExpansion 'Log bookmarks' $true
    Click-Snapshot ('Save bookmarked excerpts' + [char]0x2026)
    $dialog = Wait-OwnedDialog 'Save SSH log bookmark excerpts'
    $bookmarkReportName = 'bookmarked incident.md'
    $bookmarkReport = Join-Path $State $bookmarkReportName
    $null = Wait-Until 'choose the bookmarked excerpts report name' {
        [FixtureDialog]::SetCommonDialogFilename($dialog, $bookmarkReportName) -or
            [FixtureDialog]::SetTimestampedFilename($dialog, $bookmarkReportName, 'ssh-log-bookmarks.md')
    }
    $null = Wait-Until 'save the bookmarked excerpts report' { [FixtureDialog]::ClickButton($dialog, 1) }
    try {
        $markdown = Wait-Until 'the bookmarked excerpts report is written' {
            if ([IO.File]::Exists($bookmarkReport)) { [IO.File]::ReadAllText($bookmarkReport) }
        }
    } catch {
        throw "$_ Review labels $((Get-NativeTextLabels) -join ' | ')"
    }
    $hasher = [Security.Cryptography.SHA256]::Create()
    try {
        $sha256 = [BitConverter]::ToString($hasher.ComputeHash([IO.File]::ReadAllBytes($saved))).Replace('-', '').ToLowerInvariant()
    } finally {
        $hasher.Dispose()
    }
    foreach ($expected in "# Bookmarked SSH log excerpts", "## Lines 14347${dash}14353", $sha256,
              'saved-journal.txt', 'Startup milestone', 'Startup diagnostic line marker.',
              'Log timestamps in Windows local time') {
        if (!$markdown.Contains($expected)) { throw "Bookmarked report omitted '$expected'" }
    }
    if ($markdown.Contains($State) -or $markdown.Contains('last archived event') -or
        @($markdown -split "`n" | Where-Object { $_ -match '^- (\*\*)?Line 143[0-9]{2}\b' }).Count -ne 7) {
        throw 'The bookmark export must include only the original marked line and its six context lines'
    }
    Click-BookmarkFileAction ('Export bookmarks' + [char]0x2026)
    try {
        $dialog = Wait-OwnedDialog 'Export SSH log bookmarks'
    } catch {
        throw "$_ Review labels $((Get-NativeTextLabels) -join ' | ')"
    }
    $shareName = 'shared incident.w11bookmarks'
    $sharePath = Join-Path $State $shareName
    $null = Wait-Until 'choose the portable bookmark file name' {
        [FixtureDialog]::SetCommonDialogFilename($dialog, $shareName) -or
            [FixtureDialog]::SetTimestampedFilename($dialog, $shareName, 'ssh-log-bookmarks.w11bookmarks')
    }
    $null = Wait-Until 'save the portable bookmark file' { [FixtureDialog]::ClickButton($dialog, 1) }
    $sharedText = Wait-Until 'the bookmark file is published' {
        if ([IO.File]::Exists($sharePath)) { [IO.File]::ReadAllText($sharePath) }
    }
    $shared = $sharedText | ConvertFrom-Json
    if ($shared.format -cne 'w11term-ssh-log-bookmarks' -or $shared.schema_version -ne 1 -or
        $shared.snapshot_sha256 -cne $sha256 -or @($shared.bookmarks).Count -ne 1 -or
        $shared.bookmarks[0].line -ne 14350 -or $shared.bookmarks[0].label -cne 'Startup milestone' -or
        $sharedText.Contains($State) -or $sharedText.Contains('Startup diagnostic line marker.')) {
        throw 'Portable bookmarks should contain the snapshot digest, original line, and label'
    }
    Set-NativeExpansion 'Log bookmarks' $false
    Search-LogBookmarks 'worker.service'
    $null = Wait-Until 'saved log bookmarks can be found by journal source' {
        Find-Element "Startup milestone    saved-journal.txt${dot}test@example:2222${dot}Line 14350" $button
    }
    Press-Key 27
    $null = Wait-Until 'cancel the bookmark picker' { !(Find-Element 'Search saved log bookmarks' $edit) }
    Click-Snapshot 'First log page'
    $first = Local-LogTimestamp '2026-01-01T00:05:00Z' '.123'
    $null = Wait-Until 'first page shows Windows local timestamps' {
        (Find-Element "Lines 1${dash}32 of 20001") -and (Read-DisplayedHealthLog $window) -like "*$first INFO first archived event*"
    }
    $clock = Wait-Until 'local timestamp toggle' { Find-Element 'Windows local timestamps' $checkbox }
    $clock.GetCurrentPattern([System.Windows.Automation.TogglePattern]::Pattern).Toggle()
    $null = Wait-Until 'the snapshot shows its saved timestamps when local conversion is off' {
        (Read-DisplayedHealthLog $window) -like '*2026-01-01T00:05:00.123Z INFO first archived event*'
    }
    $field = Wait-Until 'saved log search field' { Find-Element 'Find in ssh log snapshot' }
    $field.GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern).SetValue('archived event')
    Submit-LogField 'Find in ssh log snapshot'
    $null = Wait-Until 'search reaches both ends of the capture' { Find-Element "Match 1 of 2${dot}line 1" }
    $null = Press-FocusedKey 13
    $null = Wait-Until 'search jumps from the first page to the last match' {
        (Find-Element "Match 2 of 2${dot}line 20001") -and (Read-DisplayedHealthLog $window) -like '*last archived event*'
    }
    $null = Press-FocusedKey 13
    $null = Wait-Until 'Enter wraps from the final match to the first page' {
        (Find-Element "Match 1 of 2${dot}line 1") -and (Read-DisplayedHealthLog $window) -like '*first archived event*'
    }
    Click-Snapshot 'Next match'
    $null = Wait-Until 'the match button shares the keyboard selection' { Find-Element "Match 2 of 2${dot}line 20001" }
    Click-Snapshot 'Back in log'
    $null = Wait-Until 'back restores the first match and its disk page' {
        (Find-Element "Match 1 of 2${dot}line 1") -and (Read-DisplayedHealthLog $window) -like '*first archived event*'
    }
    Click-Snapshot 'Forward in log'
    $null = Wait-Until 'forward restores the last match and its disk page' {
        (Find-Element "Match 2 of 2${dot}line 20001") -and (Read-DisplayedHealthLog $window) -like '*last archived event*'
    }
    Click-Snapshot 'Show matches'
    $null = Wait-Until 'the results list shows widely separated matches together' {
        (Find-Element "Matches 1${dash}2 of 2") -and (Find-Element 'Open matching line 1' $button) -and
            (Find-Element 'Open matching line 20001' $button)
    }
    Open-LongestLogGap '4 min 59 s' 'start' 1
    $null = Wait-Until 'opening a result restores its original log context' {
        (Find-Element "Match 1 of 2${dot}line 1") -and (Find-Element "Lines 1${dash}32 of 20001") -and
            (Read-DisplayedHealthLog $window) -like '*INFO first archived event*'
    }

    $clock = Wait-Until 'local timestamp toggle before saving matches' {
        Find-Element 'Windows local timestamps' $checkbox
    }
    $clock.GetCurrentPattern([System.Windows.Automation.TogglePattern]::Pattern).Toggle()
    $saveMatches = 'Save matches' + [char]0x2026
    $null = Wait-Until 'changing timestamps clears the old search results' {
        !(Find-Element $saveMatches $button)
    }
    Click-Snapshot 'Find'
    $null = Wait-Until 'matches reappear in the selected time format' {
        Find-Element "Match 1 of 2${dot}line 1"
    }
    Click-Snapshot $saveMatches
    $dialog = Wait-OwnedDialog 'Save SSH log matches'
    $excerpt = Join-Path $State 'archived-matches.txt'
    $null = Wait-Until 'choose the match report path' {
        [FixtureDialog]::SetCommonDialogFilename($dialog, $excerpt) -or
            [FixtureDialog]::SetTimestampedFilename($dialog, $excerpt, 'ssh-log-matches.txt')
    }
    $null = Wait-Until 'save the match report' { [FixtureDialog]::ClickButton($dialog, 1) }
    $report = Wait-Until 'the match report is written' {
        if ([IO.File]::Exists($excerpt)) { [IO.File]::ReadAllText($excerpt) }
    }
    $header, $rows = $report -split "\n\n", 2
    foreach ($expected in 'SSH test@example:2222', 'Systemd journal for worker.service',
              'Log timestamps in Windows local time', '2 matching lines') {
        if (!$header.Contains($expected)) { throw "Offline match export omitted '$expected'" }
    }
    $last = Local-LogTimestamp '2026-01-01T00:09:59Z' '.123'
    if ($rows -cne ("Line`tText`n1`t$first INFO first archived event`n" +
                    "20001`t$last WARNING last archived event`n")) {
        throw 'Offline match export changed the original numbering, timestamp format, or line content'
    }
    Click-Snapshot 'Show matches'
    Click-Snapshot ('Save with context' + [char]0x2026)
    $dialog = Wait-OwnedDialog 'Save SSH log matches with context'
    $contextPath = Join-Path $State 'archived-context.txt'
    $null = Wait-Until 'choose the context report path' {
        [FixtureDialog]::SetCommonDialogFilename($dialog, $contextPath) -or
            [FixtureDialog]::SetTimestampedFilename($dialog, $contextPath, 'ssh-log-context.txt')
    }
    $null = Wait-Until 'save the context report' { [FixtureDialog]::ClickButton($dialog, 1) }
    $report = Wait-Until 'the context report is written' {
        if ([IO.File]::Exists($contextPath)) { [IO.File]::ReadAllText($contextPath) }
    }
    $header, $rows = $report -split "\n\n", 2
    $body = @($rows.TrimEnd("`n") -split "\n")
    $expectedNumbers = '1,2,3,4,19998,19999,20000,20001'
    $numbers = ($body | Select-Object -Skip 1 | ForEach-Object { ($_ -split "`t", 2)[0] }) -join ','
    if (!$header.Contains('w11term SSH log matches with context') -or
        !$header.Contains("Context${dot}3 lines before and after") -or ($numbers -cne $expectedNumbers) -or
        $body[0] -cne "Line`tKind`tShortened`tText" -or
        $body[1] -cne "1`tmatch`tno`t$first INFO first archived event" -or
        $body[-1] -cne "20001`tmatch`tno`t$last WARNING last archived event") {
        throw 'The offline context report changed source order, context scope, or timestamps'
    }

    Open-SnapshotInPicker
    Check-LastPage
    Click-Snapshot 'Return to diagnostics overview'
    Click-Snapshot 'Reopen saved-journal.txt'
    Check-LastPage

    $windowId = ((Control @('list-windows')).windows | Select-Object -First 1).window_id
    $invalid = Join-Path $State 'invalid-log.txt'
    $rejected = & $Cli --pid $app.Id open-diagnostic --window $windowId --kind health-log --file $invalid | ConvertFrom-Json
    if ($LASTEXITCODE -eq 0 -or $rejected.ok -or $rejected.error -notmatch 'SSH log header') {
        throw "The control surface accepted a malformed log snapshot"
    }
    $opened = Control @('open-diagnostic','--window',"$windowId",'--kind','health-log','--file',$saved)
    if ($opened.kind -cne 'health-log' -or $opened.comparison) { throw 'The control surface misidentified the saved log' }
    if ($null -ne $opened.line) { throw 'An untargeted log open reported a line' }
    Check-LastPage
    Set-NativeExpansion 'Log bookmarks' $true
    $null = Wait-Until 'the bookmark is available after reopening the snapshot' {
        Find-Element 'Open bookmark line 14350' $button
    }
    $sameSnapshot = Join-Path $State 'relocated journal.txt'
    [IO.File]::Copy($saved, $sameSnapshot)
    $null = Control @('open-diagnostic','--window',"$windowId",'--kind','health-log','--file',$sameSnapshot)
    Check-LastPage
    Set-NativeExpansion 'Log bookmarks' $true
    Click-Snapshot 'Open bookmark line 14350'
    $null = Wait-Until 'an identical copy jumps to the bookmarked original line' {
        (Find-Element 'Showing line 14350') -and
            (Read-DisplayedHealthLog $window) -like '*14350  Startup diagnostic line marker.*' -and
            (Find-Element 'Copy log entry' $button)
    }
    Set-NativeExpansion 'Log bookmarks' $true
    Click-Snapshot 'Edit highlighted bookmark'
    $name = Wait-Until 'a bookmark keeps its current label when edited' {
        $field = Find-Element 'Bookmark name' $edit
        if ($field -and $field.GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern).Current.Value -ceq 'Startup milestone') { $field }
    }
    $name.GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern).SetValue('Reviewed startup')
    Click-Snapshot 'Save bookmark'
    $null = Wait-Until 'renaming from an identical copy updates the shared bookmark' {
        Find-Element "Reviewed startup${dot}Line 14350"
    }
    Search-LogBookmarks 'rvwdstrt'
    $relocatedBookmark = "Reviewed startup    relocated journal.txt${dot}test@example:2222${dot}Line 14350"
    Click-Snapshot $relocatedBookmark
    $null = Wait-Until 'the palette opens the identical copy at the bookmarked line' {
        !(Find-Element 'Search saved log bookmarks' $edit) -and
            (Find-Element 'Opened at line 14350') -and
            (Read-DisplayedHealthLog $window) -like '*14350  Startup diagnostic line marker.*'
    }
    $otherSnapshot = Join-Path $State 'retained-journal.txt'
    $null = Control @('open-diagnostic','--window',"$windowId",'--kind','health-log','--file',$otherSnapshot)
    [IO.File]::AppendAllText($sameSnapshot, "A new record in the replacement snapshot.`n")
    Search-LogBookmarks 'relocated journal'
    Click-Snapshot $relocatedBookmark
    $null = Wait-Until 'a stale bookmark reports that the selected snapshot changed' {
        (Get-NativeTextLabels) -match 'The snapshot changed since this line was bookmarked'
    }
    $locate = 'Locate matching snapshot' + [char]0x2026
    Click-Snapshot $locate
    $dialog = Wait-OwnedDialog 'Locate matching SSH log snapshot'
    $null = Wait-Until 'cancel the snapshot picker' { [FixtureDialog]::ClickButton($dialog, 2) }
    $null = Wait-Until 'cancel leaves the failed bookmark open with recovery available' {
        $retry = Find-Element $locate $button
        $retry -and $retry.Current.IsEnabled -and
            ((Get-NativeTextLabels) -match 'The snapshot changed since this line was bookmarked')
    }
    Click-Snapshot $locate
    $dialog = Wait-OwnedDialog 'Locate matching SSH log snapshot'
    Enter-OpenDialogPath $dialog $otherSnapshot
    $null = Wait-Until 'choose an unrelated saved snapshot' { [FixtureDialog]::ClickButton($dialog, 1) }
    $null = Wait-Until 'reject an unrelated snapshot even if it is a valid saved log' {
        $labels = Get-NativeTextLabels
        ($labels -match 'Opening bookmarked log .*retained-journal\.txt') -and
            ($labels -match 'The snapshot changed since this line was bookmarked')
    }
    $matchingSnapshot = Join-Path $State 'matching journal.txt'
    Copy-Item -LiteralPath $saved -Destination $matchingSnapshot
    Click-Snapshot $locate
    $dialog = Wait-OwnedDialog 'Locate matching SSH log snapshot'
    Enter-OpenDialogPath $dialog $matchingSnapshot
    $null = Wait-Until 'choose the byte-identical copy' { [FixtureDialog]::ClickButton($dialog, 1) }
    $null = Wait-Until 'the replacement opens at the original bookmarked line' {
        (Find-Element 'Opened at line 14350') -and
            (Read-DisplayedHealthLog $window) -like '*14350  Startup diagnostic line marker.*'
    }
    Search-LogBookmarks 'matching journal'
    Click-Snapshot "Reviewed startup    matching journal.txt${dot}test@example:2222${dot}Line 14350"
    $null = Wait-Until 'the bookmark picker remembers the verified replacement' {
        !(Find-Element 'Search saved log bookmarks' $edit) -and
            (Find-Element 'Opened at line 14350') -and
            ((Get-NativeTextLabels) -match 'matching journal\.txt$')
    }
    $null = Control @('open-diagnostic','--window',"$windowId",'--kind','health-log','--file',$sameSnapshot)
    $null = Wait-Until 'the same path now shows the changed capture' {
        (Find-Element "Lines 19971${dash}20002 of 20002") -and
            (Read-DisplayedHealthLog $window) -like '*new record in the replacement snapshot*'
    }
    Set-NativeExpansion 'Log bookmarks' $true
    $null = Wait-Until 'an altered snapshot does not inherit the old bookmarks' {
        (Find-Element 'No saved bookmarks') -and !(Find-Element 'Open bookmark line 14350' $button)
    }
    Import-BookmarkFile $sharePath
    $null = Wait-Until 'a bookmark import cannot apply to a changed snapshot' {
        (Find-Element 'The bookmark file belongs to a different SSH log snapshot') -and
            (Find-Element 'No saved bookmarks') -and !(Find-Element 'Open bookmark line 14350' $button)
    }
    $null = Control @('open-diagnostic','--window',"$windowId",'--kind','health-log','--file',$saved,'--line','14350')
    Set-NativeExpansion 'Log bookmarks' $true
    Click-Snapshot 'Edit highlighted bookmark'
    Click-Snapshot 'Remove bookmark'
    $null = Wait-Until 'the bookmark is removed before reopening' {
        Find-Element 'No saved bookmarks'
    }
    $null = Control @('open-diagnostic','--window',"$windowId",'--kind','health-log','--file',$saved)
    Set-NativeExpansion 'Log bookmarks' $true
    $null = Wait-Until 'removing a bookmark persists across reopening' {
        (Find-Element 'No saved bookmarks') -and !(Find-Element 'Open bookmark line 14350' $button)
    }
    Search-LogBookmarks 'reviewed startup'
    $null = Wait-Until 'a removed bookmark no longer matches in the palette' {
        Find-Element 'No matching saved log bookmarks'
    }
    Press-Key 27
    $null = Wait-Until 'close the empty bookmark search' { !(Find-Element 'Search saved log bookmarks' $edit) }
    Import-BookmarkFile $sharePath
    $null = Wait-Until 'import restores the portable label and original line' {
        (Find-Element "Imported 1${dot}Already matched 0${dot}Local labels kept 0") -and
            (Find-Element "Startup milestone${dot}Line 14350") -and
            (Find-Element 'Open bookmark line 14350' $button)
    }

    $retained = Join-Path $State 'retained-journal.txt'
    foreach ($invalidLine in '1000','1061') {
        $rejectedLine = & $Cli --pid $app.Id open-diagnostic --window $windowId --kind health-log --file $retained --line $invalidLine | ConvertFrom-Json
        if ($LASTEXITCODE -ne 1 -or $rejectedLine.ok -or
            $rejectedLine.error -notlike '*Enter a line number from 1001 to 1060.*') {
            throw "The control surface accepted an unavailable line: $($rejectedLine | ConvertTo-Json -Compress)"
        }
    }
    $openedLine = Control @('open-diagnostic','--window',"$windowId",'--kind','health-log','--file',$retained,
        '--line','1015')
    if ($openedLine.line -ne 1015 -or $openedLine.kind -cne 'health-log' -or $openedLine.comparison) {
        throw "The control receipt lost the opened line: $($openedLine | ConvertTo-Json -Compress)"
    }
    $null = Wait-Until 'the control surface opens the retained line with its original number' {
        (Find-Element 'Older lines dropped from the live buffer') -and (Find-Element 'Opened at line 1015') -and
            (Read-DisplayedHealthLog $window) -like '*1015  retained record 1015*'
    }
    $line = Wait-Until 'the retained log line field' { Find-Element 'Log line number' }
    $line.GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern).SetValue('1042')
    Submit-LogField 'Log line number'
    $null = Wait-Until 'the jump accounts for the 1,000 earlier lines' {
        (Find-Element 'Showing line 1042') -and
            (Read-DisplayedHealthLog $window) -like '*1042  retained record 1042*'
    }
    $line = Find-Element 'Log line number'
    $line.GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern).SetValue('1000')
    Click-Snapshot 'Go to line'
    $null = Wait-Until 'a dropped line is rejected without moving the page' {
        (Find-Element 'Enter a line number from 1001 to 1060.') -and
            (Read-DisplayedHealthLog $window) -like '*1042  retained record 1042*'
    }
    $field = Wait-Until 'retained log search field' { Find-Element 'Find in ssh log snapshot' }
    $field.GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern).SetValue('retained record')
    Click-Snapshot 'Find'
    Click-Snapshot 'Show matches'
    $null = Wait-Until 'the first retained results page uses original line numbers' {
        (Find-Element "Matches 1${dash}12 of 60") -and (Find-Element 'Open matching line 1001' $button)
    }
    Click-Snapshot 'Next results'
    $null = Wait-Until 'the second results page is loaded' {
        (Find-Element "Matches 13${dash}24 of 60") -and (Find-Element 'Open matching line 1013' $button)
    }
    Click-Snapshot 'Open matching line 1015'
    $null = Wait-Until 'opening a paged result retains the match position and shows nearby entries' {
        (Find-Element "Match 15 of 60${dot}line 1015") -and
            (Read-DisplayedHealthLog $window) -like '*1014  retained record 1014*1015  retained record 1015*1016  retained record 1016*'
    }
    Click-Snapshot 'Back to matches'
    $null = Wait-Until 'back restores the same match results page' {
        (Find-Element "Matches 13${dash}24 of 60") -and (Find-Element 'Open matching line 1015' $button)
    }
    Click-Snapshot 'Previous results'
    $null = Wait-Until 'the first match results page can be reopened' {
        (Find-Element "Matches 1${dash}12 of 60") -and (Find-Element 'Open matching line 1001' $button)
    }
    Click-Snapshot 'Back to log'
    $null = Wait-Until 'returning from results preserves the selected match' {
        Find-Element "Match 15 of 60${dot}line 1015"
    }
    $timed = Join-Path $State 'timed-journal.txt'
    $openedTime = Control @('open-diagnostic','--window',"$windowId",'--kind','health-log','--file',$timed,
        '--at-time','2026-11-01 01:30:00 -07:00')
    $resolved = [DateTimeOffset]::Parse($openedTime.timestamp, $invariant)
    $expected = [DateTimeOffset]::Parse('2026-11-01T08:30:00.250Z', $invariant).ToLocalTime()
    if ($openedTime.line -ne 2003 -or $resolved.UtcDateTime -ne $expected.UtcDateTime -or
        $resolved.Offset -ne $expected.Offset) {
        throw "Time selection did not return the first occurrence: $($openedTime | ConvertTo-Json -Compress)"
    }
    $null = Wait-Until 'the time-targeted control request opens the resolved line and nearby context' {
        (Find-Element 'Opened at line 2003') -and (Find-Element "Opened at timestamp $($openedTime.timestamp)") -and
            (Read-DisplayedHealthLog $window) -like '*2002  context between timestamped entries*2003  *first occurrence*'
    }
    $value = [System.Windows.Automation.ValuePattern]::Pattern
    (Find-Element 'Log timestamp').GetCurrentPattern($value).SetValue('2026-11-01 01:30:00 -08:00')
    Submit-LogField 'Log timestamp'
    $null = Wait-Until 'the viewer jumps to the second occurrence of the local hour' {
        (Find-Element 'Showing line 2001') -and (Read-DisplayedHealthLog $window) -like '*2001  *second occurrence*'
    }
    $expectedEntry = (Local-LogTimestamp '2026-11-01T09:30:00Z') + ' second occurrence'
    if ($verifyClipboard) { $before = [FixtureClipboard]::GetClipboardSequenceNumber() }
    Click-Snapshot 'Copy log entry'
    $null = Wait-Until 'the clipboard has the saved journal source, path, original line and displayed text' {
        $copied = if ($verifyClipboard) { [FixtureClipboard]::ReadNewText($before) } else { Read-ClipboardFixture }
        if (!$copied) { return }
        $parts = $copied -split '\r\n'
        $parts.Count -eq 5 -and $parts[0] -ceq 'SSH test@example:2222' -and
            $parts[1] -ceq 'System journal' -and $parts[2].StartsWith('Snapshot ') -and
            [FixtureDialog]::SameFile($timed, $parts[2].Substring(9)) -and
            $parts[3] -ceq 'Line 2001' -and $parts[4] -ceq $expectedEntry
    }
    $null = Wait-Until 'the saved log reports that the entry was copied' { Find-Element 'Copied log entry at line 2001' }
    (Find-Element 'Log timestamp').GetCurrentPattern($value).SetValue('2026-11-02T00:00:00Z')
    Click-Snapshot 'Go to time'
    $null = Wait-Until 'an unavailable time leaves the current log page visible' {
        (Get-NativeTextLabels | Where-Object { $_ -like '*Latest captured timestamp*' }) -and
            (Read-DisplayedHealthLog $window) -like '*2001  *second occurrence*'
    }
    foreach ($case in @(@{Path=$timed; Error='Latest captured timestamp'},
                        @{Path=$retained; Error='no entries with a recognized timestamp'})) {
        $rejected = & $Cli --pid $app.Id open-diagnostic --window $windowId --kind health-log --file $case.Path --at-time 2026-11-02T00:00:00Z | ConvertFrom-Json
        if ($LASTEXITCODE -ne 1 -or $rejected.ok -or $rejected.error -notlike "*$($case.Error)*") {
            throw "Unexpected result for an unavailable timestamp: $($rejected | ConvertTo-Json -Compress)"
        }
    }
    Close-FixtureApp $app
    $app = $null
    $app = Start-Process -FilePath $Gui -ArgumentList @('--open-health-log',('"' + $timed + '"'),'--at-time','2026-11-01T01:30:00-08:00') -WindowStyle Hidden -PassThru -RedirectStandardError (Join-Path $State 'gui.log')
    $window = Wait-InputWindow
    $null = Wait-Until 'the offline launch opens the second occurrence by its UTC offset' {
        (Find-Element 'Opened at line 2001') -and (Read-DisplayedHealthLog $window) -like '*2001  *second occurrence*'
    }
    $null = Wait-Until 'the restarted control pipe' { Test-Path -LiteralPath (Get-ControlManifestPath $app.Id) }
    if ((Control @('list')).sessions.Count -ne 0) { throw 'Opening saved logs created a terminal session' }
} catch {
    throw "$($_.Exception.Message)$([char]10)$($_.ScriptStackTrace)"
} finally {
    if ($app) { Close-FixtureApp $app }
}
