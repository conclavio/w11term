[CmdletBinding()]
param([Parameter(Mandatory)][string]$Gui, [Parameter(Mandatory)][string]$Cli,
      [Parameter(Mandatory)][string]$State)
$ErrorActionPreference = 'Stop'
. (Join-Path $PSScriptRoot 'support/native-ui.ps1')
. (Join-Path $PSScriptRoot 'support/ssh-log-follow.ps1')
. (Join-Path $PSScriptRoot 'support/log-snapshot.ps1')
Add-Type -Path (Join-Path $PSScriptRoot 'support/save-dialog.cs')
$verifyClipboard = $env:GITHUB_ACTIONS -ceq 'true' -and $env:RUNNER_ENVIRONMENT -ceq 'github-hosted'
if ($verifyClipboard) {
    . (Join-Path $PSScriptRoot 'support/clipboard.ps1')
} else {
    $env:W11TERM_TEST_COPY_FILE = Join-Path $State 'copied-log-entry.txt'
}
$env:W11TERM_DATA_DIR = Join-Path $State 'data'
$env:W11TERM_SETTINGS_PATH = Join-Path $State 'appearance.json'
$env:W11TERM_EXPORT_SMOKE_DIR = $State
$env:W11TERM_SFTP_LOG_PICKER_TRACE = '1'
$profiles = Join-Path $State 'profiles.json'
$button = [System.Windows.Automation.ControlType]::Button
$fixture = [IO.File]::ReadAllText((Join-Path $State 'fixture-root'))
$disk = Join-Path (Join-Path $fixture 'shell directory') 'server.log'
$utf8 = [Text.UTF8Encoding]::new($false)
$invariant = [Globalization.CultureInfo]::InvariantCulture
$winter = '2026-01-01T00:05:00.001020300Z'
$summer = '2026-07-01T00:05:00.001020300Z'
$saveMatches = 'Save matches' + [char]0x2026
$bookmarkLog = 'Bookmark highlighted log line' + [char]0x2026
$dot = ' ' + [char]0xb7 + ' '
$dash = [char]0x2013
$source = ([IO.File]::ReadAllText($profiles) | ConvertFrom-Json).profiles.'palette-ssh'
$endpoint = "$($source.user)@$($source.host):$($source.port)"

function Shown-Time([string]$Stamp) {
    $instant = [DateTimeOffset]::Parse($Stamp.Substring(0, 19) + 'Z', $invariant)
    $local = $instant.ToLocalTime()
    $local.ToString("yyyy-MM-dd'T'HH:mm:ss", $invariant) +
        $Stamp.Substring(19, 10) + $local.ToString('zzz', $invariant)
}

function Click([string]$Name) {
    Invoke-Button (Wait-Until "enabled '$Name'" {
        $b = Find-Element $Name $button
        if ($b -and $b.Current.IsEnabled) { $b }
    })
}

function Wait-Log([string]$Marker) {
    $null = Wait-Until "log lines include '$Marker'" {
        $text = Read-NativeDocumentText (Find-Element 'Log lines')
        $text -and $text.Contains($Marker)
    }
}

function Expect-LogStyle {
    $field = Wait-Until 'selectable log text' { Find-Element 'Log lines' }
    $document = $field.GetCurrentPattern([System.Windows.Automation.TextPattern]::Pattern).DocumentRange
    $font = $document.GetAttributeValue([System.Windows.Automation.TextPattern]::FontNameAttribute)
    if ($font -cne 'Consolas') { throw "Unexpected log font: $font" }
    $foreground = $document.GetAttributeValue([System.Windows.Automation.TextPattern]::ForegroundColorAttribute)
    if ($foreground -ne [System.Windows.Automation.TextPattern]::MixedAttributeValue) {
        throw "Expected different foreground colors in the log runs, got $foreground"
    }
}
function Search([string]$Text) {
    $field = Wait-Until 'log query field' { Find-Element 'Find in log snapshot' }
    $field.GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern).SetValue($Text)
    Click 'Find'
}

function Go-ToLine([string]$Number) {
    $field = Wait-Until 'log line number field' { Find-Element 'Log line number' }
    $field.GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern).SetValue($Number)
    Submit-LogField 'Log line number'
}

function Find-LogExportStatus {
    $root = [System.Windows.Automation.AutomationElement]::FromHandle($window)
    $root.FindFirst(
        [System.Windows.Automation.TreeScope]::Descendants,
        [System.Windows.Automation.PropertyCondition]::new(
            [System.Windows.Automation.AutomationElement]::AutomationIdProperty, 'sftp-log-export-status'))
}

function Save-LogTo([IntPtr]$Dialog, [string]$Path, [string]$Kind, [string]$Suggested) {
    $null = Wait-Until 'choose the log export destination' {
        [FixtureDialog]::SetTimestampedFilename($Dialog, $Path, $Suggested)
    }
    $null = Wait-Until 'accept the log export destination' { [FixtureDialog]::ClickButton($Dialog, 1) }
    $notice = @{ Text = '' }
    $prefix = "Saved $Kind to "
    try {
        $null = Wait-Until 'the log dialog reports the completed export' {
            $status = Find-LogExportStatus
            if (!$status) { return }
            $notice.Text = $status.Current.Name
            if ($notice.Text -like 'Could not save*') { throw $notice.Text }
            $notice.Text.StartsWith($prefix, [StringComparison]::Ordinal) -and
                [FixtureDialog]::SameFile($Path, $notice.Text.Substring($prefix.Length))
        }
    } catch {
        throw "$($_.Exception.Message). Expected the saved file '$Path'. Last observed status '$($notice.Text)'."
    }
    # The path can exist before the writer flushes and closes the destination.
    [IO.File]::ReadAllText($Path, [Text.UTF8Encoding]::new($false, $true))
}

function Find-LogFixtureFault([int]$ProcessId, [DateTime]$StartedAt) {
    $filter = @{
        LogName = 'Application'
        ProviderName = 'Application Error'
        Id = 1000
        StartTime = $StartedAt
    }
    $hexId = '0x{0:x}' -f $ProcessId
    $image = [IO.Path]::GetFileName($Gui)
    # The Application Error event can be published shortly after the process signals exit.
    $until = [DateTime]::UtcNow.AddSeconds(2)
    do {
        $events = $null
        try {
            $events = Get-WinEvent -FilterHashtable $filter -ErrorAction Stop
        } catch {
            if ($_.FullyQualifiedErrorId -notlike 'NoMatchingEventsFound*') {
                return "Application Error lookup failed ($($_.Exception.GetType().Name))"
            }
        }
        foreach ($event in $events) {
            $xml = [xml]$event.ToXml()
            $fields = @{}
            foreach ($field in $xml.Event.EventData.Data) {
                $fields[$field.GetAttribute('Name')] = $field.InnerText
            }
            $eventProcessId = $fields['ProcessId'] -replace '^0x0+', '0x'
            if ($fields['AppName'] -eq $image -and $eventProcessId -in @($hexId, [string]$ProcessId)) {
                return "Application Error 1000 (record $($event.RecordId)): module $($fields['ModuleName']), exception $($fields['ExceptionCode']), offset $($fields['FaultingOffset'])"
            }
        }
        Start-Sleep -Milliseconds 200
    } while ([DateTime]::UtcNow -lt $until)
    'Application Error lookup returned no matching event'
}

function Preserve-LogFixtureFailure([string]$Report, [string]$GuiLog) {
    if (!$verifyClipboard -or !$env:GITHUB_WORKSPACE) { return }
    try {
        $root = Join-Path $env:GITHUB_WORKSPACE '.local/windows-smoke/sftp-log-document'
        [void][IO.Directory]::CreateDirectory($root)
        $prefix = "sftp-log-document-$PID"
        [IO.File]::WriteAllText((Join-Path $root "$prefix-failure.log"), $Report)
        if ([IO.File]::Exists($GuiLog)) {
            [IO.File]::Copy($GuiLog, (Join-Path $root "$prefix-gui.log"))
        }
    } catch {
        Write-Warning "SFTP log fixture artifact copy failed: $($_.Exception.Message)"
    }
}

$app = $null
$guiLog = Join-Path $State 'gui.log'
[IO.File]::WriteAllText($env:W11TERM_SETTINGS_PATH, '{"shortcuts":{"command_palette":"F7","keyboard_hints":"F8"}}', $utf8)
try {
    $appStartedAt = Get-Date
    $app = Start-Process -FilePath $Gui -ArgumentList @('--profiles',('"' + $profiles + '"'),'--profile','palette-ssh') -WindowStyle Hidden -PassThru -RedirectStandardError $guiLog
    # Retain the process handle so Windows PowerShell can read ExitCode after redirected startup.
    $null = $app.Handle
    $window = Wait-InputWindow
    $null = Wait-Until 'control pipe' { Test-Path -LiteralPath (Get-ControlManifestPath $app.Id) }
    $pane = (Control @('list')).sessions[0]
    $null = Control @('wait-for-text','--pane',"$($pane.id)",'--timeout','15','src/trace.rs')
    # The SSH fixture printed src/trace.rs:11:1 and reported a working directory via OSC 7.
    $src = Join-Path (Split-Path -Parent $disk) 'src'
    [void][IO.Directory]::CreateDirectory($src)
    $hinted = ("earlier entry`n" * 10) + "hinted log marker`n" + ("later entry`n" * 100)
    [IO.File]::WriteAllText((Join-Path $src 'trace.rs'), $hinted, $utf8)
    $null = Wait-Until 'the measured viewport with the fixture diagnostic' {
        $grid = Control @('get-text','--pane',"$($pane.id)")
        ($grid.cols -ne 80 -or $grid.rows -ne 24) -and $grid.text.Contains('src/trace.rs')
    }
    Press-Key 0x77 # F8 in the fixture opens keyboard hints
    $null = Wait-Until 'show hint labels for the SSH pane' { (Get-NativeTextLabels) -like 'Type a hint label*' }
    Press-Key 0x41 # label a
    $null = Wait-Until 'offer the log action for the diagnostic path' {
        (Get-NativeTextLabels) -like 'Enter copy*R reveal in SFTP*L open log at line 11*src/trace.rs'
    }
    Press-Key 0x4c # L
    Wait-Log 'hinted log marker'
    $null = Wait-Until 'diagnostic line selected instead of the column or the last page' {
        (Find-Element 'Showing line 11') -and (Find-Element 'Copy log entry' $button).Current.IsEnabled
    }
    Click 'Close log'
    $null = Wait-Until 'leave the hinted file visible in its SFTP folder' { Find-Element 'trace.rs' $button }
    Click 'Close files'
    $null = Wait-Until 'return to the SSH pane after the hint' { !(Find-Element 'Close files' $button) }
    Invoke-Button (Get-NativePaneAction 'Current directory' 'Open files here')
    Click 'server.log'
    Invoke-SftpEntryAction ('Open full log' + [char]0x2026)
    Wait-Log 'end-of-log'
    Wait-Log ((Shown-Time $summer) + ' ERROR [redacted] late marker')
    Expect-LogStyle
    if (Find-Element 'Copy log entry' $button) { throw 'Copy was offered before highlighting a log entry' }
    if (Find-Element $bookmarkLog $button) { throw 'Bookmark was offered before highlighting a log entry' }
    $null = Wait-Until 'last page has 10,000 lines' { Find-Element ("Lines 9985" + [char]0x2013 + "10000 of 10000") }
    $timestampField = Wait-Until 'log timestamp field' { Find-Element 'Log timestamp' }
    $value = [System.Windows.Automation.ValuePattern]::Pattern
    $timestampField.GetCurrentPattern($value).SetValue('2026-07-01T00:05:00Z')
    Submit-LogField 'Log timestamp'
    $null = Wait-Until 'timestamp jump finds the closest qualifying entry in the out-of-order file' {
        Find-Element 'Showing line 9999'
    }
    Wait-Log 'heartbeat number 9998'
    Wait-Log 'late marker'
    $expectedEntry = @("SSH $endpoint", 'SFTP /shell directory/server.log', 'Line 9999',
        ((Shown-Time $summer) + ' ERROR [redacted] late marker')) -join "`r`n"
    if ($verifyClipboard) { $before = [FixtureClipboard]::GetClipboardSequenceNumber() }
    Click 'Copy log entry'
    $null = Wait-Until 'the clipboard has the remote path, original line and displayed text' {
        $copied = if ($verifyClipboard) { [FixtureClipboard]::ReadNewText($before) } else { Read-ClipboardFixture }
        $copied -ceq $expectedEntry
    }
    $null = Wait-Until 'the SFTP log reports that the entry was copied' { Find-Element 'Copied log entry at line 9999' }

    Click $bookmarkLog
    $bookmarkDialog = Wait-OwnedDialog 'Save SSH log snapshot and bookmark'
    $bookmarkName = 'Rotation incident'
    $bookmarkPath = Join-Path $State 'bookmarked SFTP log.txt'
    $null = Wait-Until 'name the bookmark for the selected SFTP line' {
        [FixtureDialog]::SetEditByValue($bookmarkDialog, 'Line 9999', $bookmarkName)
    }
    $bookmarked = Save-LogTo $bookmarkDialog $bookmarkPath 'SSH log snapshot and bookmark' 'ssh-log-snapshot.txt'
    $bookmarkHeader, $bookmarkBody = $bookmarked -split '\n\n', 2
    if (!$bookmarkHeader.Contains('Captured SFTP file') -or
        $bookmarkBody -cne [IO.File]::ReadAllText($disk, $utf8)) {
        throw 'The bookmark save changed the original SFTP snapshot'
    }
    $listed = & $Cli list-ssh-log-bookmarks $bookmarkPath | ConvertFrom-Json
    if ($LASTEXITCODE -ne 0 -or !$listed.ok -or $listed.result.bookmarks.Count -ne 1 -or
        $listed.result.bookmarks[0].line -ne 9999 -or $listed.result.bookmarks[0].label -cne $bookmarkName) {
        throw "The bookmark save did not preserve the marked line. $($listed | ConvertTo-Json -Compress -Depth 5)"
    }
    $null = Wait-Until 'the SFTP viewer keeps the highlighted line after saving' {
        (Find-Element 'Copy log entry' $button) -and
            (Read-NativeDocumentText (Find-Element 'Log lines')) -like '*9999 *late marker*'
    }
    Go-ToLine 5000
    $null = Wait-Until 'the exact middle line opens directly' { Find-Element 'Showing line 5000' }
    Wait-Log 'heartbeat number 5000'
    Send-NavigationButton Back
    $null = Wait-Until 'go back to the original timestamp jump' { Find-Element 'Showing line 9999' }
    Wait-Log 'late marker'
    Send-NavigationButton Forward
    $null = Wait-Until 'go forward to the exact line selection' { Find-Element 'Showing line 5000' }
    Go-ToLine 10001
    $null = Wait-Until 'a line outside the capture reports the available numbers' {
        Find-Element 'Enter a line number from 1 to 10000.'
    }
    Wait-Log 'heartbeat number 5000'
    Search (Shown-Time $winter)
    $null = Wait-Until 'search uses the displayed winter offset and date' { Find-Element 'Match on line 1' }
    Wait-Log ((Shown-Time $winter) + ' ERROR [redacted] early marker')
    $clock = Wait-Until 'Windows timestamp checkbox' {
        Find-Element 'Windows local timestamps' ([System.Windows.Automation.ControlType]::CheckBox)
    }
    $clock.GetCurrentPattern([System.Windows.Automation.TogglePattern]::Pattern).Toggle()
    Wait-Log "$winter ERROR [redacted] early marker"
    $null = Wait-Until 'the old search result is cleared' { !(Find-Element 'Match on line 1') }
    Search $winter
    $null = Wait-Until 'search uses the original timestamp while local time is off' { Find-Element 'Match on line 1' }
    Click $saveMatches
    $raw = Save-LogTo (Wait-OwnedDialog 'Save SSH log matches') (Join-Path $State 'original-matches.txt') 'SSH log matches' 'ssh-log-matches.txt'
    $header, $rows = $raw -split "\n\n", 2
    if (!$header.Contains('Original log timestamps') -or $rows -cne "Line`tText`n1`t$winter ERROR [redacted] early marker`n") {
        throw 'The export changed the original timestamp or selected the wrong rows'
    }
    $previousStatus = (Find-LogExportStatus).Current.Name
    Click $saveMatches
    $cancelled = Wait-OwnedDialog 'Save SSH log matches'
    if (!$previousStatus -or (Find-LogExportStatus).Current.Name -cne $previousStatus) {
        throw 'The log viewer changed the export status before a destination was chosen'
    }
    $null = Wait-Until 'cancel the match report destination' { [FixtureDialog]::ClickButton($cancelled, 2) }
    $null = Wait-Until 'save is available again after cancelling' {
        $item = Find-Element $saveMatches $button
        $item -and $item.Current.IsEnabled -and !(Find-LogExportStatus)
    }
    Click $saveMatches
    $afterCancel = Save-LogTo (Wait-OwnedDialog 'Save SSH log matches') (Join-Path $State 'matches-after-cancel.txt') 'SSH log matches' 'ssh-log-matches.txt'
    if ($afterCancel -cne $raw) { throw 'Cancelling and retrying changed the search report' }
    $clock = Find-Element 'Windows local timestamps' ([System.Windows.Automation.ControlType]::CheckBox)
    $clock.GetCurrentPattern([System.Windows.Automation.TogglePattern]::Pattern).Toggle()
    Wait-Log ((Shown-Time $winter) + ' ERROR [redacted] early marker')
    $field = Wait-Until 'log query field' { Find-Element 'Find in log snapshot' }
    $field.GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern).SetValue('[redacted]')
    Submit-LogField 'Find in log snapshot'
    $null = Wait-Until 'whole-file match on first line' { Find-Element 'Match on line 1' }
    Wait-Log 'early marker'
    Click 'Saved searches'
    Click ('Save current' + [char]0x2026)
    $name = Wait-Until 'name the literal SFTP query' { Find-Element 'Saved search name' }
    $name.GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern).SetValue('Review markers')
    Click 'Save search'
    $null = Wait-Until 'SFTP query saved' { Find-Element 'Use saved search Review markers' $button }
    Click 'Close saved searches'
    Submit-LogField 'Find in log snapshot'
    $null = Wait-Until 'next match on later page' { Find-Element 'Match on line 9999' }
    Wait-Log 'late marker'
    Click 'Previous match'
    Wait-Log 'early marker'

    Click 'Show matches'
    $null = Wait-Until 'the results list includes both distant matches' {
        (Find-Element "Matches 1${dash}2 of 2") -and (Find-Element 'Open matching line 1' $button) -and
            (Find-Element 'Open matching line 9999' $button)
    }
    Click 'Open matching line 9999'
    $null = Wait-Until 'selecting a result opens the matching line in context' {
        Find-Element 'Match on line 9999'
    }
    Wait-Log 'heartbeat number 9998'
    Wait-Log 'end-of-log'
    Click 'Back to matches'
    $null = Wait-Until 'the results remain available before export' {
        Find-Element "Matches 1${dash}2 of 2"
    }
    Click 'Open matching line 1'
    Wait-Log 'early marker'
    Click 'Back to matches'
    $snapshotPath = Join-Path $State 'remote-log-snapshot.txt'
    $originalBody = [IO.File]::ReadAllText($disk, $utf8)
    Click ('Save log snapshot' + [char]0x2026)
    $dialog = Wait-OwnedDialog 'Save SSH log snapshot'
    $delta = ((1..26 | ForEach-Object { "$summer live append $_" }) -join "`n") +
        "`n$summer ERROR [redacted] arrived during save`n"
    [IO.File]::AppendAllText($disk, $delta, $utf8)
    $saved = Save-LogTo $dialog $snapshotPath 'SSH log snapshot' 'ssh-log-snapshot.txt'
    $header, $body = $saved -split '\n\n', 2
    $expectedHeader = @('w11term SSH log snapshot', "SSH $endpoint", 'SFTP log /shell directory/server.log',
        'Captured SFTP file', 'Original log timestamps') -join "`n"
    if ($header -cne $expectedHeader -or $body -cne $originalBody) {
        throw 'The full snapshot did not preserve the exact original capture and source metadata'
    }

    Click $saveMatches
    $dialog = Wait-OwnedDialog 'Save SSH log matches'
    $export = Save-LogTo $dialog (Join-Path $State 'local-matches.txt') 'SSH log matches' 'ssh-log-matches.txt'
    $header, $rows = $export -split "\n\n", 2
    foreach ($expected in 'w11term SSH log matches', "SSH $endpoint", 'SFTP log /shell directory/server.log',
              'Captured 10000 lines', 'Log timestamps in Windows local time',
              "Search${dot}Literal${dot}Ignore case", 'Query [redacted]') {
        if (!$header.Contains($expected)) { throw "Match report omitted '$expected': $header" }
    }
    $expectedRows = "Line`tText`n1`t" + (Shown-Time $winter) + " ERROR [redacted] early marker`n" +
        "9999`t" + (Shown-Time $summer) + " ERROR [redacted] late marker`n"
    if ($rows -cne $expectedRows) {
        throw "The report omitted a match on another page or included live output: $rows"
    }
    Click ('Save with context' + [char]0x2026)
    $dialog = Wait-OwnedDialog 'Save SSH log matches with context'
    $export = Save-LogTo $dialog (Join-Path $State 'local-context.txt') 'SSH log matches with context' 'ssh-log-context.txt'
    $header, $rows = $export -split "\n\n", 2
    $body = @($rows.TrimEnd("`n") -split "\n")
    $numbers = ($body | Select-Object -Skip 1 | ForEach-Object { ($_ -split "`t", 2)[0] }) -join ','
    if (!$header.Contains('w11term SSH log matches with context') -or
        !$header.Contains('Captured 10000 lines') -or
        !$header.Contains("Context${dot}3 lines before and after") -or
        $numbers -cne '1,2,3,4,9996,9997,9998,9999,10000' -or
        $body[0] -cne "Line`tKind`tShortened`tText" -or
        $body[1] -cne ("1`tmatch`tno`t" + (Shown-Time $winter) + ' ERROR [redacted] early marker') -or
        $body[-2] -cne ("9999`tmatch`tno`t" + (Shown-Time $summer) + ' ERROR [redacted] late marker') -or
        $body[-1] -cne "10000`tcontext`tno`tend-of-log") {
        throw 'The context report changed the match text or included uncaptured live output'
    }
    Click 'Back to log'

    Click 'Next page'
    Wait-Log 'heartbeat number 49'
    Click 'Last page'
    Wait-Log 'end-of-log'
    Click 'First page'
    Wait-Log 'early marker'
    Click 'Back in log'
    Wait-Log 'end-of-log'
    Click 'First page'
    Wait-Log 'early marker'
    $null = Wait-Until 'a new page replaces the forward branch' {
        $next = Find-Element 'Forward in log' $button
        $next -and !$next.Current.IsEnabled
    }
    $notice = 'New log output (' + $utf8.GetByteCount($delta) + ' bytes). Follow to see it.'
    $null = Wait-Until 'paused log notices new bytes' { Find-Element $notice }
    Wait-Log 'early marker'
    if (Find-Element 'Pause follow' $button) { throw 'The log started following while paused' }

    Search 'missing from the capture'
    $null = Wait-Until 'an empty search leaves no browsable matches' {
        $show = Find-Element 'Show matches' $button
        $show -and !$show.Current.IsEnabled -and (Find-Element 'No matching line in this snapshot')
    }
    Search 'heartbeat number'
    Click 'Show matches'
    $null = Wait-Until 'a new search creates its own results list' {
        (Find-Element "Matches 1${dash}12 of 9997") -and (Find-Element 'Open matching line 2' $button) -and
            !(Find-Element 'Open matching line 1' $button)
    }
    Open-LongestLogGap '1 min 15 s' 'end' 5000
    $null = Wait-Until 'the gap jumps beyond the displayed matches' { Find-Element 'Match on line 5000' }
    Wait-Log 'heartbeat number 5000'
    Click 'Back to matches'
    $null = Wait-Until 'the first page remains available after following a gap link' {
        (Find-Element "Matches 1${dash}12 of 9997") -and (Find-Element 'Open start of gap 1 at line 4999')
    }
    Click 'Next results'
    $null = Wait-Until 'the second match results page opens' {
        Find-Element "Matches 13${dash}24 of 9997"
    }
    Click 'Open matching line 15'
    Wait-Log 'heartbeat number 15'
    Click 'Back to matches'
    $null = Wait-Until 'back restores the same results page after opening context' {
        (Find-Element "Matches 13${dash}24 of 9997") -and (Find-Element 'Open matching line 15' $button)
    }
    Click 'Back to log'
    Click 'Follow log'
    Wait-Log ((Shown-Time $summer) + ' live append 26')
    $null = Wait-Until 'following a new capture clears paused navigation history' {
        $back = Find-Element 'Back in log' $button
        $forward = Find-Element 'Forward in log' $button
        $back -and $forward -and !$back.Current.IsEnabled -and !$forward.Current.IsEnabled
    }
    $null = Wait-Until 'the last line was brought into the viewport' {
        $field = Find-Element 'Log lines'
        if ($field) {
            $scroll = Find-NativeVerticalScroll $field
            $scroll -and $scroll.Current.VerticalScrollPercent -ge 99.5
        }
    }
    Go-ToLine 2
    $null = Wait-Until 'jumping to a line pauses follow' {
        (Find-Element 'Showing line 2') -and (Find-Element 'Follow log' $button)
    }
    Wait-Log 'early marker'
    [IO.File]::WriteAllText($disk, "new log file`n", $utf8)
    $null = Wait-Until 'shorter file while paused' {
        Find-Element 'The remote log became shorter. Follow to open the current log.'
    }
    Wait-Log 'early marker'
    Click 'Follow log'
    Wait-Log 'new log file'
    $null = Wait-Until 'truncation marker' {
        Find-Element 'Log became shorter. Line numbering restarted.'
    }

    # A different file with the same length must reset the document, too.
    [IO.File]::Move($disk, "$disk.previous")
    [IO.File]::WriteAllText($disk, "same size ok`n", $utf8)
    Wait-Log 'same size ok'
    $null = Wait-Until 'replacement marker' {
        Find-Element 'Log was replaced or rewritten. Line numbering restarted.'
    }
    $field = Wait-Until 'live file search' { Find-Element 'Find in log snapshot' }
    $field.GetCurrentPattern($value).SetValue('same size')
    Click 'Pause on next match'
    Click 'Cancel pause on match'
    [IO.File]::AppendAllText($disk, "same size after cancel`n", $utf8)
    Wait-Log 'same size after cancel'
    Click 'Pause on next match'
    $null = Wait-Until 'watch remains live despite old matches' { Find-Element 'Following until the next match' }
    $field.GetCurrentPattern($value).SetValue('SAME SIZE')
    Click 'Pause on next match'
    $null = Wait-Until 'editing cancels the old watch and allows rearming' { Find-Element 'Cancel pause on match' $button }
    [IO.File]::AppendAllText($disk, 'same size split', $utf8)
    Wait-Log 'same size split'
    if (!(Find-Element 'Cancel pause on match' $button)) { throw 'An incomplete SFTP log line fired the watch' }
    [IO.File]::AppendAllText($disk, " over appends`nsame size next`n" + ("later output`n" * 100), $utf8)
    $null = Wait-Until 'a burst pauses on its first complete match outside the last page' {
        (Find-Element "Paused on match${dot}line 3") -and
            (Find-Element 'Follow log' $button) -and (Find-Element 'Copy log entry' $button)
    }
    Wait-Log 'same size split over appends'
    Submit-LogField 'Find in log snapshot'
    $null = Wait-Until 'the next match is available in the same captured batch' { Find-Element 'Match on line 4' }
    Click 'Follow log'
    Wait-Log 'later output'
    Click 'Pause on next match'
    $null = Wait-Until 'the watch is ready before truncation' { Find-Element 'Following until the next match' }
    [IO.File]::WriteAllText($disk, "same size after rotation`n", $utf8)
    $null = Wait-Until 'a fresh file restarts the armed search at line one' {
        (Find-Element "Paused on match${dot}line 1") -and (Find-Element 'Follow log' $button)
    }
    Wait-Log 'same size after rotation'
    Click 'Follow log'
    Click 'Pause on next match'
    $null = Wait-Until 'the watch is ready for a long entry' { Find-Element 'Following until the next match' }
    $longLine = "start " + ([string][char]0x96ea * 2600) + " same size late marker " + ('x' * 2200) + " end"
    [IO.File]::AppendAllText($disk, "$longLine`n", $utf8)
    $null = Wait-Until 'the new match is beyond the normal display limit' {
        Find-Element "Paused on match${dot}line 2"
    }
    Wait-Log 'same size late marker'
    $matchJournal = Control @('events','--pane',"$($pane.id)",'--kind','ssh-log-match','--timeout','0')
    $matchesFound = @($matchJournal.journal.events)
    if (($matchesFound.data.line -join ',') -cne '3,1,2') {
        throw 'Expected one SFTP log alert for each completed match, including the first line after rotation'
    }
    foreach ($entry in $matchesFound) {
        if ($entry.data.source -cne 'sftp' -or $entry.data.connection -ne $pane.connection_generation -or
            (($entry.data.PSObject.Properties.Name | Sort-Object) -join ',') -cne 'connection,line,source') {
            throw 'Unexpected SFTP log alert metadata'
        }
    }
    $expectedEntry = @("SSH $endpoint", 'SFTP /shell directory/server.log', 'Line 2', $longLine) -join "`r`n"
    if ($verifyClipboard) { $before = [FixtureClipboard]::GetClipboardSequenceNumber() }
    Click 'Copy log entry'
    $null = Wait-Until 'copy includes the entire selected row beyond both preview edges' {
        $copied = if ($verifyClipboard) { [FixtureClipboard]::ReadNewText($before) } else { Read-ClipboardFixture }
        $copied -ceq $expectedEntry
    }
    Click 'Previous match'
    $null = Wait-Until 'navigate away from the long entry' { Find-Element 'Match on line 1' }
    Send-NavigationButton Back
    Wait-Log 'same size late marker'
    $null = Wait-Until 'restore the search hit and its context' { Find-Element 'Match on line 2' }
    Click 'Forward in log'
    $null = Wait-Until 'return to the earlier match' { Find-Element 'Match on line 1' }
    Click 'Next match'
    Wait-Log 'same size late marker'
    Click 'Show matches'
    $null = Wait-Until 'match list has its own navigation' { Find-Element 'Open matching line 2' $button }
    Send-NavigationButton Back
    Send-NavigationButton Forward
    Click 'Open matching line 2'
    Wait-Log 'same size late marker'
    Click 'Move to window'
    $reader = Wait-LogSnapshot 'server.log' 'same size late marker'
    try {
        $readerWindow = [IntPtr]$reader.Current.NativeWindowHandle
        $null = Wait-Until 'move returns the original window to the file list' {
            (Find-Element 'server.log' $button) -and !(Find-Element 'Close log' $button)
        }
        $null = Wait-Until 'the detached log retains the active search and late selection' {
            $filter = Find-ReaderItem 'Filter log snapshot'
            $filter -and $filter.GetCurrentPattern($value).Current.Value -ceq 'SAME SIZE' -and
                (Find-ReaderItem "Match 2 of 2${dot}Line 2") -and !(Find-ReaderItem 'Follow sidebar')
        }
        # Changing the fixture must not change either the retained bytes or the hit index.
        [IO.File]::WriteAllText($disk, "new generation after detaching`n", $utf8)
        Invoke-Button (Find-ReaderItem 'Previous match')
        $null = Wait-Until 'detached navigation still reads the old file after replacement' {
            (Find-ReaderItem "Match 1 of 2${dot}Line 1") -and
                (Read-DisplayedHealthLog $readerWindow) -like '*same size after rotation*'
        }
        Invoke-Button (Find-ReaderItem 'Next match')
        $null = Wait-Until 'later text on the original line still matches' {
            (Read-DisplayedHealthLog $readerWindow) -like '*same size late marker*'
        }
    } finally {
        $reader.GetCurrentPattern([System.Windows.Automation.WindowPattern]::Pattern).Close()
    }
    Click 'Close files'
    $null = Wait-Until 'close the file drawer before opening a log by path' { !(Find-Element 'Close files' $button) }
    $direct = 'night shift [1].log'
    [IO.File]::WriteAllText((Join-Path (Split-Path -Parent $disk) $direct), "direct log marker`n", $utf8)
    $openLog = 'Open SFTP log' + [char]0x2026
    Run-PaletteAfterDialog $openLog
    $path = Wait-Until 'path for the active SSH connection' { Find-Element 'Remote log path' }
    $path.GetCurrentPattern($value).SetValue('/shell directory/')
    $null = Wait-Until 'reject a folder with no filename' {
        (Find-Element 'Include the filename') -and !(Find-Element 'Open log' $button).Current.IsEnabled
    }
    $path.GetCurrentPattern($value).SetValue($direct)
    Click 'Open log'
    Wait-Log 'direct log marker'
    Click 'Close log'
    $null = Wait-Until 'the log folder stays open' { Find-Element $direct $button }
    Run-PaletteAfterDialog $openLog
    $path = Wait-Until 'request a missing log' { Find-Element 'Remote log path' }
    $path.GetCurrentPattern($value).SetValue('/shell directory/missing.log')
    Click 'Open log'
    $null = Wait-Until 'report the missing file without reopening the last log' {
        (Find-Element 'No entry named missing.log in this directory') -and !(Find-Element 'Close log' $button)
    }
    Click 'Close files'
    $null = Wait-Until 'close files before reopening a recent log' { !(Find-Element 'Close files' $button) }
    [IO.File]::AppendAllText((Join-Path (Split-Path -Parent $disk) $direct), "freshly appended entry`n", $utf8)
    Run-Palette ('Find recent SFTP log' + [char]0x2026) -Enter
    $recent = Wait-PickerEditor 'Search recent SFTP logs' 'recent logs on this SSH connection'
    $recent.GetCurrentPattern($value).SetValue('missing')
    $null = Wait-Until 'failed opens stay out of recent logs' { Find-Element 'No matching recent SFTP logs' }
    $recent.GetCurrentPattern($value).SetValue('^/shell nshft')
    $null = Wait-Until 'find a literal remote path by folder and filename' {
        Find-Element "/shell directory/$direct" $button
    }
    Press-Key 13
    Wait-Log 'freshly appended entry'
    $null = Wait-Until 'plain Enter still opens a paused snapshot' { Find-Element 'Follow log' $button }
    Click 'Close log'
    $null = Wait-Until 'return to the current remote folder' { Find-Element $direct $button }
    $current = (Control @('list')).sessions | Where-Object id -eq $pane.id
    if (!$current.active -or $current.connection_generation -ne $pane.connection_generation) {
        throw 'The log viewer changed the selected SSH connection'
    }

    Close-FixtureApp $app
    $app = $null
    $pickerLog = [IO.File]::ReadAllText($guiLog)
    if (!$pickerLog.Contains('w11term SFTP log match picker: calling Show') -or
        !$pickerLog.Contains('w11term SFTP log match picker: Show returned')) {
        throw 'The native save dialog did not record its Show boundaries'
    }
    $search = & $Cli search-ssh-log $snapshotPath --original-timestamps '[redacted]' | ConvertFrom-Json
    if ($LASTEXITCODE -ne 0 -or !$search.ok -or $search.result.endpoint -cne $endpoint -or
        $search.result.source -cne 'SFTP log /shell directory/server.log' -or
        $search.result.retained_lines -ne 10000 -or $search.result.match_count -ne 2 -or
        $search.result.matches[1].line -ne 9999 -or
        $search.result.matches[1].text -cne "$summer ERROR [redacted] late marker") {
        throw 'Offline CLI search lost the original SFTP source, line number, or timestamp'
    }
    $guiLog = Join-Path $State 'offline-gui.log'
    $appStartedAt = Get-Date
    $app = Start-Process -FilePath $Gui -ArgumentList @('--open-health-log',('"' + $bookmarkPath + '"'),'--line','9999') -WindowStyle Hidden -PassThru -RedirectStandardError $guiLog
    $null = $app.Handle
    $window = Wait-InputWindow
    $null = Wait-Until 'the saved SFTP log opens offline at the original line' {
        (Find-Element 'Saved SSH log snapshot') -and (Find-Element 'Captured SFTP file') -and
            (Find-Element 'SFTP log /shell directory/server.log') -and (Find-Element 'Opened at line 9999') -and
            (Read-DisplayedHealthLog $window) -like '*9999  *late marker*'
    }
    $null = Wait-Until 'the offline control pipe' { Test-Path -LiteralPath (Get-ControlManifestPath $app.Id) }
    if ((Control @('list')).sessions.Count -ne 0) { throw 'Opening a saved SFTP snapshot created a terminal session' }
    Set-NativeExpansion 'Log bookmarks' $true
    $null = Wait-Until 'the named SFTP bookmark is visible offline' {
        (Find-Element 'Open bookmark line 9999' $button) -and (Find-Element "${bookmarkName}${dot}Line 9999")
    }
    Click 'Saved searches'
    $filter = Wait-Until 'filter the same saved queries offline' { Find-Element 'Filter saved searches' }
    $filter.GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern).SetValue('redacted')
    Click 'Use saved search Review markers'
    $null = Wait-Until 'saved literal searches the original capture without a connection' {
        (Find-Element "Match 1 of 2${dot}line 1") -and !(Find-Element 'Filter saved searches')
    }
    Click 'Saved searches'
    Click 'Remove saved search Review markers'
    Click 'Confirm removal'
    $null = Wait-Until 'explicit removal in offline viewer' {
        (Find-Element 'Search removed.') -and !(Find-Element 'Use saved search Review markers' $button)
    }
    if ((Control @('list')).sessions.Count -ne 0) { throw 'Offline search started a connection' }
} catch {
    $failure = $_
    $details = @($failure.Exception.Message, $failure.ScriptStackTrace)
    if ($app) {
        try {
            if ($app.HasExited) {
                $exitCode = $app.ExitCode
                $status = if ($null -eq $exitCode) { 'unavailable' } else { "$exitCode (0x$('{0:X8}' -f $exitCode))" }
                $details += "w11term PID $($app.Id) exit status: $status"
                $details += Find-LogFixtureFault $app.Id $appStartedAt
            } else {
                $details += "w11term PID $($app.Id) was still running"
            }
        } catch {
            $details += "Process diagnostics failed: $($_.Exception.Message)"
        }
    }
    $report = $details -join [Environment]::NewLine
    Preserve-LogFixtureFailure $report $guiLog
    throw $report
} finally {
    if ($app) { Close-FixtureApp $app }
}
