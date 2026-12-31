[CmdletBinding()]
param([Parameter(Mandatory)][string]$Gui, [Parameter(Mandatory)][string]$Cli,
      [Parameter(Mandatory)][string]$State)
$ErrorActionPreference = 'Stop'
. (Join-Path $PSScriptRoot 'support/native-ui.ps1')
$env:W11TERM_DATA_DIR = Join-Path $State 'data'
$env:W11TERM_SETTINGS_PATH = Join-Path $State 'appearance.json'
$env:W11TERM_TEST_COPY_FILE = Join-Path $State 'clipboard-write'
$profiles = Join-Path $State 'profiles.json'
[IO.File]::WriteAllText($env:W11TERM_SETTINGS_PATH, '{"hint_patterns":[{"name":"Ticket","regex":"Issue\\.\\[.\\]\\+/n+/end!"}],"shortcuts":{"keyboard_hints":"F8","find":"F6","find_previous":"F16","find_all_panes":"F13","command_palette":"F7","copy_mode":"F9","focus_left":"F4","focus_right":"F10","toggle_selection_highlight":"F14","clear_pane_highlights":"F15"}}')
$textPattern = [System.Windows.Automation.TextPattern]::Pattern
$valuePattern = [System.Windows.Automation.ValuePattern]::Pattern
$togglePattern = [System.Windows.Automation.TogglePattern]::Pattern
$edit = [System.Windows.Automation.ControlType]::Edit
$check = [System.Windows.Automation.ControlType]::CheckBox
$statusId = [System.Windows.Automation.PropertyCondition]::new(
    [System.Windows.Automation.AutomationElement]::AutomationIdProperty, 'find-status')
$needle = 'Issue.[' + [char]0x96ea + ']+/' + ('n' * 100) + '/end!'
$prior = 'prev[a-z]+ token'

function Field { Find-Element 'Find in scrollback' $edit }
function Provider {
    $e = Find-Element ('Terminal ' + [char]0xb7 + ' palette-ssh') ([System.Windows.Automation.ControlType]::Document)
    if ($e) { $e.GetCurrentPattern($textPattern) }
}
function Toggle([string]$Name) {
    (Find-Element $Name $check).GetCurrentPattern($togglePattern)
}
function Find-Status {
    $root = [System.Windows.Automation.AutomationElement]::FromHandle($window)
    $root.FindFirst([System.Windows.Automation.TreeScope]::Descendants,$statusId).Current.Name
}
function Show-Find {
    Press-Key 0x75 # Remapped Find (F6), including in keyboard copy mode.
    $null = Wait-Until 'Find edit field' { Field }
}
function Select-TicketHint {
    Press-Key 0x77
    $null = Wait-Until 'keyboard hint labels' { (Get-NativeTextLabels) -like 'Type a hint label*' }
    Press-Key 9
    $null = Wait-Until 'wrapped custom hint with search actions' {
        (Get-NativeTextLabels) -like 'Ticket * F find * Shift+F all panes *'
    }
}
function Check-WideFind([string]$Query, [int]$Count) {
    Press-Key 0x7c # F13, remapped Find in all panes
    $field = Wait-PickerEditor 'Find in all panes' 'search for selected terminal text'
    $null = Wait-Until "literal selection across panes with $Count matches" {
        $field = Find-Element 'Find in all panes' $edit
        if (!$field -or $field.GetCurrentPattern($valuePattern).Current.Value -cne $Query) { return }
        if ((Toggle 'Regular expression in all panes').Current.ToggleState -ne 'Off') { return }
        $rows = @(Get-PickerRows)
        if ($Count -eq 0) { return ($rows.Count -eq 0) }
        $rows.Count -eq 1 -and $rows[0] -like "Pane $remote *$Count match*"
    }
    if ((Field) -or (Copy-ModeOpen)) { throw 'Expected only the wider search to be open' }
    Assert-ClipboardUntouched
    Press-Key 27
    $null = Wait-Until 'dismissed wider search' { !(Find-Element 'Find in all panes' $edit) }
    Wait-Focus $remote
}
function Hide-Find {
    Press-Key 27
    $null = Wait-Until 'dismissed Find field' { !(Field) }
    Wait-Focus $remote
}
function Check-Find([string]$Query, [bool]$Regex, [int]$Matches) {
    $observed = @{}
    try {
        $null = Wait-Until "exact query '$Query', regex $Regex, match-case on, $Matches matches" {
            $field = Field
            if (!$field) { return $false }
            $observed.query = $field.GetCurrentPattern($valuePattern).Current.Value
            $observed.regex = (Toggle 'Regular expression').Current.ToggleState -eq 'On'
            $observed.case = (Toggle 'Match case').Current.ToggleState -eq 'On'
            $observed.status = Find-Status
            $observed.query -ceq $Query -and $observed.regex -eq $Regex -and $observed.case -and
                $observed.status -match "^[1-9][0-9]* / $Matches$"
        }
    } catch { throw "$($_.Exception.Message). Actual: $($observed | ConvertTo-Json -Compress)" }
}
function Selection-Text {
    $provider = Provider
    if ($provider) { @($provider.GetSelection() | ForEach-Object { $_.GetText(-1) }) -join '' }
}
function Wait-Occurrence([string]$Text, [int]$Index, [int]$Total) {
    $null = Wait-Until "literal occurrence $Index / $Total in copy mode" {
        !(Field) -and (Selection-Text) -ceq $Text -and
            ((Get-NativeTextLabels) -like "Copy mode*Match $Index / $Total *")
    }
    Assert-ClipboardUntouched
}
function Select-Span([string]$Start, [string]$End = '', [switch]$Wrapped) {
    $first = Wait-Until "accessible text range '$Start'" {
        $provider = Provider
        if (!$provider) { return }
        $doc = $provider.DocumentRange
        $range = $doc.FindText($Start, $false, $false)
        if (!$range) { return }
        if ($End) {
            $last = $doc.FindText($End, $false, $false)
            if (!$last) { return }
            $endpoint = [System.Windows.Automation.Text.TextPatternRangeEndpoint]::End
            $range.MoveEndpointByRange($endpoint,$last,$endpoint)
        }
        $range
    }
    if ($Wrapped -and $first.GetBoundingRectangles().Count -lt 2) { throw 'The intended soft-wrapped range fits on one screen row' }
    $expected = $first.GetText(-1)
    if ($End -and !$expected.Contains("`r`n")) { throw 'The intended multi-line range has no hard line break' }
    $first.Select()
    $null = Wait-Until 'visible selection matches the requested UIA text range' { (Selection-Text) -ceq $expected }
}
function Shell-Pid([string]$Tag) {
    $line = "'$Tag=' + " + '$PID'
    foreach ($c in $line.ToCharArray()) { Post-Key 0x102 ([uint32]$c) }
    Press-Key 13
    $pattern = "$Tag=([0-9]+)"
    $frame = Control @('wait-for-text','--pane',"$localPane",'--regex','--timeout','15',$pattern)
    return [regex]::Match($frame.text,$pattern).Groups[1].Value
}
function Assert-ClipboardUntouched {
    if (Test-Path -LiteralPath $env:W11TERM_TEST_COPY_FILE) { throw 'Finding selected terminal text wrote to the clipboard' }
}

$app = Start-Process -FilePath $Gui -ArgumentList @('--profiles',('"' + $profiles + '"'),'--profile','palette-ssh','--cols','100','--rows','32') -WindowStyle Hidden -PassThru -RedirectStandardError (Join-Path $State 'gui.log')
try {
    $window = Wait-InputWindow
    $null = Wait-Until 'fixture pipe' { Test-Path -LiteralPath (Get-ControlManifestPath $app.Id) }
    $remote = (Control @('list')).sessions[0].id
    $null = Control @('wait-for-text','--pane',"$remote",'--timeout','15','select-find-ready')
    Run-Palette 'Split right with Palette PowerShell'
    $localPane = Wait-Until 'PowerShell split' { ((Control @('list')).sessions | Where-Object label -ceq 'Palette PowerShell').id }
    Wait-Focus $localPane
    $null = Control @('wait-for-text','--pane',"$localPane",'--timeout','20','PS ')
    $pidBefore = Shell-Pid 'find-selection-before'
    Press-Key 0x73 # F4 focuses the SSH half.
    Wait-Focus $remote

    Show-Find
    (Field).GetCurrentPattern($valuePattern).SetValue($prior)
    (Toggle 'Regular expression').Toggle()
    (Toggle 'Match case').Toggle()
    Check-Find $prior $true 2
    Hide-Find
    Show-Find # No selection: restore the query and both options.
    Check-Find $prior $true 2
    Hide-Find
    Select-Span 'hard-line-first' 'hard-line-second'
    Check-WideFind '' 0
    Show-Find # A range containing a hard break is ineligible.
    Check-Find $prior $true 2
    Hide-Find
    Select-Span $needle -Wrapped
    Press-Key 0x78 # F9 takes over the wrapped UI Automation selection.
    $null = Wait-Until 'copy mode keeps the complete accessible range' {
        (Copy-ModeOpen) -and (Selection-Text) -ceq $needle
    }
    # Exclude both the case variant and the regex-only lookalike.
    Press-Key 0x6a # Numpad * starts with the next wrapped occurrence.
    Wait-Occurrence $needle 2 2
    Press-Key 0x4e # n wraps back to the first occurrence.
    Wait-Occurrence $needle 1 2
    Press-Key 0x25 # Left trims the final exclamation mark.
    $null = Wait-Until 'trim the end of the accessible range' {
        (Selection-Text) -ceq $needle.Substring(0, $needle.Length - 1)
    }
    # The cursor is now on the d in the first /end!. All four rows contain
    # that word, so forward and backward moves have different destinations.
    Press-Key 0x56 # v drops the selection but keeps the cursor.
    Press-Key 0x6a # Numpad * searches for the word under the cursor.
    Wait-Occurrence 'end' 2 4
    Press-Key 0x7f # F16, remapped Find previous, follows the same scan.
    Wait-Occurrence 'end' 1 4
    Press-Key 0x7f
    Wait-Occurrence 'end' 4 4
    Press-Key 0x4e # n still goes forward after a backward step.
    Wait-Occurrence 'end' 1 4
    Press-Key 27
    $null = Wait-Until 'leave copy mode after adjusting the accessible range' { !(Copy-ModeOpen) }
    Assert-ClipboardUntouched
    Select-Span $needle -Wrapped
    Press-Key 0x7d # F14 keeps the soft-wrapped selection highlighted.
    Run-Palette 'Clear pane highlights    F15'
    Wait-Focus $remote
    if ((Selection-Text) -cne $needle -or (Field)) { throw 'Marking and clearing changed the selection or opened Find' }
    Check-WideFind $needle 3 # Literal dots and brackets, including the case variant.
    if ((Selection-Text) -cne $needle) { Select-Span $needle -Wrapped }
    # Neither copy-mode occurrence search may replace the earlier regex.
    Press-Key 0x72 # F3 opens the prior search even with an eligible selection.
    Check-Find $prior $true 2
    $next = if ((Find-Status) -ceq '1 / 2') { '2 / 2' } else { '1 / 2' }
    Press-Key 0x72
    $null = Wait-Until "F3 navigated the prior regex to $next" { (Find-Status) -ceq $next }
    $spelling = if ($next -ceq '1 / 2') { 'previous token' } else { 'previews token' }
    Invoke-NativeMenuAction 'Find copy options' 'Select match in copy mode'
    $null = Wait-Until 'flyout selects the navigated regex occurrence' {
        !(Field) -and (Copy-ModeOpen) -and (Selection-Text) -ceq $spelling
    }
    $other = if ($spelling -ceq 'previous token') { 'previews token' } else { 'previous token' }
    Press-Key 0x4e # n keeps the original regex even though Find is closed.
    $null = Wait-Until 'another occurrence without opening Find' {
        !(Field) -and (Selection-Text) -ceq $other -and
            ((Get-NativeTextLabels) -like 'Copy mode*Match * / 2 *')
    }
    Press-Key 0x72 # F3 wraps back to the other hit.
    $null = Wait-Until 'Find next shortcut in copy mode' { !(Field) -and (Selection-Text) -ceq $spelling }
    foreach ($key in 0x33,0x4e,0x58,0x27) { Press-Key $key } # 3n x Right
    $null = Wait-Until 'queued adjustment applies to the counted destination' {
        (Selection-Text) -ceq $other.Substring(1)
    }
    Press-Key 0x43 # c expands either match to just the two marked rows.
    $null = Wait-Until 'expand match to command output' {
        (Selection-Text) -ceq "previous token`r`npreviews token"
    }
    Assert-ClipboardUntouched
    Press-Key 27
    $null = Wait-Until 'exit regex selection' { !(Copy-ModeOpen) }
    Wait-Focus $remote
    $null = Wait-Until 'SSH text provider restored after navigation' { Provider }
    # A viewport change can dismiss a visual selection. Recreate exactly the
    # same UIA range if needed before exercising an explicit Open Find action.
    if ((Selection-Text) -cne $needle) { Select-Span $needle -Wrapped }
    Show-Find
    Check-Find $needle $false 2 # Two exact hits; one case variant and one regex-only decoy.
    Press-Key 0x78 # F9 takes the wrapped hit back to keyboard copy mode.
    $null = Wait-Until 'copy mode selects the whole wrapped match' {
        !(Field) -and (Copy-ModeOpen) -and (Selection-Text) -ceq $needle
    }
    Press-Key 0x4e # Same literal on the following pair of wrapped rows.
    Press-Key 0x58 # Swap ends and trim one character from the start.
    Press-Key 0x27
    $null = Wait-Until 'adjusted match' { (Selection-Text) -ceq $needle.Substring(1) }
    Assert-ClipboardUntouched
    Press-Key 27
    $null = Wait-Until 'exit adjusted selection' { !(Copy-ModeOpen) }
    Show-Find
    Check-Find $needle $false 2
    (Field).GetCurrentPattern($valuePattern).SetValue('hard-line-first')
    Check-Find 'hard-line-first' $false 1
    $caseBox = Find-Element 'Match case' $check
    $caseBox.SetFocus()
    $null = Wait-Until 'focus moved to the Find options' { $caseBox.Current.HasKeyboardFocus }
    Press-Key 0x75 # Already open: focus the edit while preserving the user's new query.
    $null = Wait-Until 'F6 returned focus to the edited Find field' { (Field).Current.HasKeyboardFocus }
    Check-Find 'hard-line-first' $false 1
    Assert-ClipboardUntouched
    Hide-Find

    Press-Key 0x78 # F9 enters keyboard copy mode.
    $null = Wait-Until 'keyboard copy mode' { Copy-ModeOpen }
    foreach ($key in 0x47,0x24,0x56) { Press-Key $key } # First retained row, Home, start selection.
    foreach ($i in 1..6) { Press-Key 0x27 }
    $null = Wait-Until 'KEY[42] selected in keyboard copy mode' { (Selection-Text) -ceq 'KEY[42]' }
    Press-Key 0x7d
    if (!(Copy-ModeOpen) -or (Selection-Text) -cne 'KEY[42]') { throw 'Highlighting ended copy mode or changed its selection' }
    Show-Find
    Check-Find 'KEY[42]' $false 1
    $button = [System.Windows.Automation.ControlType]::Button
    Invoke-Button (Wait-Until 'open saved searches' { Find-Element 'Saved terminal searches' $button -Visible })
    $null = Wait-PickerEditor 'Filter saved searches' 'inspect copy mode highlights'
    $null = Wait-Until 'first color assigned in copy mode' { Find-Element 'Clear coral highlights' $button }
    $null = Wait-Until 'previous highlights cleared from the palette' { Find-Element 'Keep mint highlights' $button }
    Press-Key 27
    $null = Wait-PickerEditor 'Find in scrollback' 'return to the selected query'
    if (Copy-ModeOpen) { throw 'Find and keyboard copy mode both remained open' }
    Assert-ClipboardUntouched
    Hide-Find
    Press-Key 0x78
    $null = Wait-Until 'keyboard copy mode for wider search' { Copy-ModeOpen }
    foreach ($key in 0x47,0x24,0x56) { Press-Key $key }
    foreach ($i in 1..6) { Press-Key 0x27 }
    Check-WideFind 'KEY[42]' 1
    Select-TicketHint
    Press-Key 0x46 # F searches the selected hint, preserving Match case.
    Check-Find $needle $false 2
    Hide-Find
    Select-TicketHint
    Check-WideFind $needle 3 # F13 is also honored while hints are open.
    Select-TicketHint
    Press-Key 0x56 # V adjusts the displayed match without copying it.
    $null = Wait-Until 'wrapped hint selected in keyboard copy mode' {
        (Copy-ModeOpen) -and (Selection-Text) -ceq $needle
    }
    Press-Key 0x58
    Press-Key 0x27
    $null = Wait-Until 'adjust the start of the hint' { (Selection-Text) -ceq $needle.Substring(1) }
    Press-Key 27
    $null = Wait-Until 'leave copy mode after adjusting the hint' { !(Copy-ModeOpen) }
    Assert-ClipboardUntouched
    foreach ($c in 'selected-find-shell-ok'.ToCharArray()) { Post-Key 0x102 ([uint32]$c) }
    $null = Control @('wait-for-text','--pane',"$remote",'--timeout','15','selected-find-shell-ok')
    Press-Key 0x79 # F10 focuses the same PowerShell split.
    Wait-Focus $localPane
    if ((Shell-Pid 'find-selection-after') -cne $pidBefore) { throw 'Find replaced the PowerShell sibling' }
    Assert-ClipboardUntouched
} catch {
    throw "$($_.Exception.Message) at $($_.ScriptStackTrace)"
} finally {
    Close-FixtureApp $app
}
