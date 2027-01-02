# Native Find in a loopback SSH / PowerShell split. All keys target the fixture HWND.
[CmdletBinding()]
param([Parameter(Mandatory)][string]$Gui, [Parameter(Mandatory)][string]$Cli,
      [Parameter(Mandatory)][string]$State)
$ErrorActionPreference = 'Stop'
. (Join-Path $PSScriptRoot 'support/native-ui.ps1')
$env:W11TERM_DATA_DIR = Join-Path $State 'data'
$env:W11TERM_TEST_COPY_FILE = Join-Path $State 'find-clipboard'
$env:W11TERM_SETTINGS_PATH = Join-Path $State 'appearance.json'
$profiles = Join-Path $State 'profiles.json'

function Find-Field {
    Find-Element 'Find in scrollback' ([System.Windows.Automation.ControlType]::Edit)
}
function Open-Find {
    param([switch]$Palette)
    if ($Palette) { Run-Palette 'Find in scrollback    F6' } else { Press-Key 0x75 }
    $null = Wait-Until 'focused Find edit field' {
        $edit = Find-Field
        $edit -and $edit.Current.HasKeyboardFocus
    }
}
function Set-FindBinding([string]$Label, [string]$Before, [string]$After) {
    Invoke-Button (Wait-Until "Edit $Label" { Find-Element "Edit $Label" })
    $field = Wait-Until "shortcut for $Label" { Find-Element "Shortcut for $Label" }
    $value = $field.GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern)
    if ($value.Current.Value -ne $Before) { throw "Expected $Before for $Label, found $($value.Current.Value)" }
    $value.SetValue($After)
    Invoke-Button (Wait-Until "save $After" {
        $save = Find-Element 'Save shortcut'
        if ($save -and $save.Current.IsEnabled) { return $save }
    })
    $null = Wait-Until "saved $Label" { Find-Element "Edit $Label" }
}
function Set-Query([string]$Query) {
    (Find-Field).GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern).SetValue($Query)
}
function Use-HighlightTool([string]$Label) {
    Invoke-Button (Wait-Until $Label {
        $tool=Find-Element $Label ([System.Windows.Automation.ControlType]::Button) -Visible
        if ($tool -and $tool.Current.IsEnabled) { $tool }
    })
}
function Open-Highlights {
    Use-HighlightTool 'Saved terminal searches'
    $null = Wait-PickerEditor 'Filter saved searches' 'highlight controls'
}
function Close-Highlights {
    Press-Key 27
    $null = Wait-PickerEditor 'Find in scrollback' 'original search after choosing a color'
}
function Wait-Query([string]$Text, [bool]$Whole) {
    $null = Wait-Until "focused query $Text with Whole word = $Whole" {
        $edit = Find-Field
        $word = Find-Element 'Whole word' ([System.Windows.Automation.ControlType]::CheckBox)
        $edit -and $edit.Current.HasKeyboardFocus -and $word -and
            $edit.GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern).Current.Value -ceq $Text -and
            (($word.GetCurrentPattern([System.Windows.Automation.TogglePattern]::Pattern).Current.ToggleState -eq 'On') -eq $Whole)
    }
}
function Set-Option([string]$Name, [bool]$Enabled) {
    $box = Wait-Until $Name { Find-Element $Name ([System.Windows.Automation.ControlType]::CheckBox) }
    $toggle = $box.GetCurrentPattern([System.Windows.Automation.TogglePattern]::Pattern)
    if (($toggle.Current.ToggleState -eq 'On') -ne $Enabled) { $toggle.Toggle() }
    $null = Wait-Until "$Name = $Enabled" {
        $current = Find-Element $Name ([System.Windows.Automation.ControlType]::CheckBox)
        $current -and (($current.GetCurrentPattern([System.Windows.Automation.TogglePattern]::Pattern).Current.ToggleState -eq 'On') -eq $Enabled)
    }
}
function Wait-Status([string]$Expected) {
    $condition = [System.Windows.Automation.PropertyCondition]::new(
        [System.Windows.Automation.AutomationElement]::AutomationIdProperty, 'find-status')
    $last = [ref]''
    try {
        return Wait-Until "Find status matching $Expected" {
            $root = [System.Windows.Automation.AutomationElement]::FromHandle($window)
            $status = $root.FindFirst([System.Windows.Automation.TreeScope]::Descendants, $condition)
            if ($status) {
                try { $last.Value = $status.Current.Name }
                catch { if (Test-RetiredNativeProvider $_) { return } else { throw } }
                if ($last.Value -match $Expected) { return $last.Value }
            }
        }
    } catch { throw "$_ Last Find status: '$($last.Value)'" }
}
function Assert-PagedMatch([string]$Expected) {
    [IO.File]::WriteAllText($env:W11TERM_TEST_COPY_FILE, 'before copy')
    Invoke-Button (Wait-Until "copy $Expected from the current Find page" {
        $item = Find-Element 'Copy current match' ([System.Windows.Automation.ControlType]::Button) -Visible
        if ($item -and $item.Current.IsEnabled) { $item }
    })
    $null = Wait-Status 'Match copied$'
    $actual = Read-ClipboardFixture
    if ($actual -cne $Expected) { throw "Find selected '$actual' instead of '$Expected'" }
    $null = Wait-PickerEditor 'Find in scrollback' 'resume stepping through matches'
}
function Assert-ListHit([string]$Expected, [switch]$Preview, [switch]$Refresh) {
    $null = Wait-Until "SSH result row for $Expected" {
        $rows = @(Get-PickerRows "^Pane $remote ")
        if (!($rows -clike "Pane $remote * $Expected")) { return }
        if ($Preview) {
            $text = Read-NativeDocumentText (Find-Element 'Surrounding lines')
            return $rows.Count -eq 1 -and $text -clike "*$Expected*"
        }
        Find-Element 'Close match list' $button
    }
    if (!$Preview -or $Refresh) {
        # Several rows can be visible. Check which one actually owns the selection.
        [IO.File]::WriteAllText($env:W11TERM_TEST_COPY_FILE, 'before copy')
        Invoke-Button (Wait-Until 'copy the selected list hit' {
            $item = Find-Element 'Copy pane search match' $button -Visible
            if ($item -and $item.Current.IsEnabled) { $item }
        })
        $null = Wait-Until "selected $Expected" { (Read-ClipboardFixture) -ceq $Expected }
    }
    $null = Wait-PickerEditor 'Find in all panes' "continue from $Expected"
    if ($Refresh) {
        # F5 clears this notice when it discards the old rows. The loading state may be brief.
        $null = Wait-Until 'copy notice before refresh' { (Get-NativeTextLabels) -like 'Match copied *' }
        Press-Key 0x74
        $null = Wait-Until 'refresh cleared the notice' { !((Get-NativeTextLabels) -like 'Match copied *') }
        Assert-ListHit $Expected -Preview:$Preview
    }
}
function Wait-CopyHit([string]$Line, [string]$Selected = $Line, [string]$Status = 'Match') {
    $null = Wait-Until "copy mode $Status selecting '$Selected' on '$Line'" {
        if (!((Get-NativeTextLabels) -like "Copy mode*$Status *")) { return }
        $doc = Find-Element ('Terminal ' + [char]0xb7 + ' palette-ssh')
        if (!$doc) { return }
        $ranges = $doc.GetCurrentPattern([System.Windows.Automation.TextPattern]::Pattern).GetSelection()
        if ($ranges.Count -ne 1 -or $ranges[0].GetText(-1) -cne $Selected) { return }
        # After * every selection looks the same. Check its row independently.
        $ranges[0].ExpandToEnclosingUnit([System.Windows.Automation.Text.TextUnit]::Line)
        $ranges[0].GetText(-1).TrimEnd() -ceq $Line
    }
}
function Close-Find([int]$Pane) {
    Press-Key 0x1b
    $null = Wait-Until 'Escape to dismiss Find' { !(Find-Field) }
    Wait-Focus $Pane
}

$app = Start-Process -FilePath $Gui -ArgumentList @('--profiles', ('"' + $profiles + '"'), '--profile', 'palette-ssh') -WindowStyle Hidden -PassThru -RedirectStandardError (Join-Path $State 'gui.log')
try {
    $window = Wait-InputWindow
    $null = Wait-Until 'control pipe' { Test-Path -LiteralPath (Get-ControlManifestPath $app.Id) }
    $remote = ((Control @('list')).sessions | Where-Object label -eq 'palette-ssh').id
    $null = Control @('wait-for-text','--pane',"$remote",'--timeout','15','find-fixture-ready')
    Run-Palette 'Split right with Palette PowerShell'
    $local = Wait-Until 'PowerShell split' { ((Control @('list')).sessions | Where-Object label -eq 'Palette PowerShell').id }
    $null = Control @('wait-for-text','--pane',"$local",'--timeout','15','PS ')
    Invoke-Button (Wait-Until 'tab menu' { Find-Element 'Tab menu' })
    Invoke-Button (Wait-Until 'settings menu' { Find-Element 'Settings' ([System.Windows.Automation.ControlType]::MenuItem) })
    Invoke-Button (Wait-Until 'keyboard settings' { Find-Element 'Keyboard' })
    Set-FindBinding 'Find in scrollback' 'Ctrl+Shift+F' 'F6'
    Set-FindBinding 'Find next' 'F3' 'F2'
    Set-FindBinding 'Find previous' 'Shift+F3' 'F1'
    Invoke-Button (Wait-Until 'back to settings' { Find-Element 'Back to settings' })
    $terminalTab = Wait-Until 'SSH and PowerShell tab' { Find-Element 'Palette PowerShell' ([System.Windows.Automation.ControlType]::TabItem) }
    $terminalTab.GetCurrentPattern([System.Windows.Automation.SelectionItemPattern]::Pattern).Select()
    Wait-Focus $local
    Run-Palette 'Focus left    Ctrl+Alt+Left'
    Wait-Focus $remote
    $screen = Control @('get-text','--pane',"$remote")
    if ($screen.cols -ge 360 -or $screen.text -match 'CaseOne-start') {
        throw 'Expected soft-wrapped matches above the visible SSH viewport'
    }

    Open-Find
    Set-Query 'Case'
    $null = Wait-Status '^[1-3] / 3$'
    Set-Option 'Whole word' $true
    $null = Wait-Status '^No matches$'
    Set-Query 'CaseOne'
    $null = Wait-Status '^[1-3] / 3$'
    Open-Highlights
    Use-HighlightTool 'Keep mint highlights'
    $null = Wait-Until 'mint is assigned' { Find-Element 'Clear mint highlights' }
    Close-Highlights
    Close-Find $remote
    Open-Find
    Set-Option 'Whole word' $false
    $query = 'CaseOne-startx{360}-End-[0-9]{2}'
    Set-Query $query
    $null = Wait-Status '^No matches$' # the expression is literal by default
    Set-Option 'Regular expression' $true
    $initial = [int]((Wait-Status '^[1-3] / 3$') -split ' / ')[0]
    (Find-Field).SetFocus()
    Press-Key 13
    $next = ($initial % 3) + 1
    $null = Wait-Status "^$next / 3$"
    $button = [System.Windows.Automation.ControlType]::Button
    Invoke-Button (Wait-Until 'open the match list from the Find count' { Find-Element "$next / 3" $button })
    $list = Wait-PickerEditor 'Find in all panes' 'list Find matches in just the SSH split'
    $value = [System.Windows.Automation.ValuePattern]::Pattern
    if ($list.GetCurrentPattern($value).Current.Value -cne $query) { throw 'Lost the focused regex' }
    $null = Wait-Until 'three wrapped matches in the SSH pane' {
        $rows = @(Get-PickerRows '^Pane [0-9]+ ')
        $rows.Count -eq 3 -and !(($rows | Where-Object { $_ -notlike "Pane $remote *" }))
    }
    $list.GetCurrentPattern($value).SetValue('^PS ')
    $null = Wait-Until 'the PowerShell prompt in the other split is excluded' { Find-Element 'No matching panes' }
    Press-Key 27
    $null = Wait-PickerEditor 'Find in scrollback' 'return to the original Find match'
    $null = Wait-Status "^$next / 3$"
    Wait-Focus $remote
    Press-Key 0x70 # rebound Find previous
    $null = Wait-Status "^$initial / 3$"
    Press-Key 0x71 # rebound Find next
    $null = Wait-Status "^$next / 3$"
    Invoke-Button (Find-Element 'Previous match (Shift+Enter)' ([System.Windows.Automation.ControlType]::Button))
    $null = Wait-Status "^$initial / 3$"
    Set-Option 'Match case' $true
    $null = Wait-Status '^[12] / 2$'
    Set-Option 'Whole word' $true
    Set-Query 'End-[0-9]'
    $null = Wait-Status '^No matches$'
    Set-Query $query
    $null = Wait-Status '^[12] / 2$'
    Set-Option 'Whole word' $false
    Set-Option 'Regular expression' $false
    $null = Wait-Status '^No matches$'
    Set-Option 'Regular expression' $true
    $null = Wait-Status '^[12] / 2$'
    Set-Query '('
    $null = Wait-Status '^Invalid regex'
    Open-Highlights
    $null = Wait-Until 'invalid regex cannot take another color' {
        $button=Find-Element 'Keep coral highlights'
        $button -and !$button.Current.IsEnabled -and (Find-Element 'Clear mint highlights')
    }
    Close-Highlights
    (Find-Field).SetFocus()
    Post-Key 0x102 ([uint32][char]'q')
    Press-Key 13
    $null = Wait-Status '^Invalid regex'
    Set-Query ('a' * 4097)
    $null = Wait-Status '^Invalid regex.*4096'
    Set-Query $query
    $null = Wait-Status '^[12] / 2$'
    Open-Highlights
    Use-HighlightTool 'Keep coral highlights'
    $null = Wait-Until 'two independent highlights' { (Find-Element 'Clear coral highlights') -and (Find-Element 'Clear mint highlights') }
    Use-HighlightTool 'Clear mint highlights'
    $null = Wait-Until 'only coral remains' { (Find-Element 'Clear coral highlights') -and (Find-Element 'Keep mint highlights') }
    Close-Highlights
    Close-Find $remote
    # The terminal's UIA document returns when the search edit releases focus.
    $null = Wait-Until 'the SSH viewport at the historical match' {
        $document = Find-Element ('Terminal ' + [char]0xb7 + ' palette-ssh')
        if ($document) {
            $text = $document.GetCurrentPattern([System.Windows.Automation.TextPattern]::Pattern)
            $text.DocumentRange.GetText(-1) -match 'CaseOne-start'
        }
    }
    foreach ($c in 'find-ssh-resumed'.ToCharArray()) { Post-Key 0x102 ([uint32]$c) }
    $null = Control @('wait-for-text','--pane',"$remote",'--timeout','10','find-ssh-resumed')
    Press-Key 0x72 # F3 belongs to the SSH program after rebinding Find next.

    Open-Find
    Set-Query '('
    $null = Wait-Status '^Invalid regex'
    Press-Key 0x26 # Older searches restore their modes as well as the text.
    Wait-Query $query $false
    $null = Wait-Status '^[12] / 2$'
    Press-Key 0x26
    $null = Wait-Status '^[1-3] / 3$'
    Press-Key 0x26
    Wait-Query 'CaseOne' $true
    Press-Key 0x28
    Wait-Query $query $false
    Press-Key 0x28
    $null = Wait-Status '^[12] / 2$'
    Press-Key 0x28
    Wait-Query '(' $false
    $null = Wait-Status '^Invalid regex'

    # The first retained window ends at 10000. Neither end window contains 10001.
    $dense = 'Q[0-9]*'
    Set-Query $dense
    $edge = Wait-Status '^10000 / 10000\+$'
    Invoke-Button (Wait-Until 'open the focused match list at its boundary' { Find-Element $edge $button })
    Assert-ListHit 'Q10000'
    Press-Key 0x28 # Down into the next window
    Assert-ListHit 'Q10001' -Refresh
    Press-Key 0x26 # Up back to the last hit of the first window
    Assert-ListHit 'Q10000'
    Press-Key 27
    $null = Wait-PickerEditor 'Find in scrollback' 'dismiss the list without accepting'
    $null = Wait-Status '^10000 / 10000\+$'
    Press-Key 0x73 # F4 directly from focused Find
    Assert-ListHit 'Q10000' -Preview
    Press-Key 0x72 # F3 steps in the preview, despite the Find remapping.
    Assert-ListHit 'Q10001' -Preview -Refresh
    Press-Key 27
    $null = Wait-PickerEditor 'Find in scrollback' 'keep the original hit after preview'
    $null = Wait-Status '^10000 / 10000\+$'
    Assert-PagedMatch 'Q10000'
    Press-Key 13
    # Navigation clears the copy notice immediately. The old 10000 / 10000+
    # count can still be on screen until the worker publishes the next page.
    $middleStatus = '^1 / 10000\+ .*More on both sides$'
    $page = Wait-Status $middleStatus
    # The count opens the same pane-only list as Ctrl+Enter.
    Invoke-Button (Wait-Until 'open the interior match list' { Find-Element $page $button })
    $null = Wait-PickerEditor 'Find in all panes' 'list the interior match'
    $null = Wait-Until 'the focused result list includes the interior occurrence' {
        Get-PickerRows "^Pane $remote .*Q10001"
    }
    Press-Key 13
    $null = Wait-PickerEditor 'Find in scrollback' 'return to the interior page'
    $null = Wait-Status $middleStatus
    Assert-PagedMatch 'Q10001'
    Press-Key 0x70 # Rebound Find previous crosses the same boundary in reverse.
    $null = Wait-Status '^10000 / 10000\+$'
    Assert-PagedMatch 'Q10000'

    Invoke-NativeMenuAction 'Find copy options' 'Select match in copy mode'
    Wait-CopyHit 'Q10000'
    Press-Key 0x4e # n
    Wait-CopyHit 'Q10001'
    Press-Key 0x70 # Rebound Find previous (N)
    Wait-CopyHit 'Q10000'
    Press-Key 0xbd # Jump back to the match from the previous window.
    Wait-CopyHit 'Q10001'
    Press-Key 0xbb # Forward, back and step again from the restored hit.
    Wait-CopyHit 'Q10000'
    Press-Key 0xbd
    Wait-CopyHit 'Q10001'
    Press-Key 0x70
    Wait-CopyHit 'Q10000'
    Press-Key 0x32
    Press-Key 0x4e # 2n
    Wait-CopyHit 'Q10002'
    Press-Key 0x24 # Home narrows the selection to the first character.
    Wait-CopyHit 'Q10002' 'Q' 'Character selection'
    Press-Key 0x6a # Numpad * starts a literal search beyond the first 10,000 hits.
    Wait-CopyHit 'Q10003' 'Q'
    Press-Key 0x33
    Press-Key 0x70 # 3N
    Wait-CopyHit 'Q10000' 'Q'
    Press-Key 0xbd # The private literal search can resume after a jump too.
    Wait-CopyHit 'Q10003' 'Q'
    Press-Key 0x70
    Wait-CopyHit 'Q10002' 'Q'
    Press-Key 27
    $null = Wait-Until 'paged copy mode closed' { !(Copy-ModeOpen) }
    Wait-Focus $remote
    Open-Find

    # Start at the oldest row to exercise both wraps without walking 10,000 hits.
    Set-Query 'no-such-dense-hit'
    $null = Wait-Status '^No matches$'
    Close-Find $remote
    $doc = Wait-Until 'scrollable SSH document' { Find-Element ('Terminal ' + [char]0xb7 + ' palette-ssh') }
    $scroll = $doc.GetCurrentPattern([System.Windows.Automation.ScrollPattern]::Pattern)
    $scroll.SetScrollPercent(-1, 0)
    $null = Wait-Until 'start from the oldest retained row' { $scroll.Current.VerticalScrollPercent -eq 0 }
    Open-Find
    Set-Query $dense
    $null = Wait-Status '^1 / 10000\+$'
    Assert-PagedMatch 'Q1'
    Press-Key 0x70
    $null = Wait-Status '^10000 / 10000\+ .*Newest matches$'
    Assert-PagedMatch 'Q20003'
    Press-Key 0x71 # Rebound Find next wraps back to the first of all 20,003 matches.
    $null = Wait-Status '^1 / 10000\+$'
    Assert-PagedMatch 'Q1'
    Close-Find $remote

    Picker-Query 'Palette PowerShell'
    Press-Key 13
    Wait-Focus $local
    Open-Find -Palette
    Open-Highlights
    $null = Wait-Until 'colors stay in the SSH pane' { (Find-Element 'Keep coral highlights') -and !(Find-Element 'Clear coral highlights') }
    Close-Highlights
    Press-Key 0x26 # The SSH pane's queries stay private to that pane.
    $null = Wait-Status '^Find in scrollback$'
    Set-Query $query
    $null = Wait-Status '^No matches$'
    Close-Find $local
    foreach ($c in "'find-local-' + (40+2)".ToCharArray()) { Post-Key 0x102 ([uint32]$c) }
    Press-Key 13
    $null = Control @('wait-for-text','--pane',"$local",'--timeout','10','find-local-42')
} finally {
    Close-FixtureApp $app
}
