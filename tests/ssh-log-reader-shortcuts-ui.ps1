[CmdletBinding()]
param([Parameter(Mandatory)][string]$Gui, [Parameter(Mandatory)][string]$Cli,
      [Parameter(Mandatory)][string]$State)
$ErrorActionPreference = 'Stop'
. (Join-Path $PSScriptRoot 'support/native-ui.ps1')
. (Join-Path $PSScriptRoot 'support/profile-controls.ps1')
. (Join-Path $PSScriptRoot 'support/ssh-log-follow.ps1')
. (Join-Path $PSScriptRoot 'support/log-snapshot.ps1')
Add-Type -Path (Join-Path $PSScriptRoot 'support/save-dialog.cs')
$env:W11TERM_DATA_DIR = Join-Path $State 'data'
$env:W11TERM_SETTINGS_PATH = Join-Path $State 'appearance.json'
$env:W11TERM_TEST_COPY_FILE = Join-Path $State 'local-copy.txt'
$env:W11TERM_EXPORT_SMOKE_DIR = Join-Path $State 'exports'
$null = [IO.Directory]::CreateDirectory($env:W11TERM_EXPORT_SMOKE_DIR)
$log = Join-Path $State 'offline-journal.txt'
$longEntry = 'event needle two ' + ('z' * 9000) + [char]0x96ea + ' needle at end of full entry'
$jsonEntry = 'event needle one {"id":1234567890123456789012,"id":1.200e+5,"items":[true,false],"request_id":"Req.abc-123"}'
$dot = ' ' + [char]0xb7 + ' '
$dash = [char]0x2013
# The reader defaults to the Windows clock, including when reopening a file
# saved with the server's timestamps. Cross a repeated hour in the source.
$startStamp = '2026-11-01T01:59:59.500-04:00'
$endStamp = '2026-11-01T01:00:00.750-05:00'
function Get-ReaderTimestamp([string]$Stamp) {
    $culture = [Globalization.CultureInfo]::InvariantCulture
    [DateTimeOffset]::Parse($Stamp, $culture).ToLocalTime().ToString('yyyy-MM-ddTHH:mm:ss.fffzzz', $culture)
}
$lines = @(
    'w11term SSH log snapshot', 'SSH test@example:2222', 'System journal',
    'Recent entries', 'Original log timestamps', '',
    '2026-11-01T01:59:59.375-04:00 event start',
    "$startStamp event warming up", $jsonEntry,
    "$endStamp event intervening context",
    'event running request_id=Req.abc-123', $longEntry, 'event finished ReqXabc-123', ''
)
[IO.File]::WriteAllText($log, ($lines -join [char]10))

function Press-ReaderKey([uint32]$Key, [string]$Focus = 'Filter log snapshot') {
    # Two top-level windows share the process. Only post to the focused
    # input HWND if it belongs to this reader, never the main window.
    $target = Wait-Until 'keyboard focus inside the detached reader' {
        try {
            $field = Find-ReaderItem $Focus
            if (!$field) { return }
            if (!$field.Current.HasKeyboardFocus) { $field.SetFocus(); return }
            $focused = [FixtureMessages]::FocusedWindow($readerWindow, $app.Id)
            if ($focused -ne [IntPtr]::Zero -and [FixtureMessages]::WindowRoot($focused) -eq $readerWindow) {
                return $focused
            }
        } catch {
            if (!(Test-RetiredNativeProvider $_)) { throw }
        }
    }
    foreach ($message in 0x100,0x101) {
        if (![FixtureMessages]::PostKey($target, $message, $Key)) { throw "Failed to post $Key to the reader" }
    }
}

function Invoke-ReaderAction([string]$Name) {
    $null = Wait-Until "invoke '$Name' in the detached reader" {
        try {
            $action = Find-ReaderItem $Name
            if (!$action -or !$action.Current.IsEnabled) { return }
            Invoke-Button $action
            $true
        } catch {
            if (!(Test-RetiredNativeProvider $_)) { throw }
        }
    }
}

function Invoke-ReaderCopy([string]$Name) {
    # Scope the native menu lookup to the detached reader.
    $window = $readerWindow
    Invoke-NativeMenuAction 'More log copy options' $Name
}

function Assert-ReaderSave([string]$Name, [string]$Page, [string]$File, [string]$Expected, [string]$Notice, [switch]$Cancel) {
    $before = Read-ClipboardFixture
    # Updating the notice can retire the UIA text provider. Compare both
    # readings to the page verified by the caller, never to a missing document.
    $null = Wait-Until "the verified page is visible before '$Name'" {
        $Page -and (Read-DisplayedHealthLog $readerWindow) -ceq $Page
    }
    # Wait-OwnedDialog must find the picker on the detached window.
    $window = $readerWindow
    $title = 'Save SSH log matches'
    Invoke-ReaderCopy ($Name + [char]0x2026)
    $dialog = Wait-OwnedDialog $title
    $suggestion = Get-ExportSuggestion $dialog 'ssh-log-matches.txt'
    if ($Cancel) {
        $null = Wait-Until 'cancel the reader save dialog' { [FixtureDialog]::ClickButton($dialog, 2) }
        $null = Wait-Until 'reader confirms cancellation' { !(Find-OwnedDialog $title) -and (Find-ReaderItem 'Save canceled.') }
        if (Test-Path -LiteralPath (Join-Path $env:W11TERM_EXPORT_SMOKE_DIR $suggestion)) { throw 'Canceled save wrote a file' }
    } else {
        $path = Join-Path $env:W11TERM_EXPORT_SMOKE_DIR $File
        Save-ComparisonDialog $title $path ''
        $null = Wait-Until 'reader confirms the matching line count' { Find-ReaderItem $Notice }
        if ([Convert]::ToBase64String([IO.File]::ReadAllBytes($path)) -cne
            [Convert]::ToBase64String([Text.Encoding]::UTF8.GetBytes($Expected))) {
            throw "Unexpected UTF-8 bytes in '$File'"
        }
    }
    if ((Read-ClipboardFixture) -cne $before) { throw 'Saving changed the clipboard' }
    $null = Wait-Until "the same complete reader page is visible after '$Name'" {
        (Read-DisplayedHealthLog $readerWindow) -ceq $Page
    }
}

function Invoke-ReaderGap([string]$Name) {
    $window = $readerWindow
    Invoke-NativeMenuAction 'Longest gaps between matches' $Name
}

function Wait-ReaderCopy([string]$Expected) {
    $null = Wait-Until 'the isolated copy fixture has the exact requested text' {
        (Read-ClipboardFixture) -ceq $Expected
    }
}

function Wait-ReaderPage([string]$Footer, [string]$Rows, [string]$Query = 'needle') {
    Wait-Until "reader shows $Footer with original rows $Rows" {
        try {
            $field = Find-ReaderItem 'Filter log snapshot'
            if (!$field -or !(Find-ReaderItem $Footer)) { return }
            if ($field.GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern).Current.Value -cne $Query) { return }
            $body = Read-DisplayedHealthLog $readerWindow
            if (!$body) { return }
            $numbers = [regex]::Matches($body, '(\d+)\s+(?:\d{4}-\d{2}-\d{2}T\S+\s+)?event ') | ForEach-Object { $_.Groups[1].Value }
            if (($numbers -join ',') -ceq $Rows) { return $body }
        } catch {
            if (!(Test-RetiredNativeProvider $_)) { throw }
        }
    }
}

$app = Start-Process -FilePath $Gui -ArgumentList @('--open-health-log',('"' + $log + '"')) -WindowStyle Hidden -PassThru -RedirectStandardError (Join-Path $State 'gui.log')
try {
    $window = Wait-InputWindow
    $null = Wait-Until 'offline diagnostic control pipe' { Test-Path -LiteralPath (Get-ControlManifestPath $app.Id) }
    if ((Control @('list')).sessions.Count -ne 0) { throw 'Opening an offline log started a terminal' }
    $original = Wait-Until 'the source window shows the full log before detaching' {
        $body = Read-DisplayedHealthLog $window
        if ($body -like '*event finished*') { $body }
    }
    $null = Wait-ProfileControl 'Pop out log snapshot' ([System.Windows.Automation.ControlType]::Button) -Invoke
    $reader = Wait-LogSnapshot '*' 'event finished'
    try {
        $readerWindow = [IntPtr]$reader.Current.NativeWindowHandle
        $all = Wait-ReaderPage "Lines 1${dash}7 of 7" '1,2,3,4,5,6,7' ''
        Invoke-ReaderAction '2'
        $null = Wait-Until 'click an unselected line number and read only its original entry' {
            (Find-ReaderItem 'Line 2') -and (Read-DisplayedHealthLog $readerWindow) -like '*event warming up*'
        }
        Invoke-ReaderAction 'Back to log'
        if ((Wait-ReaderPage "Lines 1${dash}7 of 7" '1,2,3,4,5,6,7' '') -cne $all) { throw 'Line click changed the original page' }
        if ((Find-ReaderItem 'Back to previous log location').Current.IsEnabled) { throw 'Inspecting a line added an extra history stop' }
        Invoke-ReaderAction '2'
        Invoke-ReaderAction 'Measure from this entry'
        $null = Wait-Until 'elapsed times on both sides of the reference across a repeated hour' {
            $body = Read-DisplayedHealthLog $readerWindow
            $body -like "*$([char]0x2212)0.125 s*" -and $body -like '*+1.25 s*' -and
                $body -like "*$([char]0x2014)*" -and (Find-ReaderItem 'Go to time reference')
        }
        Set-ReaderFilter 'intervening'
        $elapsedPage = Wait-Until 'elapsed time is retained when the reference is filtered out' {
            $body = Read-DisplayedHealthLog $readerWindow
            if ((Find-ReaderItem 'Match 1 of 1') -and $body -like '*+1.25 s*event intervening context*' -and
                    $body -notlike '*event warming up*') { $body }
        }
        $localStart = Get-ReaderTimestamp $startStamp
        $localEnd = Get-ReaderTimestamp $endStamp
        $timedText = "Time from line 2 ($localStart)`r`n4`t+1.25 s`t$localEnd event intervening context"
        [IO.File]::WriteAllText($env:W11TERM_TEST_COPY_FILE, 'before export')
        Assert-ReaderSave 'Save all matches with elapsed times' $elapsedPage -Cancel
        Assert-ReaderSave 'Save all matches with elapsed times' $elapsedPage 'reader-elapsed.txt' $timedText 'Saved 1 matching line.'
        Invoke-ReaderCopy 'Copy all matches with elapsed times'
        Wait-ReaderCopy $timedText
        $null = Wait-Until 'confirmed copying a single complete result' { Find-ReaderItem 'Copied the matching line' }
        Invoke-ReaderAction '4'
        $null = Wait-Until 'elapsed time on a full entry' { Find-ReaderItem '+1.25 s from line 2' }
        Invoke-ReaderAction 'Back to log'
        Invoke-ReaderAction 'Go to time reference'
        $null = Wait-Until 'jump to reference outside the filter' {
            Find-ReaderItem ('Line 2' + $dot + 'Showing 1' + $dash + '7 of 7')
        }
        Invoke-ReaderAction 'Back to previous log location'
        $null = Wait-Until 'Back returns to the filtered time measurement' {
            (Find-ReaderItem 'Match 1 of 1') -and (Read-DisplayedHealthLog $readerWindow) -like '*+1.25 s*'
        }
        Invoke-ReaderAction 'Clear time reference'
        $null = Wait-ReaderPage 'Match 1 of 1' '4' 'intervening'
        if (Find-ReaderItem 'Longest gaps between matches') { throw 'Offered gaps for a single line' }
        Set-ReaderFilter '2026-'
        $timed = Wait-ReaderPage "Matches 1${dash}3 of 3" '1,2,4' '2026-'
        Invoke-ReaderGap "1.250 s${dot}End at line 4"
        $end = Wait-ReaderPage "Match 3 of 3${dot}Line 4" '2,3,4,5,6,7' '2026-'
        Invoke-ReaderGap "1.250 s${dot}Start at line 2"
        $null = Wait-ReaderPage "Match 2 of 3${dot}Line 2" '1,2,3,4,5,6,7' '2026-'
        Invoke-ReaderAction 'Back to previous log location'
        if ((Wait-ReaderPage "Match 3 of 3${dot}Line 4" '2,3,4,5,6,7' '2026-') -cne $end) { throw 'Back lost the end of the gap' }
        Invoke-ReaderAction 'Back to previous log location'
        if ((Wait-ReaderPage "Matches 1${dash}3 of 3" '1,2,4' '2026-') -cne $timed) { throw 'Back lost the timed matches' }
        Set-ReaderFilter 'needle'
        $results = Wait-ReaderPage "Matches 1${dash}2 of 2" '3,6'
        Invoke-ReaderAction '6'
        $null = Wait-Until 'second filtered result opens original line 6 directly' {
            (Find-ReaderItem 'Line 6') -and (Find-ReaderItem 'Part 1 of 2')
        }
        Send-NavigationButton Back -Target $readerWindow
        if ((Wait-ReaderPage "Matches 1${dash}2 of 2" '3,6') -cne $results) { throw 'Line click changed the filtered results' }
        Assert-ReaderContrast $reader -CheckSearchHighlight

        $jump = Find-ReaderItem 'Log line number or timestamp'
        $jump.GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern).SetValue('#3')
        Invoke-ReaderAction 'Go to match'
        $null = Wait-Until 'an invalid match explains the valid range' { Find-ReaderItem 'Enter a match from #1 to #2.' }
        $null = Wait-ReaderPage "Matches 1${dash}2 of 2" '3,6'
        $jump = Find-ReaderItem 'Log line number or timestamp'
        $jump.GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern).SetValue('#2')
        Invoke-ReaderAction 'Go to match'
        $second = Wait-ReaderPage "Match 2 of 2${dot}Line 6" '4,5,6,7'
        if ($second.Contains('end of full entry')) { throw 'Expected a shortened line in the reader' }
        Invoke-ReaderCopy 'Copy line number'
        Wait-ReaderCopy '6'
        Invoke-ReaderAction 'View full entry'
        $null = Wait-Until 'first section of the full entry, without the surrounding page' {
            (Find-ReaderItem 'Part 1 of 2') -and (Read-DisplayedHealthLog $readerWindow) -like '*event needle two*'
        }
        Invoke-ReaderAction 'Next part'
        if (Find-ReaderItem 'Format JSON') { throw 'Unexpected JSON control for a plain entry' }
        $null = Wait-Until 'last section includes the end of the entry' {
            (Find-ReaderItem 'Part 2 of 2') -and (Read-DisplayedHealthLog $readerWindow) -like '*end of full entry*'
        }
        $find = Find-ReaderItem 'Find in entry'
        $find.GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern).SetValue('needle')
        $null = Wait-Until 'entry search starts at the first occurrence' {
            (Read-DisplayedHealthLog $readerWindow) -like '*event needle two*'
        }
        Press-ReaderKey 0x72 'Find in entry'
        $null = Wait-Until 'F3 stays inside the selected entry and finds the second occurrence' {
            (Read-DisplayedHealthLog $readerWindow) -like '*needle at end of full entry*'
        }
        Invoke-ReaderAction 'Find in log'
        $null = Wait-ReaderPage "Matches 1${dash}2 of 2" '3,6'
        $case = Find-ReaderItem 'Match case'
        if ($case.GetCurrentPattern([System.Windows.Automation.TogglePattern]::Pattern).Current.ToggleState -ne 'On') {
            throw 'Whole-log search lost the entry search case setting'
        }
        foreach ($i in 1,2) {
            Send-NavigationButton Back -Target $readerWindow
            $null = Wait-Until 'Back restores the second occurrence inside the original full entry' {
                $field = Find-ReaderItem 'Find in entry'
                $field -and $field.GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern).Current.Value -ceq 'needle' -and
                    (Read-DisplayedHealthLog $readerWindow) -like '*needle at end of full entry*'
            }
            if ($i -eq 1) {
                Send-NavigationButton Forward -Target $readerWindow
                $null = Wait-ReaderPage "Matches 1${dash}2 of 2" '3,6'
            }
        }
        Invoke-ReaderAction 'Next occurrence'
        $null = Wait-Until 'entry search wrapped to the first occurrence' {
            (Find-ReaderItem 'Wrapped to start') -and (Read-DisplayedHealthLog $readerWindow) -like '*event needle two*'
        }
        Press-ReaderKey 0x1B 'Find in entry'
        $null = Wait-Until 'clearing the search restores the original part' {
            (Find-ReaderItem 'Part 2 of 2') -and (Read-DisplayedHealthLog $readerWindow) -like '*end of full entry*'
        }
        if ((Read-ClipboardFixture) -cne '6') { throw 'Viewing changed the clipboard' }
        Invoke-ReaderAction 'Copy full entry'
        Wait-ReaderCopy $longEntry
        Press-ReaderKey 0x1B 'Back to log'
        if ((Wait-ReaderPage "Match 2 of 2${dot}Line 6" '4,5,6,7') -cne $second) { throw 'Esc lost the selected match' }
        Invoke-ReaderAction 'View full entry'
        $null = Wait-Until 'reopened the highlighted entry' { Find-ReaderItem 'Part 1 of 2' }
        Send-NavigationButton Back -Target $readerWindow
        if ((Wait-ReaderPage "Match 2 of 2${dot}Line 6" '4,5,6,7') -cne $second) { throw 'Back lost the selected match' }
        Invoke-ReaderCopy 'Copy full entry'
        Wait-ReaderCopy $longEntry
        $null = Wait-Until 'copy completed on the selected match' { Find-ReaderItem 'Copied full entry at line 6' }
        $plainMatches = "$jsonEntry`r`n$longEntry"
        Assert-ReaderSave 'Save all matching lines' $second 'reader-plain.txt' $plainMatches 'Saved 2 matching lines.'
        if ((Wait-ReaderPage "Match 2 of 2${dot}Line 6" '4,5,6,7') -cne $second) { throw 'Save lost the selected match' }
        if ((Read-DisplayedHealthLog $window) -cne $original) { throw 'Saving matches changed the source log' }
        Invoke-ReaderCopy 'Copy all matching lines'
        Wait-ReaderCopy $plainMatches
        $null = Wait-Until 'copied all unabridged matches without unrelated context' { Find-ReaderItem 'Copied all 2 matching lines' }
        Send-NavigationButton Back -Target $readerWindow
        if ((Wait-ReaderPage "Matches 1${dash}2 of 2" '3,6') -cne $results) { throw 'Back lost the result page' }
        Invoke-ReaderCopy 'Copy page with line numbers'
        $null = Wait-Until 'copy retains the two original line numbers and omits the preview tail' {
            $copied = Read-ClipboardFixture
            $copied -and $copied.StartsWith("3`t$jsonEntry`r`n6`tevent needle two ") -and !$copied.Contains('end of full entry')
        }
        Invoke-ReaderAction 'Copy displayed log page'
        $null = Wait-Until 'the main copy action keeps plain text without line numbers' {
            $copied = Read-ClipboardFixture
            $copied -and $copied.StartsWith("$jsonEntry`r`nevent needle two ")
        }
        Send-NavigationButton Forward -Target $readerWindow
        if ((Wait-ReaderPage "Match 2 of 2${dot}Line 6" '4,5,6,7') -cne $second) { throw 'Forward lost the match jump' }
        Press-ReaderKey 0x1b
        $null = Wait-ReaderPage "Matches 1${dash}2 of 2" '3,6'

        Press-ReaderKey 0x72 # F3
        $first = Wait-ReaderPage "Match 1 of 2${dot}Line 3" '1,2,3,4,5,6,7'
        Invoke-ReaderAction 'View full entry'
        $format = Wait-Until 'JSON view offered for a journal payload' { Find-ReaderItem 'Format JSON' }
        $format.GetCurrentPattern([System.Windows.Automation.TogglePattern]::Pattern).Toggle()
        $null = Wait-Until 'the indented payload has both original numeric fields' {
            (Read-DisplayedHealthLog $readerWindow) -match 'event needle one\s+\{\s+"id": 1234567890123456789012,\s+"id": 1\.200e\+5,'
        }
        Invoke-ReaderAction 'Copy original'
        Wait-ReaderCopy $jsonEntry
        if (Find-ReaderItem '1234567890123456789012') { throw 'Turned a generic JSON number into a link' }
        Invoke-ReaderAction 'Req.abc-123'
        $null = Wait-ReaderPage "Matches 1${dash}2 of 2" '3,5' 'Req.abc-123'
        Invoke-ReaderAction 'Back to previous log location'
        $null = Wait-Until 'Back to the original formatted JSON entry and request ID' {
            (Find-ReaderItem 'Copy original') -and (Find-ReaderItem 'Req.abc-123')
        }
        if ((Read-ClipboardFixture) -cne $jsonEntry) { throw 'Following a request ID changed the clipboard' }
        (Find-ReaderItem 'Find in entry').GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern).SetValue('"id": ')
        $null = Wait-Until 'formatted JSON matches the spacing of the formatted view' {
            (Find-ReaderItem 'Next occurrence').Current.IsEnabled
        }
        Invoke-ReaderAction 'Find in log'
        $null = Wait-Until 'no match in the compact source leaves the formatted entry visible' {
            (Find-ReaderItem 'No matching lines in the searchable snapshot. Check spacing in the original text.') -and
                (Find-ReaderItem 'Copy original')
        }
        (Find-ReaderItem 'Format JSON').GetCurrentPattern([System.Windows.Automation.TogglePattern]::Pattern).Toggle()
        $null = Wait-Until 'the same query is checked against the compact original line' { Find-ReaderItem 'No matches' }
        $null = Wait-Until 'the original entry without added whitespace' {
            (Read-DisplayedHealthLog $readerWindow) -match [regex]::Escape($jsonEntry)
        }
        Invoke-ReaderAction 'Back to log'
        if ((Wait-ReaderPage "Match 1 of 2${dot}Line 3" '1,2,3,4,5,6,7') -cne $first) { throw 'Lost match after JSON inspection' }
        Press-ReaderKey 0x72
        $null = Wait-ReaderPage "Match 2 of 2${dot}Line 6" '4,5,6,7'
        Press-ReaderKey 0x72
        if ((Wait-ReaderPage "Match 1 of 2${dot}Line 3" '1,2,3,4,5,6,7') -cne $first) { throw 'F3 did not wrap to the first match' }

        $jump = Find-ReaderItem 'Log line number or timestamp'
        $jump.GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern).SetValue('6')
        Invoke-ReaderAction 'Go to line'
        $lineSix = Wait-ReaderPage "Line 6${dot}Showing 4${dash}7 of 7" '4,5,6,7' ''
        Send-NavigationButton Back -Target $readerWindow
        if ((Wait-ReaderPage "Match 1 of 2${dot}Line 3" '1,2,3,4,5,6,7') -cne $first) {
            throw 'Back lost the filtered match context'
        }
        Assert-ReaderContrast $reader -CheckSearchHighlight
        Send-NavigationButton Forward -Target $readerWindow
        if ((Wait-ReaderPage "Line 6${dot}Showing 4${dash}7 of 7" '4,5,6,7' '') -cne $lineSix) {
            throw 'Forward lost the unfiltered jump destination'
        }
        Invoke-ReaderAction 'Back to previous log location'
        if ((Wait-ReaderPage "Match 1 of 2${dot}Line 3" '1,2,3,4,5,6,7') -cne $first) {
            throw 'Back did not return to the first match after Forward'
        }

        Press-ReaderKey 0x1b # Esc
        if ((Wait-ReaderPage "Matches 1${dash}2 of 2" '3,6') -cne $results) { throw 'Esc did not restore the filtered results' }
        Press-ReaderKey 0x1b
        if ((Wait-ReaderPage "Lines 1${dash}7 of 7" '1,2,3,4,5,6,7' '') -cne $all) { throw 'Esc did not clear the filter' }
        if ((Control @('list')).sessions.Count -ne 0) { throw 'Reader navigation opened a terminal' }
        if ((Read-DisplayedHealthLog $window) -cne $original) { throw 'Detached navigation changed the source window' }
    } finally {
        $reader.GetCurrentPattern([System.Windows.Automation.WindowPattern]::Pattern).Close()
    }

    $word = Wait-Until 'whole words in the original log' {
        Find-Element 'Whole word' ([System.Windows.Automation.ControlType]::CheckBox)
    }
    $word.GetCurrentPattern([System.Windows.Automation.TogglePattern]::Pattern).Toggle()
    $field = Wait-Until 'source snapshot search' { Find-Element 'Find in ssh log snapshot' }
    $field.GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern).SetValue('needle')
    Submit-LogField 'Find in ssh log snapshot'
    $null = Wait-Until 'first source match' { Find-Element "Match 1 of 2${dot}line 3" }
    Submit-LogField 'Find in ssh log snapshot'
    $selected = Wait-Until 'second source match with the original neighboring lines' {
        $body = Read-DisplayedHealthLog $window
        if ((Find-Element "Match 2 of 2${dot}line 6") -and $body -like '*event needle two*' -and $body -notlike '*event start*') { $body }
    }
    $null = Wait-ProfileControl 'Pop out log snapshot' ([System.Windows.Automation.ControlType]::Button) -Invoke
    $reader = Wait-LogSnapshot '*' 'event needle two'
    try {
        $readerWindow = [IntPtr]$reader.Current.NativeWindowHandle
        $null = Wait-ReaderPage "Match 2 of 2${dot}Line 6" '3,4,5,6,7'
        $word = Find-ReaderItem 'Whole word'
        if ($word.GetCurrentPattern([System.Windows.Automation.TogglePattern]::Pattern).Current.ToggleState -ne 'On') {
            throw 'Detached reader lost the whole word option'
        }
        Assert-ReaderContrast $reader -CheckSearchHighlight
        Press-ReaderKey 0x72
        $null = Wait-ReaderPage "Match 1 of 2${dot}Line 3" '1,2,3,4,5,6,7'
        Press-ReaderKey 0x1b
        $null = Wait-ReaderPage "Matches 1${dash}2 of 2" '3,6'
        Press-ReaderKey 0x1b
        $null = Wait-ReaderPage "Lines 3${dash}7 of 7" '3,4,5,6,7' ''
        if ((Read-DisplayedHealthLog $window) -cne $selected -or !(Find-Element "Match 2 of 2${dot}line 6")) {
            throw 'The reader changed the original search or selected line'
        }

        # A saved search is a navigation step, unlike typing into the live filter.
        Set-ReaderFilter 'needle'
        $null = Wait-ReaderPage "Matches 1${dash}2 of 2" '3,6'
        Invoke-ReaderAction 'Saved searches'
        Invoke-ReaderAction ('Save current' + [char]0x2026)
        $name = Wait-Until 'name this reader query' { Find-ReaderItem 'Saved search name' }
        $name.GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern).SetValue('Needles')
        Invoke-ReaderAction 'Save search'
        $null = Wait-Until 'reader saved current filter' { Find-ReaderItem 'Use saved search Needles' }
        Press-ReaderKey 0x1b 'Filter saved searches'
        $null = Wait-Until 'Escape closed only the saved library' { !(Find-ReaderItem 'Filter saved searches') }
        $null = Wait-ReaderPage "Matches 1${dash}2 of 2" '3,6'
        Set-ReaderFilter 'running'
        $null = Wait-ReaderPage 'Match 1 of 1' '5' 'running'
        Press-ReaderKey 0x72
        $null = Wait-Until 'previous search in context' { Find-ReaderItem "Match 1 of 1${dot}Line 5" }
        Invoke-ReaderAction 'Saved searches'
        Invoke-ReaderAction 'Use saved search Needles'
        $null = Wait-ReaderPage "Matches 1${dash}2 of 2" '3,6'
        Send-NavigationButton Back -Target $readerWindow
        $null = Wait-Until 'Back restored earlier search and exact context' {
            (Find-ReaderItem "Match 1 of 1${dot}Line 5") -and
            (Find-ReaderItem 'Filter log snapshot').GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern).Current.Value -ceq 'running'
        }
        Send-NavigationButton Forward -Target $readerWindow
        $filtered = Wait-ReaderPage "Matches 1${dash}2 of 2" '3,6'
        if ((Read-DisplayedHealthLog $window) -cne $selected) { throw 'Library navigation affected the original viewer' }

        Invoke-ReaderAction '6'
        Invoke-ReaderAction 'Next part'
        $tail = Wait-Until 'the reader is on the second part of the matching entry' {
            $body = Read-DisplayedHealthLog $readerWindow
            if ((Find-ReaderItem 'Part 2 of 2') -and $body -like '*needle at end of full entry*') { $body }
        }
        Invoke-ReaderAction ('Explain full log entry' + [char]0x2026)
        # Only the original window may host the draft. Find-Element also searches sibling windows.
        $preview = [System.Windows.Automation.PropertyCondition]::new(
            [System.Windows.Automation.AutomationElement]::NameProperty, 'OpenRouter request preview')
        $readDraft = {
            try {
                $opener = [System.Windows.Automation.AutomationElement]::FromHandle($window)
                $field = $opener.FindFirst([System.Windows.Automation.TreeScope]::Descendants, $preview)
                $pattern = $null
                if ($field -and $field.Current.IsEnabled -and
                    $field.TryGetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern, [ref]$pattern) -and
                    !$pattern.Current.IsReadOnly -and $pattern.Current.Value) {
                    $pattern.Current.Value -replace '\r\n?', [char]10
                }
            } catch {
                if (!(Test-RetiredNativeProvider $_)) { throw }
            }
        }
        $draft = Wait-Until 'an editable analysis draft in the original window' $readDraft
        $header, $evidence = $draft -split "`n`n", 2
        if (!$header.StartsWith("Detached log snapshot`nSelected log line 6`n") -or
            !$header.Contains('Page excerpt, line 6.') -or $evidence -cne "6: $longEntry") {
            throw 'The draft did not contain exactly the complete numbered entry from both parts'
        }
        if ($header.Contains($State) -or $header -match 'offline-journal|test@example|System journal' -or
            (Find-Element 'Send reviewed request') -or (Control @('list')).sessions.Count -ne 0) {
            throw 'The detached review included private source details, skipped approval or opened a terminal'
        }
        $null = Wait-Until 'the review keeps the reader on the original part' {
            (Find-ReaderItem 'Part 2 of 2') -and (Read-DisplayedHealthLog $readerWindow) -ceq $tail
        }
        Invoke-ReaderAction 'Back to log'
        if ((Wait-ReaderPage "Matches 1${dash}2 of 2" '3,6') -cne $filtered) {
            throw 'Returning from the reviewed entry lost the original filtered page'
        }

        Set-ReaderFilter 'running'
        $running = Wait-ReaderPage 'Match 1 of 1' '5' 'running'
        $returnAction = [System.Windows.Automation.PropertyCondition]::new(
            [System.Windows.Automation.AutomationElement]::NameProperty, 'Return to reviewed log entry')
        $null = Wait-Until 'invoke the return action in the original analysis window' {
            try {
                $opener = [System.Windows.Automation.AutomationElement]::FromHandle($window)
                $action = $opener.FindFirst([System.Windows.Automation.TreeScope]::Descendants, $returnAction)
                if (!$action -or !$action.Current.IsEnabled) { return }
                Invoke-Button $action
                $true
            } catch {
                if (!(Test-RetiredNativeProvider $_)) { throw }
            }
        }
        $null = Wait-Until 'the same reader restores the reviewed line and exact part' {
            (Find-ReaderItem 'Line 6') -and (Find-ReaderItem 'Part 2 of 2') -and
                (Read-DisplayedHealthLog $readerWindow) -ceq $tail
        }
        Invoke-ReaderAction 'Back to log'
        if ((Wait-ReaderPage "Matches 1${dash}2 of 2" '3,6') -cne $filtered) {
            throw 'The reviewed entry did not restore its original search results'
        }
        Send-NavigationButton Back -Target $readerWindow
        if ((Wait-ReaderPage 'Match 1 of 1' '5' 'running') -cne $running) {
            throw 'Reader Back lost the search that was open before the return action'
        }
        if ((Wait-Until 'the original analysis draft after reader navigation' $readDraft) -cne $draft) {
            throw 'Returning to the log changed the analysis draft'
        }
    } finally {
        $reader.GetCurrentPattern([System.Windows.Automation.WindowPattern]::Pattern).Close()
    }
} catch {
    throw "$($_.Exception.Message) $($_.ScriptStackTrace)"
} finally {
    Close-FixtureApp $app
}
