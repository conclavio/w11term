[CmdletBinding()]
param([Parameter(Mandatory)][string]$Gui, [Parameter(Mandatory)][string]$Cli,
      [Parameter(Mandatory)][string]$State)
$ErrorActionPreference = 'Stop'
. (Join-Path $PSScriptRoot 'support/native-ui.ps1')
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
$profiles = Join-Path $State 'profiles.json'
$button = [System.Windows.Automation.ControlType]::Button
$fixture = [IO.File]::ReadAllText((Join-Path $State 'fixture-root'))
$disk = Join-Path (Join-Path $fixture 'shell directory') 'server.log'
$utf8 = [Text.UTF8Encoding]::new($false)
$invariant = [Globalization.CultureInfo]::InvariantCulture
$winter = '2026-01-01T00:05:00.001020300Z'
$summer = '2026-07-01T00:05:00.001020300Z'
$saveMatches = 'Save matches' + [char]0x2026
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
    Click 'Go to line'
}

function Save-MatchesTo([IntPtr]$Dialog, [string]$Path, [switch]$WithContext) {
    $suggested = if ($WithContext) { 'ssh-log-context.txt' } else { 'ssh-log-matches.txt' }
    $null = Wait-Until 'choose the match report destination' {
        [FixtureDialog]::SetFilename($Dialog, $Path, $suggested)
    }
    $null = Wait-Until 'accept the match report destination' { [FixtureDialog]::ClickButton($Dialog, 1) }
    $saved = Wait-Until 'the complete match report exists' {
        if ([IO.File]::Exists($Path)) { [IO.File]::ReadAllText($Path, [Text.UTF8Encoding]::new($false, $true)) }
    }
    $notice = @{ Text = '' }
    $prefix = if ($WithContext) { 'Saved SSH log matches with context to ' } else { 'Saved SSH log matches to ' }
    try {
        $null = Wait-Until 'the log dialog reports the completed export' {
            $root = [System.Windows.Automation.AutomationElement]::FromHandle($window)
            $status = $root.FindFirst(
                [System.Windows.Automation.TreeScope]::Descendants,
                [System.Windows.Automation.PropertyCondition]::new(
                    [System.Windows.Automation.AutomationElement]::AutomationIdProperty, 'sftp-log-status'))
            if (!$status) { return }
            $notice.Text = $status.Current.Name
            $notice.Text.StartsWith($prefix, [StringComparison]::Ordinal) -and
                [FixtureDialog]::SameFile($Path, $notice.Text.Substring($prefix.Length))
        }
    } catch {
        throw "$($_.Exception.Message). Expected the saved file '$Path'. Last observed status '$($notice.Text)'."
    }
    $saved
}

$app = Start-Process -FilePath $Gui -ArgumentList @('--profiles',('"' + $profiles + '"'),'--profile','palette-ssh') -WindowStyle Hidden -PassThru -RedirectStandardError (Join-Path $State 'gui.log')
try {
    $window = Wait-InputWindow
    $null = Wait-Until 'control pipe' { Test-Path -LiteralPath (Get-ControlManifestPath $app.Id) }
    $pane = (Control @('list')).sessions[0]
    $null = Control @('wait-for-text','--pane',"$($pane.id)",'--timeout','15','src/trace.rs')
    Invoke-Button (Get-NativeMenuAction 'Tab menu' 'Open files here' -Submenu 'Panes')
    Click 'server.log'
    Invoke-SftpEntryAction ('Open full log' + [char]0x2026)
    Wait-Log 'end-of-log'
    Wait-Log ((Shown-Time $summer) + ' ERROR [redacted] late marker')
    Expect-LogStyle
    if (Find-Element 'Copy log entry' $button) { throw 'Copy was offered before highlighting a log entry' }
    $null = Wait-Until 'last page has 10,000 lines' { Find-Element ("Lines 9985" + [char]0x2013 + "10000 of 10000") }
    $timestampField = Wait-Until 'log timestamp field' { Find-Element 'Log timestamp' }
    $value = [System.Windows.Automation.ValuePattern]::Pattern
    $timestampField.GetCurrentPattern($value).SetValue('2026-07-01T00:05:00Z')
    Click 'Go to time'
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
    Go-ToLine 5000
    $null = Wait-Until 'the exact middle line opens directly' { Find-Element 'Showing line 5000' }
    Wait-Log 'heartbeat number 5000'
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
    $raw = Save-MatchesTo (Wait-OwnedDialog 'Save SSH log matches') (Join-Path $State 'original-matches.txt')
    $header, $rows = $raw -split "\n\n", 2
    if (!$header.Contains('Original log timestamps') -or $rows -cne "Line`tText`n1`t$winter ERROR [redacted] early marker`n") {
        throw 'The export changed the original timestamp or selected the wrong rows'
    }
    Click $saveMatches
    $cancelled = Wait-OwnedDialog 'Save SSH log matches'
    $null = Wait-Until 'cancel the match report destination' { [FixtureDialog]::ClickButton($cancelled, 2) }
    $null = Wait-Until 'save is available again after cancelling' {
        $item = Find-Element $saveMatches $button
        $item -and $item.Current.IsEnabled
    }
    $clock = Find-Element 'Windows local timestamps' ([System.Windows.Automation.ControlType]::CheckBox)
    $clock.GetCurrentPattern([System.Windows.Automation.TogglePattern]::Pattern).Toggle()
    Wait-Log ((Shown-Time $winter) + ' ERROR [redacted] early marker')
    Search '[redacted]'
    $null = Wait-Until 'whole-file match on first line' { Find-Element 'Match on line 1' }
    Wait-Log 'early marker'
    Click 'Next match'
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
    Click $saveMatches
    $dialog = Wait-OwnedDialog 'Save SSH log matches'
    $delta = ((1..26 | ForEach-Object { "$summer live append $_" }) -join "`n") +
        "`n$summer ERROR [redacted] arrived during save`n"
    [IO.File]::AppendAllText($disk, $delta, $utf8)
    $export = Save-MatchesTo $dialog (Join-Path $State 'local-matches.txt')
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
    $export = Save-MatchesTo $dialog (Join-Path $State 'local-context.txt') -WithContext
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
    Click 'Close log'
    $null = Wait-Until 'return to file list' { Find-Element 'server.log' $button }
    $current = (Control @('list')).sessions | Where-Object id -eq $pane.id
    if (!$current.active -or $current.connection_generation -ne $pane.connection_generation) {
        throw 'The log viewer changed the selected SSH connection'
    }
} catch {
    throw "$($_.Exception.Message)$([char]10)$($_.ScriptStackTrace)"
} finally {
    Close-FixtureApp $app
}
