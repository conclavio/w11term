# Posted keys target this fixture. The real Ctrl+V chord runs on the disposable CI desktop.
[CmdletBinding()]
param([string]$Gui, [string]$Cli, [string]$State, [string]$Trace)
$ErrorActionPreference = 'Stop'
. (Join-Path $PSScriptRoot 'support/native-ui.ps1')
$verifyClipboard = $env:GITHUB_ACTIONS -ceq 'true' -and $env:RUNNER_ENVIRONMENT -ceq 'github-hosted'
if ($verifyClipboard) { . (Join-Path $PSScriptRoot 'support/clipboard.ps1') }
else { $env:W11TERM_TEST_COPY_FILE = Join-Path $State 'selection-clipboard.txt' }
$env:W11TERM_DATA_DIR = Join-Path $State 'data'
$env:W11TERM_SETTINGS_PATH = Join-Path $State 'appearance.json'
$profiles = Join-Path $State 'profiles.json'
$dot = ' ' + [char]0xb7 + ' '
function Wait-CopySummary([string]$Pattern, [switch]$Top) {
    $null = Wait-Until "copy summary '$Pattern' on the edge opposite the cursor" {
        $name = Get-NativeTextLabels | Where-Object { $_ -like "Copy mode${dot}*$Pattern*" } | Select-Object -First 1
        if (!$name) { return }
        $label = Find-Element $name
        if (!$label) { return }
        $box = $label.Current.BoundingRectangle
        $appBox = [System.Windows.Automation.AutomationElement]::FromHandle($window).Current.BoundingRectangle
        if ($box.IsEmpty -or $appBox.IsEmpty) { return }
        $middle = $appBox.Top + $appBox.Height / 2
        if ($Top) { $box.Bottom -lt $middle } else { $box.Top -gt $middle }
    }
}
function Read-SelectionRows {
    $document = Find-Element ("Terminal${dot}copy-fixture")
    if (!$document) { return }
    $pattern = $document.GetCurrentPattern([System.Windows.Automation.TextPattern]::Pattern)
    foreach ($range in $pattern.GetSelection()) { $range.GetText(-1) }
}
function Wait-Selection([string[]]$Expected, [string]$Stage = 'keyboard selection') {
    try {
        $null = Wait-Until "$Stage with exact rows [$($Expected -join '|')]" {
            $rows = @(Read-SelectionRows)
            if ($rows.Count -ne $Expected.Length) { return }
            for ($i = 0; $i -lt $Expected.Length; $i++) {
                if ($rows[$i] -cne $Expected[$i]) { return }
            }
            return $true
        }
    } catch {
        $observed = ConvertTo-Json -InputObject @(Read-SelectionRows) -Compress
        throw "$_ Observed UIA selection: $observed"
    }
}
$app = Start-Process -FilePath $Gui -ArgumentList @('--profiles', ('"' + $profiles + '"'), '--profile', 'copy-fixture') -WindowStyle Hidden -PassThru -RedirectStandardError (Join-Path $State 'gui.log')
try {
    $window = Wait-Until 'rendered SSH window' { $app.Refresh(); if ($app.MainWindowTitle -like 'w11term*copy-fixture*') { $app.MainWindowHandle } }
    $null = Wait-Until 'control pipe' { Test-Path -LiteralPath (Get-ControlManifestPath $app.Id) }
    $pane = (Control @('list')).sessions[0].id
    $null = Control @('wait-for-text','--pane',"$pane",'--timeout','15','history-end')
    $null = Wait-Until 'measured canvas with the path outside the live screen' {
        $box = Control @('get-text','--pane',"$pane")
        ($box.cols -ne 80 -or $box.rows -ne 24) -and !$box.text.Contains('/srv/game/zone')
    }
    Press-Key 0x77 # F8, remapped in this profile's settings
    $null = Wait-Until 'copy mode' { Copy-ModeOpen }
    Wait-CopySummary 'F1 help' -Top
    Press-Key 0x21 # PageUp
    Press-Key 0x47 # g, oldest retained row
    Press-Key 0x24 # Home
    Press-Key 0x56 # v
    Press-Key 0x4c # l
    Press-Key 0x27 # Right
    Post-Key 0x102 0x71 # unrelated WM_CHAR stays local
    Wait-Selection 'his'
    Wait-CopySummary "Character selection${dot}1 row"
    Press-Key 0x58 # x, move the active end to the first h
    Press-Key 0x4c # l, leave the final s in place
    Wait-Selection 'is' 'trim from the start'

    # F2 takes the reversed range to a local draft without touching the wire.
    if ($verifyClipboard) { $before = [FixtureClipboard]::GetClipboardSequenceNumber() }
    Press-Key 0x71
    $editor = Wait-PickerEditor 'Command draft' 'F2 on selected scrollback'
    $value = [System.Windows.Automation.ValuePattern]::Pattern
    if ($editor.GetCurrentPattern($value).Current.Value -cne 'is') { throw 'F2 lost the exact selection' }
    $null = Press-FocusedKey 27
    $null = Wait-Until 'Esc restores the live screen with the draft hidden' {
        !(Find-Element 'Command draft') -and !(Copy-ModeOpen) -and
            (Control @('get-text','--pane',"$pane")).text.Contains('history-end')
    }
    Press-Key 0x77
    $null = Wait-Until 'copy mode with a retained draft' { Copy-ModeOpen }
    foreach ($key in 0x47,0x30,0x56,0x4c,0x4c,0x58) { Press-Key $key } # g 0 v l l x
    Wait-Selection 'his' 'new selection with the cursor at h'
    Press-Key 0x7c # F13, remapped Compose command
    Wait-CopySummary 'Draft already has text'
    Wait-Selection 'his' 'rejected composition preserves the selected range'
    Press-Key 0x4c
    Wait-Selection 'is' 'the original s anchor still holds'
    if (($verifyClipboard -and [FixtureClipboard]::GetClipboardSequenceNumber() -ne $before) -or
        (!$verifyClipboard -and (Test-Path -LiteralPath $env:W11TERM_TEST_COPY_FILE))) {
        throw 'Composing a selection changed the clipboard'
    }
    Press-Key 0x48
    Press-Key 0x58
    Wait-Selection 'his' 'return to the original end'
    if ($verifyClipboard) {
        $before = [FixtureClipboard]::GetClipboardSequenceNumber()
        Press-Key 0x59 # y
        $null = Wait-Until 'copy of first three history cells' { [FixtureClipboard]::ContainsNewText($before, 'his') }
    } else {
        Press-Key 0x1b
    }
    $null = Wait-Until 'first copy mode closed' { !(Copy-ModeOpen) }
    Press-Key 0x7c
    $editor = Wait-PickerEditor 'Command draft' 'reopen the protected draft'
    $entry = $editor.GetCurrentPattern($value)
    if ($entry.Current.Value -cne 'is') { throw 'The second selection overwrote the draft' }
    $entry.SetValue('')
    $null = Press-FocusedKey 27
    $null = Wait-Until 'close the draft' { !(Find-Element 'Command draft') }

    Press-Key 0x77
    $null = Wait-Until 'copy mode for a count' { Copy-ModeOpen }
    foreach ($key in 0x47,0x30,0x31,0x32) { Press-Key $key } # g 0 12
    $null = Wait-Until 'show the pending count' { (Get-NativeTextLabels) -like "Copy mode*Count 12 *" }
    Press-Key 0x70 # F1
    $null = Wait-Until 'show grouped shortcuts without consuming the count' {
        ((Get-NativeTextLabels) -like 'F1 or ? hide help*') -and
            ((Get-NativeTextLabels) -like 'Copy mode*Count 12 *')
    }
    Press-Key 0x70
    $null = Wait-Until 'F1 hides shortcuts' { !((Get-NativeTextLabels) -like 'F1 or ? hide help*') }
    Press-Key 0x08 # 12 becomes 1
    Press-Key 0x30 # 10
    Press-Key 0x4a # j
    Press-Key 0x56 # v
    Press-Key 0x36
    Press-Key 0x4c # 6l
    Wait-Selection 'fixture' 'ten rows down and six columns across'
    Press-Key 0x30 # unprefixed 0 means Home
    Wait-Selection 'f' 'bare zero goes home'
    foreach ($key in 0x32,0x45) { Press-Key $key } # 2e
    Wait-Selection 'fixture line' 'counted word end'
    Press-Key 0x1b
    $null = Wait-Until 'counted movement closed' { !(Copy-ModeOpen) }

    Press-Key 0x77
    $null = Wait-Until 'copy mode for matching brackets' { Copy-ModeOpen }
    foreach ($key in 0x47,0x30,0x36,0x4a,0x56) { Press-Key $key } # g 0 6j v
    Wait-Selection '(' 'anchor on the outer opening bracket'
    Press-Key 0x54 # t is the unmodified alias for %.
    Wait-Selection '({x:[a,(b)]})' 'jump over nested brackets without selecting the trailer'
    Press-Key 0xbd
    Wait-Selection '(' 'retracing the bracket jump restores the opening selection'
    Press-Key 0xbb
    Wait-Selection '({x:[a,(b)]})' 'going forward restores the closing bracket'
    Press-Key 0x54
    Wait-Selection '(' 'jump back without moving the anchor'
    Press-Key 0x55 # u on the opening parenthesis
    Wait-Selection '{x:[a,(b)]}' 'exclude both outer delimiters'
    foreach ($key in 0x30,0x38,0x4c,0x55) { Press-Key $key } # 0 8l u
    Wait-Selection 'b' 'select the innermost contents from inside the pair'
    foreach ($key in 0x32,0x55) { Press-Key $key } # 2u
    Wait-Selection 'a,(b)' 'select one enclosing level farther out'
    Press-Key 0x55 # The active end is now on the closing parenthesis of (b).
    Wait-Selection 'b' 'select the contents from the closing delimiter'
    if ($verifyClipboard -and $env:W11TERM_VERIFY_HOSTED_PASTE -ceq '1') {
        Add-Type -AssemblyName System.Windows.Forms
        if ([FixtureMessages]::GetForegroundWindow() -ne $window) { throw 'Fixture lost keyboard input' }
        [Windows.Forms.SendKeys]::SendWait('+u')
        Wait-Selection '(b)' 'include the delimiters with Shift+U'
    }
    foreach ($key in 0x39,0x55) { Press-Key $key } # 9u
    Wait-Selection '' 'an unavailable enclosing level clears the old selection'
    if (!(Copy-ModeOpen)) { throw 'An unavailable enclosing level closed copy mode' }
    # Home 30l q starts on the space inside the quoted path.
    foreach ($key in 0x24,0x33,0x30,0x4c,0x51) { Press-Key $key }
    Wait-Selection '/srv/my app' 'select a complete quoted path without the quotes'
    if ($verifyClipboard -and $env:W11TERM_VERIFY_HOSTED_PASTE -ceq '1') {
        if ([FixtureMessages]::GetForegroundWindow() -ne $window) { throw 'Fixture lost keyboard input' }
        [Windows.Forms.SendKeys]::SendWait('+q')
        Wait-Selection '"/srv/my app"' 'include both quotes with Shift+Q'
    }
    Press-Key 0x1b
    $null = Wait-Until 'bracket and quote selection closed' { !(Copy-ModeOpen) }

    Press-Key 0x77
    $null = Wait-Until 'copy mode for command jumps' { Copy-ModeOpen }
    # 2[ m ] , v e. Mark the offscreen command, move on and jump back in
    # a single burst. The jump depends on publication of the new mark.
    foreach ($key in 0x32,0xdb,0x4d,0xdd,0xbc,0x56,0x45) { Press-Key $key }
    Wait-Selection 'marker85' 'return to the marked copy cursor'
    $null = Wait-Until 'the active row is bookmarked' { (Get-NativeTextLabels) -like 'Copy mode*Bookmarked' }
    Press-Key 0x4d
    $null = Wait-Until 'bookmark removed without changing selection' {
        ((Get-NativeTextLabels) -like 'Copy mode*Character selection*') -and
            !((Get-NativeTextLabels) -like 'Copy mode*Bookmarked')
    }
    Wait-Selection 'marker85' 'toggle keeps both endpoints'
    foreach ($key in 0x56,0xdd,0x56,0x45) { Press-Key $key } # v ] v e
    Wait-Selection 'marker150' 'next output from the copy cursor'
    Press-Key 0xbc
    $null = Wait-Until 'the removed bookmark is no longer a jump target' {
        (Get-NativeTextLabels) -like 'Copy mode*No earlier bookmark*'
    }
    Wait-Selection 'marker150' 'no other earlier mark'
    Press-Key 0xdd
    $null = Wait-Until 'last output boundary' { (Get-NativeTextLabels) -like 'Copy mode*No later command output*' }
    Wait-Selection 'marker150' 'boundary leaves selection untouched'
    foreach ($key in 0x32,0xdb,0x43) { Press-Key $key } # 2[ c
    Wait-Selection "start of output`r`nend of output" 'command output without the adjacent prompts'
    Press-Key 0x58
    Press-Key 0x4c
    Wait-Selection "tart of output`r`nend of output" 'trim the beginning of the output'
    Press-Key 0x1b
    $null = Wait-Until 'command jump mode closed' { !(Copy-ModeOpen) }

    # The same selected prefix occurs in two widely separated OSC 133 outputs.
    # Reverse the first selection to distinguish the cursor from its anchor.
    Press-Key 0x77
    $null = Wait-Until 'copy mode for jump history' { Copy-ModeOpen }
    Press-Key 0xbd
    $null = Wait-Until 'a new copy mode has no previous history' {
        (Get-NativeTextLabels) -like 'Copy mode*No earlier jump'
    }
    foreach ($key in 0x32,0xdb,0x56,0x35,0x4c,0x58) { Press-Key $key } # 2[ v 5l x
    Wait-Selection 'marker' 'reversed prefix of marker85'
    $readViewport = { Read-NativeDocumentText (Find-Element "Terminal${dot}copy-fixture") }
    $firstView = Wait-Until 'first marker in the viewport' {
        $text = & $readViewport
        if ($text -and $text.Contains('marker85')) { $text }
    }
    Press-Key 0x6a # Numpad * runs the asynchronous selection search.
    $secondView = Wait-Until 'second marker selected in a different viewport' {
        $text = & $readViewport
        if ($text -and $text -cne $firstView -and $text.Contains('marker150') -and
            ((Get-NativeTextLabels) -like 'Copy mode*Match 2 / 2 *')) { $text }
    }
    Wait-Selection 'marker' 'prefix of marker150'
    $firstRestored = {
        (& $readViewport) -ceq $firstView -and
            ((Get-NativeTextLabels) -like 'Copy mode*Character selection*')
    }
    $secondRestored = {
        (& $readViewport) -ceq $secondView -and
            ((Get-NativeTextLabels) -like 'Copy mode*Match 2 / 2 *')
    }
    Press-Key 0xbd # OEM minus
    $null = Wait-Until 'Back restores the exact view before the asynchronous jump' $firstRestored
    Wait-Selection 'marker' 'Back restores the original selection'
    Press-Key 0xbb # OEM plus, unshifted equals
    $null = Wait-Until 'Forward restores both the viewport and occurrence number' $secondRestored
    Wait-Selection 'marker' 'Forward restores the matching selection'
    if ($verifyClipboard -and $env:W11TERM_VERIFY_HOSTED_PASTE -ceq '1') {
        if ([FixtureMessages]::GetForegroundWindow() -ne $window) { throw 'Fixture lost keyboard input' }
        [Windows.Forms.SendKeys]::SendWait('^o')
        $null = Wait-Until 'Ctrl+O goes back without copying or exiting' $firstRestored
        if ([FixtureMessages]::GetForegroundWindow() -ne $window) { throw 'Fixture lost keyboard input' }
        [Windows.Forms.SendKeys]::SendWait('^i')
        $null = Wait-Until 'Ctrl+I goes forward' $secondRestored
    }
    Press-Key 0xbd
    $null = Wait-Until 'return to the reversed end' $firstRestored
    Press-Key 0x4c # l trims the start only if Back restored the active end.
    Wait-Selection 'arker' 'Back keeps the anchor at the right-hand end'
    Press-Key 0x1b
    $null = Wait-Until 'jump history closed' { !(Copy-ModeOpen) }

    Press-Key 0x77
    $null = Wait-Until 'copy mode for word navigation' { Copy-ModeOpen }
    # Post a burst: jump to retained output, pass the path, step back and
    # select through its final cell. Only ':' is configured as punctuation.
    foreach ($key in 0x47,0x24,0x32,0x57,0x42,0x56,0x45) { Press-Key $key } # g Home 2w b v e
    Wait-Selection '/srv/game/zone'
    if ($verifyClipboard) {
        $before = [FixtureClipboard]::GetClipboardSequenceNumber()
        Press-Key 0x59
        $null = Wait-Until 'custom-delimited path on the clipboard' {
            [FixtureClipboard]::ContainsNewText($before, '/srv/game/zone')
        }
        $null = Wait-Until 'word selection copied and closed' { !(Copy-ModeOpen) }
        Press-Key 0x77
        $null = Wait-Until 'copy mode before Escape' { Copy-ModeOpen }
    }
    Press-Key 0x1b
    $null = Wait-Until 'return from Escape' { !(Copy-ModeOpen) }

    Press-Key 0x77
    $null = Wait-Until 'copy mode for selecting the current word' { Copy-ModeOpen }
    foreach ($key in 0x47,0x24,0x57,0x4c,0x49) { Press-Key $key } # g Home w l i
    Wait-Selection '/srv/game/zone' 'select within a delimited path'
    Press-Key 0x58
    Press-Key 0x4c
    Wait-Selection 'srv/game/zone' 'adjust the selected start'
    foreach ($key in 0x24,0x57,0x48,0x49) { Press-Key $key }
    $null = Wait-Until 'a gap cannot copy the previous selection' {
        (Copy-ModeOpen) -and ((Get-NativeTextLabels) -like 'Copy mode*No word here*')
    }
    Wait-Selection '' 'gap cleared selection'
    Press-Key 0x59
    Press-Key 0x4c
    Press-Key 0x49
    Wait-Selection '/srv/game/zone' 'selection resumes after an empty copy'
    foreach ($key in 0x24,0x57,0x48,0x49,0x59) { Press-Key $key }
    Wait-Selection '' 'queued copy on a gap clears the old selection'
    $null = Wait-Until 'the copy cursor is still usable after the queued copy' { Copy-ModeOpen }
    Press-Key 0x1b
    $null = Wait-Until 'word selection closed' { !(Copy-ModeOpen) }

    if ($verifyClipboard -and $env:W11TERM_VERIFY_HOSTED_PASTE -ceq '1') {
        Press-Key 0x77
        $null = Wait-Until 'copy mode for field navigation' { Copy-ModeOpen }
        Add-Type -AssemblyName System.Windows.Forms
        if ([FixtureMessages]::GetForegroundWindow() -ne $window) { throw 'Fixture lost keyboard input' }
        # g 0 2W B v E. The configured colon still divides ordinary words.
        [Windows.Forms.SendKeys]::SendWait('g02+w+bv+e')
        Wait-Selection '/srv/game/zone:pilot' 'counted field motion across punctuation'
        if ([FixtureMessages]::GetForegroundWindow() -ne $window) { throw 'Fixture lost keyboard input' }
        [Windows.Forms.SendKeys]::SendWait('0wwi')
        Wait-Selection ':' 'ordinary selection on the configured delimiter'
        if ([FixtureMessages]::GetForegroundWindow() -ne $window) { throw 'Fixture lost keyboard input' }
        [Windows.Forms.SendKeys]::SendWait('+i')
        Wait-Selection '/srv/game/zone:pilot' 'select a field with the cursor on a delimiter'
        Press-Key 0x1b
        $null = Wait-Until 'field navigation closed' { !(Copy-ModeOpen) }

        Press-Key 0x77
        $null = Wait-Until 'copy mode for nonblank edges' { Copy-ModeOpen }
        if ([FixtureMessages]::GetForegroundWindow() -ne $window) { throw 'Fixture lost keyboard input' }
        # The target line is in scrollback when the edge commands are queued.
        [Windows.Forms.SendKeys]::SendWait('g5j+{HOME}v+{END}')
        Wait-Selection 'first  and last' 'nonblank edges of an offscreen row'
        Press-Key 0x1b
        $null = Wait-Until 'text edge selection closed' { !(Copy-ModeOpen) }
    }

    # From the first retained line move into the numeric column of the table.
    # The inline blanks are significant: the fixture requests padded block copies.
    $column = '731','42 ','8  '
    Press-Key 0x77
    $null = Wait-Until 'copy mode for table selection' { Copy-ModeOpen }
    foreach ($key in 0x47,0x24,0x4a,0x4c,0x4c,0x4c,0x4c) { Press-Key $key } # g Home j l l l l
    Press-Key 0x52 # r, upper left corner
    Wait-Selection '7' 'r anchor'
    foreach ($key in 0x4a,0x4a,0x4c,0x4c) { Press-Key $key } # j j l l
    Wait-Selection $column 'forward r selection'
    Wait-CopySummary ('Rectangular selection' + $dot + '3 ' + [char]0xd7 + ' 3')
    Press-Key 0x70
    $null = Wait-Until 'review keys in shortcut help' { (Get-NativeTextLabels) -like 'a analyze*f follow-up*' }
    Wait-Selection $column 'opening help preserves the rectangle'
    Press-Key 0x58
    Press-Key 0x4a
    Wait-Selection @('42 ','8  ') 'trim the top of a padded rectangle'
    $null = Wait-Until 'moving the active end dismisses help' { !((Get-NativeTextLabels) -like 'a analyze*f follow-up*') }
    Wait-CopySummary ('Rectangular selection' + $dot + '3 ' + [char]0xd7 + ' 2')
    Press-Key 0x4b
    Press-Key 0x58
    Wait-Selection $column 'restore the rectangle before copying'
    if ($verifyClipboard -and $env:W11TERM_VERIFY_HOSTED_PASTE -ceq '1') {
        # Start a fresh rectangle at the lower right corner with the real chord.
        Press-Key 0x52
        Wait-Selection '' 'cleared block selection'
        Add-Type -AssemblyName System.Windows.Forms
        if ([FixtureMessages]::GetForegroundWindow() -ne $window) { throw 'Fixture does not own keyboard input' }
        [Windows.Forms.SendKeys]::SendWait('^v')
        Wait-Selection ' ' 'Ctrl+V anchor'
        # Posted messages can overtake native input queued for a different process.
        # Deliver these movements through the same keyboard queue as the real chord.
        if ([FixtureMessages]::GetForegroundWindow() -ne $window) { throw 'Fixture lost keyboard input' }
        [Windows.Forms.SendKeys]::SendWait('hhkk')
        Wait-Selection $column 'reverse Ctrl+V selection'
    }
    if ($verifyClipboard) {
        $before = [FixtureClipboard]::GetClipboardSequenceNumber()
        Press-Key 0x59
        $null = Wait-Until 'padded table column on the Windows clipboard' {
            [FixtureClipboard]::ContainsNewText($before, ($column -join [Environment]::NewLine))
        }
    } else {
        Press-Key 0x1b
    }
    $null = Wait-Until 'block copy mode closed' { !(Copy-ModeOpen) }

    # Copy the same column as arguments, omitting padding at the row joins.
    Press-Key 0x77
    $null = Wait-Until 'copy mode for a single-line column' { Copy-ModeOpen }
    foreach ($key in 0x47,0x24,0x4a,0x4c,0x4c,0x4c,0x4c,0x52,0x4a,0x4a,0x4c,0x4c) { Press-Key $key }
    Wait-Selection $column 'column before copying as one line'
    if ($verifyClipboard) { $before = [FixtureClipboard]::GetClipboardSequenceNumber() }
    Press-Key 0x4f # o
    $null = Wait-Until 'one line of arguments without padded columns' {
        if ($verifyClipboard) { return [FixtureClipboard]::ContainsNewText($before, '731 42 8') }
        return (Read-ClipboardFixture) -ceq '731 42 8'
    }
    $null = Wait-Until 'one-line copy mode closed' { !(Copy-ModeOpen) }

    Press-Key 0x77
    $null = Wait-Until 'copy mode for a Markdown column' { Copy-ModeOpen }
    foreach ($key in 0x47,0x24,0x4a,0x4c,0x4c,0x4c,0x4c,0x52,0x4a,0x4a,0x4c,0x4c) { Press-Key $key }
    Wait-Selection $column 'column before copying as Markdown'
    # UI Automation can read the selected cells before WinUI has updated
    # the menu. Wait for the same rectangle in the rendered overlay too.
    Wait-CopySummary ('Rectangular selection' + $dot + '3 ' + [char]0xd7 + ' 3')
    $markdown = @('```text', ($column -join "`n"), '```', '') -join "`n"
    if ($verifyClipboard) { $before = [FixtureClipboard]::GetClipboardSequenceNumber() }
    if ($verifyClipboard -and $env:W11TERM_VERIFY_HOSTED_PASTE -ceq '1') {
        if ([FixtureMessages]::GetForegroundWindow() -ne $window) { throw 'Fixture lost keyboard input' }
        [Windows.Forms.SendKeys]::SendWait('+m')
    } else {
        Invoke-Button (Get-NativeMenuAction 'Tab menu' 'Copy selection as Markdown' -Submenu 'Clipboard' -VisibleItem)
    }
    $null = Wait-Until 'Markdown preserves every padded column' {
        if ($verifyClipboard) { return [FixtureClipboard]::ContainsNewText($before, $markdown) }
        return (Read-ClipboardFixture) -ceq $markdown
    }
    $null = Wait-Until 'Markdown copy mode closed' { !(Copy-ModeOpen) }
    Post-Key 0x102 0x21 # explicit WM_CHAR proves that normal shell input resumed
    $null = Wait-Until 'SSH peer received following input' { (Get-Item -LiteralPath $Trace).Length -gt 0 }
} finally {
    Close-FixtureApp $app
}
