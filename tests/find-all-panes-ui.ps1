[CmdletBinding()]
param([Parameter(Mandatory)][string]$Gui, [Parameter(Mandatory)][string]$Cli,
      [Parameter(Mandatory)][string]$State)
$ErrorActionPreference = 'Stop'
. (Join-Path $PSScriptRoot 'support/native-ui.ps1')
Add-Type -Path (Join-Path $PSScriptRoot 'support/save-dialog.cs')
$env:W11TERM_EXPORT_SMOKE_DIR = $State
$env:W11TERM_DATA_DIR = Join-Path $State 'data'
$env:W11TERM_SETTINGS_PATH = Join-Path $State 'appearance.json'
$env:W11TERM_TEST_COPY_FILE = Join-Path $State 'copied-match.txt'
[IO.File]::WriteAllText($env:W11TERM_SETTINGS_PATH, '{"shortcuts":{"find_all_panes":"F6","command_palette":"F7","select_tab_1":"F8","select_tab_2":"F9"}}')
$profiles = Join-Path $State 'profiles.json'
$editType = [System.Windows.Automation.ControlType]::Edit
$buttonType = [System.Windows.Automation.ControlType]::Button
$valuePattern = [System.Windows.Automation.ValuePattern]::Pattern
$globalAction = 'Find in all panes' + [char]0x2026
$query = 'fleet.target'

# The result text can be readable before a replacement button is arranged.
# Wait for its invoke provider, then issue the action exactly once.
function Invoke-FindButton([string]$Name) {
    $invoke = Wait-Until "visible, enabled Find button '$Name'" {
        try {
            $button = Find-Element $Name $buttonType -Visible
            $pattern = $null
            if ($button -and $button.Current.IsEnabled -and
                $button.TryGetCurrentPattern([System.Windows.Automation.InvokePattern]::Pattern, [ref]$pattern)) {
                $pattern
            }
        } catch {
            if (!(Test-RetiredNativeProvider $_)) { throw }
        }
    }
    $invoke.Invoke()
}
function Find-Edit([string]$Name) {
    Wait-Until "focus in $Name" {
        $field = Find-Element $Name $editType
        if ($field -and $field.Current.HasKeyboardFocus) { $field }
    }
}
function Open-LocalFind {
    Run-Palette 'Find in scrollback    Ctrl+Shift+F'
    Find-Edit 'Find in scrollback'
}
function Wait-LocalStatus([string]$Value) {
    $condition = [System.Windows.Automation.PropertyCondition]::new(
        [System.Windows.Automation.AutomationElement]::AutomationIdProperty,'find-status')
    $null = Wait-Until "local Find status $Value" {
        $root = [System.Windows.Automation.AutomationElement]::FromHandle($window)
        $node = $root.FindFirst([System.Windows.Automation.TreeScope]::Descendants,$condition)
        $node -and $node.Current.Name -ceq $Value
    }
}
function Close-LocalFind {
    Press-Key 27
    $null = Wait-Until 'local Find closed' { !(Find-Element 'Find in scrollback' $editType) }
}
function Viewport([string]$Label, [string]$Witness) {
    return Wait-Until "$Witness visible in $Label" {
        $doc = Find-Element ('Terminal ' + [char]0xb7 + ' ' + $Label)
        $visible = Read-NativeDocumentText $doc
        if ($visible -and $visible.Contains($Witness)) { $visible }
    }
}
function Set-Anchor([string]$Label, [string]$Anchor) {
    $field = Open-LocalFind
    $field.GetCurrentPattern($valuePattern).SetValue($Anchor)
    Wait-LocalStatus '1 / 1'
    Close-LocalFind
    return Viewport $Label $Anchor
}
function Wait-Results([int]$SshCount = 2) {
    $condition = [System.Windows.Automation.PropertyCondition]::new(
        [System.Windows.Automation.AutomationElement]::ControlTypeProperty,$buttonType)
    $last = [ref]''
    try {
        return Wait-Until 'one accessible result per pane with its source, match count, and historical excerpt' {
            $root = [System.Windows.Automation.AutomationElement]::FromHandle($window)
            $labels = @($root.FindAll([System.Windows.Automation.TreeScope]::Descendants,$condition) |
                ForEach-Object { $_.Current.Name } | Where-Object { $_ -match '^Pane [0-9]+ ' })
            $last.Value = $labels -join ' / '
            if ($labels.Count -eq 2 -and $labels[0] -like "Pane $remote *palette-ssh*$SshCount match*ssh-first Fleet.Target north*" -and
                $labels[1] -like "Pane $local *Palette PowerShell*1 match*local-only Fleet.Target east*") { $labels }
        }
    } catch { throw "$_ Last result rows: $($last.Value)" }
}
function Preview-SecondSshMatch {
    Press-Key 0x72 # F3
    $null = Wait-Until 'the second SSH excerpt and the unchanged PowerShell result' {
        $rows = @(Get-PickerRows)
        $rows.Count -eq 2 -and $rows[0] -clike "Pane $remote *2 of 2 matches*ssh-second FLEET.TARGET south*" -and
            $rows[1] -clike "Pane $local *1 match*local-only Fleet.Target east*"
    }
    Wait-Focus $local
}
function Wait-ContextLines([string]$Pattern, [string]$Absent = '', [int]$Pane = $local) {
    $null = Wait-Until "selection context contains $Pattern" {
        $text = Read-NativeDocumentText (Find-Element 'Surrounding lines')
        $text -and $text -clike $Pattern -and (!$Absent -or !$text.Contains($Absent))
    }
    Wait-Focus $Pane
    $null = Find-Edit 'Find in all panes'
}
function Open-MatchList {
    Invoke-Button (Wait-Until 'list matches in the highlighted pane' {
        $button = Find-Element 'List matches in this pane' $buttonType -Visible
        if ($button -and $button.Current.IsEnabled) { $button }
    })
    $null = Wait-Until 'back button for the expanded result' { Find-Element 'Back to matching panes' $buttonType -Visible }
    $null = Find-Edit 'Find in all panes'
}
function Wait-SshMatches([int]$First, [int]$Total) {
    Wait-Until "page starting at occurrence $First in the background SSH pane" {
        $rows = @(Get-PickerRows '^Pane [0-9]+ ')
        if ($rows.Count -and $rows[0] -like "Pane $remote *$First of $Total matches*" -and
            !(($rows | Where-Object { $_ -notlike "Pane $remote *" }))) { $rows.Count }
    }
}
function Wait-CopyNotice([string]$Notice) {
    $status = [System.Windows.Automation.PropertyCondition]::new(
        [System.Windows.Automation.AutomationElement]::AutomationIdProperty, 'pane-search-status')
    $null = Wait-Until 'copy confirmation after the clipboard write completes' {
        $root = [System.Windows.Automation.AutomationElement]::FromHandle($window)
        $node = $root.FindFirst([System.Windows.Automation.TreeScope]::Descendants, $status)
        $node -and $node.Current.Name -like "$Notice*"
    }
}
function Copy-PreviewMatch([string]$Expected, [string]$Pattern, [int]$ExpectedPane = $local) {
    Invoke-Button (Wait-Until 'the complete occurrence is copyable' {
        $button = Find-Element 'Copy pane search match' $buttonType -Visible
        if ($button -and $button.Current.IsEnabled) { $button }
    })
    Wait-CopyNotice 'Match copied'
    if ([IO.File]::ReadAllText($env:W11TERM_TEST_COPY_FILE) -cne $Expected) {
        throw "Expected only the original spelling of '$Expected' on the clipboard"
    }
    Assert-Query (Find-Edit 'Find in all panes') $Pattern
    Wait-Focus $ExpectedPane
}
function Type-Terminal([string]$Text) {
    foreach ($c in $Text.ToCharArray()) { Post-Key 0x102 ([uint32]$c) }
}
function Live-Screen([int]$Pane) { (Control @('get-text','--pane',"$Pane")).text }
function Assert-Query($Field, [string]$Expected) {
    $value = $Field.GetCurrentPattern($valuePattern).Current.Value
    if ($value -cne $Expected) { throw "Expected saved Find query '$Expected', got '$value'" }
}

$app = Start-Process -FilePath $Gui -ArgumentList @('--profiles',('"' + $profiles + '"'),'--profile','palette-ssh','--cols','130','--rows','30') -PassThru -WindowStyle Hidden -RedirectStandardError (Join-Path $State 'gui.log')
try {
    $window = Wait-InputWindow
    $null = Wait-Until 'fixture control pipe' { Test-Path -LiteralPath (Get-ControlManifestPath $app.Id) }
    $remote = ((Control @('list')).sessions | Where-Object label -eq 'palette-ssh').id
    $null = Control @('wait-for-text','--pane',"$remote",'--timeout','15','ssh-window-search-ready')
    $local = (Control @('open','--profile','Palette PowerShell','--activate')).pane
    Wait-Focus $local
    $null = Control @('wait-for-text','--pane',"$local",'--timeout','15','PS ')
    # Assemble the search words at execution time so the echoed command cannot be a hit.
    $setup = '$global:FindAnswer=42; "local-only " + "Fleet." + "Target east"; 1..65 | % { "local old $_" }; "local-" + "prior-anchor"; 1..65 | % { "local recent $_" }; "global-ready-" + $global:FindAnswer'
    $packet = [Convert]::ToBase64String([Text.Encoding]::UTF8.GetBytes($setup + [char]13))
    $null = Control @('send-text','--pane',"$local",'--no-paste','--base64',$packet)
    $null = Control @('wait-for-text','--pane',"$local",'--timeout','15','global-ready-42')
    $panes = @((Control @('list')).sessions)
    if ($panes.Count -ne 2 -or @($panes.tab_id | Sort-Object -Unique).Count -ne 2) { throw 'Expected two terminal tabs' }
    if ((Live-Screen $remote) -match 'fleet.target' -or (Live-Screen $local) -match 'fleet.target') { throw 'Both hits must start above the live screens' }

    Press-Key 0x77 # F8, first tab
    Wait-Focus $remote
    $sshView = Set-Anchor 'palette-ssh' 'ssh-prior-anchor'
    Press-Key 0x78 # F9, second tab
    Wait-Focus $local
    $localView = Set-Anchor 'Palette PowerShell' 'local-prior-anchor'
    $field = Open-LocalFind
    Assert-Query $field 'local-prior-anchor'
    $beforeSsh = Live-Screen $remote
    $beforeLocal = Live-Screen $local

    # Open through the caret while ordinary Find owns focus.
    Invoke-Button (Wait-Until 'caret menu' { Find-Element 'Tab menu' $buttonType })
    Expand-TabCategory 'Find'
    Invoke-Button (Wait-Until 'Find in all panes menu action' { Find-Element ($globalAction + '    F6') })
    $all = Find-Edit 'Find in all panes'
    Assert-Query $all 'local-prior-anchor'
    $null = Wait-Until 'the menu searches for the current Find query immediately' {
        $rows = @(Get-PickerRows)
        $rows.Count -eq 1 -and $rows[0] -like "Pane $local *local-prior-anchor*"
    }
    $all.GetCurrentPattern($valuePattern).SetValue('no-such-global-result')
    $null = Wait-Until 'empty search result' { Find-Element 'No matching panes' }
    $all.GetCurrentPattern($valuePattern).SetValue('SSH history row')
    $null = Wait-Until 'many offscreen SSH matches in a single pane' {
        $rows = @(Get-PickerRows '^Pane [0-9]+ ')
        $rows.Count -eq 1 -and $rows[0] -like "Pane $remote *1 of 277 matches*"
    }
    Open-MatchList
    $pageSize = Wait-SshMatches 1 277
    Press-Key 0x22 # Page Down
    $null = Wait-SshMatches ($pageSize + 1) 277
    Press-Key 0x21 # Page Up
    $null = Wait-SshMatches 1 277
    Wait-Focus $local
    Press-Key 27
    $null = Wait-Until 'Escape returns to pane results' { Find-Element '1 matching pane' }
    $all = Find-Edit 'Find in all panes'
    $all.GetCurrentPattern($valuePattern).SetValue('no-such-global-result')
    $null = Wait-Until 'empty search result after paging' { Find-Element 'No matching panes' }
    Post-Key 0x102 ([uint32][char]'z')
    Press-Key 13
    $all = Find-Edit 'Find in all panes'
    $all.GetCurrentPattern($valuePattern).SetValue($query)
    $null = Wait-Results
    Preview-SecondSshMatch
    Copy-PreviewMatch 'FLEET.TARGET' $query
    Press-Key 0x73 # F4 previews just the highlighted session
    Wait-ContextLines '*SSH history row 103*ssh-second FLEET.TARGET south*SSH history row 107*'
    Invoke-FindButton 'Copy surrounding lines'
    $excerpt = @('SSH history row 103','SSH history row 104','ssh-second FLEET.TARGET south',
        'SSH history row 106','SSH history row 107') -join ([string][char]13 + [char]10)
    Wait-CopyNotice 'Surrounding lines copied'
    if ([IO.File]::ReadAllText($env:W11TERM_TEST_COPY_FILE) -cne $excerpt) {
        throw 'Expected five logical lines without display numbers'
    }
    Wait-Focus $local
    Copy-PreviewMatch 'FLEET.TARGET' $query
    Invoke-NativeMenuAction 'Surrounding line count' 'Matching line only'
    Wait-ContextLines '*ssh-second FLEET.TARGET south*' 'SSH history row'
    Invoke-FindButton 'Copy surrounding lines'
    Wait-CopyNotice 'Surrounding lines copied'
    if ([IO.File]::ReadAllText($env:W11TERM_TEST_COPY_FILE) -cne 'ssh-second FLEET.TARGET south') {
        throw 'Expected only the selected matching line'
    }
    # Pin just this one line. Expanding the preview must leave the reference intact.
    Invoke-NativeMenuAction 'Compare surrounding lines' 'Use as pane text reference'
    Wait-CopyNotice 'Surrounding lines pinned'
    Wait-ContextLines '*ssh-second FLEET.TARGET south*' 'SSH history row'
    Invoke-NativeMenuAction 'Surrounding line count' '5 lines on each side'
    Wait-ContextLines '*SSH history row 100*ssh-second FLEET.TARGET south*SSH history row 110*'
    Invoke-NativeMenuAction 'Surrounding line count' '2 lines on each side'
    Wait-ContextLines '*SSH history row 103*ssh-second FLEET.TARGET south*SSH history row 107*' 'SSH history row 102'
    Press-Key 40
    Wait-ContextLines '*local-only Fleet.Target east*local old 1*'
    Invoke-NativeMenuAction 'Compare surrounding lines' 'Compare with pane text reference'
    $null = Wait-Until 'the pinned SSH match alone and PowerShell with two neighbors on each side' {
        $text = Read-NativeDocumentText (Find-Element 'Text differences')
        $text -and $text.Contains('ssh-second FLEET.TARGET south') -and
            $text.Contains('local-only Fleet.Target east') -and $text.Contains('local old 2') -and
            !$text.Contains('local old 3') -and !$text.Contains('SSH history row') -and
            !$text.Contains('ssh-first') -and !(Find-Element 'Refresh current pane' $buttonType)
    }
    Invoke-FindButton 'Close comparison'
    Wait-ContextLines '*local-only Fleet.Target east*local old 2*' 'local old 3'
    Assert-Query (Find-Edit 'Find in all panes') $query
    if ([IO.File]::ReadAllText($env:W11TERM_TEST_COPY_FILE) -cne 'ssh-second FLEET.TARGET south') {
        throw 'Comparing context changed the clipboard'
    }
    Press-Key 38
    Press-Key 0x72
    Wait-ContextLines '*SSH history row 10*ssh-first Fleet.Target north*SSH history row 14*'
    Press-Key 0x72
    Wait-ContextLines '*SSH history row 103*ssh-second FLEET.TARGET south*SSH history row 107*'
    Press-Key 27
    $null = Wait-Until 'Esc restores pane rows at the same occurrence' {
        !(Find-Element 'Surrounding lines') -and @(Get-PickerRows).Count -eq 2
    }
    Open-MatchList
    $null = Wait-SshMatches 1 2
    Press-Key 38
    Invoke-FindButton 'Show surrounding lines'
    Wait-ContextLines '*SSH history row 10*ssh-first Fleet.Target north*SSH history row 14*'
    Invoke-NativeMenuAction 'Compare surrounding lines' 'Compare with pane text reference'
    $null = Wait-Until 'the expanded match list can compare two occurrences in the same SSH pane' {
        $text = Read-NativeDocumentText (Find-Element 'Text differences')
        $text -and $text.Contains('ssh-second FLEET.TARGET south') -and
            $text.Contains('ssh-first Fleet.Target north') -and $text.Contains('SSH history row 10') -and
            !$text.Contains('SSH history row 103') -and !$text.Contains('local-only')
    }
    Invoke-FindButton 'Close comparison'
    Wait-ContextLines '*SSH history row 10*ssh-first Fleet.Target north*SSH history row 14*'
    Press-Key 27
    $null = Wait-SshMatches 1 2
    Copy-PreviewMatch 'Fleet.Target' $query
    Press-Key 0x73
    Wait-ContextLines '*ssh-first Fleet.Target north*'
    Invoke-FindButton 'Back to matching panes'
    $null = Wait-Until 'the original preview survives Back' { Find-Element '2 matching panes' }
    Copy-PreviewMatch 'FLEET.TARGET' $query
    Press-Key 0x72 # wrap to the first occurrence
    $null = Wait-Results
    Copy-PreviewMatch 'Fleet.Target' $query
    Press-Key 40
    $null = Wait-Until 'moving the selection clears the previous copy confirmation' {
        Find-Element '2 matching panes'
    }
    Copy-PreviewMatch 'Fleet.Target' $query
    Select-NativeComboItem 'Pane search scope' 'This tab' -Close
    Assert-Query (Find-Edit 'Find in all panes') $query
    $null = Wait-Until 'the active tab contains only the PowerShell hit' {
        $rows = @(Get-PickerRows)
        $rows.Count -eq 1 -and $rows[0] -like "Pane $local *local-only Fleet.Target east*"
    }
    Select-NativeComboItem 'Pane search scope' 'This window' -Close
    Assert-Query (Find-Edit 'Find in all panes') $query
    $null = Wait-Results
    Wait-Focus $local
    if ((Live-Screen $remote) -cne $beforeSsh -or (Live-Screen $local) -cne $beforeLocal) { throw 'Searching changed the live terminal text' }
    Press-Key 27
    $field = Find-Edit 'Find in scrollback'
    Assert-Query $field 'local-prior-anchor'
    Wait-LocalStatus '1 / 1'
    Close-LocalFind
    if ((Viewport 'Palette PowerShell' 'local-prior-anchor') -cne $localView) { throw 'Cancel changed the active terminal viewport' }
    Press-Key 0x77
    Wait-Focus $remote
    if ((Viewport 'palette-ssh' 'ssh-prior-anchor') -cne $sshView) { throw 'Search changed the background SSH viewport' }
    $field = Open-LocalFind
    Assert-Query $field 'ssh-prior-anchor'
    Wait-LocalStatus '1 / 1'
    Close-LocalFind

    Press-Key 0x78
    Wait-Focus $local
    Press-Key 0x75 # F6, remapped global search from terminal input
    $all = Find-Edit 'Find in all panes'
    Assert-Query $all ''
    $all.GetCurrentPattern($valuePattern).SetValue($query)
    $null = Wait-Results
    Press-Key 13 # The visually first result belongs to the background SSH tab.
    Wait-Focus $remote
    $field = Find-Edit 'Find in scrollback'
    Assert-Query $field $query
    Wait-LocalStatus '1 / 2'
    Close-LocalFind
    $first = Viewport 'palette-ssh' 'ssh-first Fleet.Target north'
    if ($first.Contains('ssh-second FLEET.TARGET south')) { throw 'Expected separately visible SSH matches' }
    $field = Open-LocalFind
    Assert-Query $field $query
    Wait-LocalStatus '1 / 2'
    Press-Key 13
    Wait-LocalStatus '2 / 2'
    Close-LocalFind
    $null = Viewport 'palette-ssh' 'ssh-second FLEET.TARGET south'
    Type-Terminal 'global-ssh-ok'
    $null = Control @('wait-for-text','--pane',"$remote",'--timeout','15','global-ssh-ok')
    Press-Key 0x78
    Wait-Focus $local
    Type-Terminal 'Write-Output ("global-local-ok-" + $global:FindAnswer)'
    Press-Key 13
    $null = Control @('wait-for-text','--pane',"$local",'--timeout','15','global-local-ok-42')

    Press-Key 0x75 # Find in all panes from PowerShell again.
    $null = Find-Edit 'Find in all panes'
    (Wait-CheckBox 'Regular expression in all panes' ([System.Windows.Automation.ToggleState]::Off)).Toggle()
    $all = Find-Edit 'Find in all panes'
    $all.GetCurrentPattern($valuePattern).SetValue('[')
    $status = [System.Windows.Automation.PropertyCondition]::new(
        [System.Windows.Automation.AutomationElement]::AutomationIdProperty, 'pane-search-status')
    $null = Wait-Until 'invalid regex diagnostic' {
        $root = [System.Windows.Automation.AutomationElement]::FromHandle($window)
        $node = $root.FindFirst([System.Windows.Automation.TreeScope]::Descendants, $status)
        $node -and $node.Current.Name -like 'Invalid regex*'
    }
    $regex = 'Fleet[.]Target (north|south|east)'
    $all.GetCurrentPattern($valuePattern).SetValue($regex)
    $null = Wait-Results
    Open-MatchList
    $null = Wait-SshMatches 1 2
    Invoke-FindButton 'Show newest matches first'
    $null = Wait-Until 'newest SSH match first in the expanded list' {
        $rows = @(Get-PickerRows '^Pane [0-9]+ ')
        $rows.Count -eq 2 -and $rows[0] -clike "Pane $remote *1 of 2 matches*FLEET.TARGET south*" -and
            $rows[1] -clike "Pane $remote *2 of 2 matches*Fleet.Target north*"
    }
    Copy-PreviewMatch 'FLEET.TARGET south' $regex
    Press-Key 0x73
    Wait-ContextLines '*SSH history row 103*ssh-second FLEET.TARGET south*SSH history row 107*'
    Press-Key 13
    Wait-Focus $remote
    Assert-Query (Find-Edit 'Find in scrollback') $regex
    Wait-LocalStatus '2 / 2'
    # Direct F4 starts on the selected occurrence, even in newest-first order.
    Press-Key 0x73
    Wait-ContextLines '*SSH history row 103*ssh-second FLEET.TARGET south*SSH history row 107*' -Pane $remote
    Press-Key 0x72
    Wait-ContextLines '*SSH history row 10*ssh-first Fleet.Target north*SSH history row 14*' -Pane $remote
    Press-Key 27
    Assert-Query (Find-Edit 'Find in scrollback') $regex
    Wait-LocalStatus '2 / 2'
    Invoke-FindButton '2 / 2'
    Assert-Query (Find-Edit 'Find in all panes') $regex
    $null = Wait-SshMatches 1 2
    $null = Wait-Until 'reopened match list keeps newest first' { Find-Element 'Show oldest matches first' $buttonType -Visible }
    Copy-PreviewMatch 'FLEET.TARGET south' $regex $remote
    Press-Key 0x77 # F8 changes order while the picker owns input
    $null = Wait-Until 'oldest match first again' {
        $rows = @(Get-PickerRows '^Pane [0-9]+ ')
        $rows.Count -eq 2 -and $rows[0] -clike "Pane $remote *1 of 2 matches*Fleet.Target north*"
    }
    Copy-PreviewMatch 'Fleet.Target north' $regex $remote
    Press-Key 13
    Assert-Query (Find-Edit 'Find in scrollback') $regex
    Wait-LocalStatus '1 / 2'
    Press-Key 13
    Wait-LocalStatus '2 / 2'
    [IO.File]::WriteAllText($env:W11TERM_TEST_COPY_FILE, 'before local copy')
    Invoke-Button (Wait-Until 'copy the chosen regex hit in focused Find' {
        $button = Find-Element 'Copy current match' $buttonType -Visible
        if ($button -and $button.Current.IsEnabled) { $button }
    })
    Wait-LocalStatus ('2 / 2 ' + [char]0xb7 + ' Match copied')
    if ([IO.File]::ReadAllText($env:W11TERM_TEST_COPY_FILE) -cne 'FLEET.TARGET south') {
        throw 'Focused Find did not copy the original spelling of the second match'
    }
    # WinUI can still be closing a previous popup when the next status appears.
    # Wait for each flyout to close and retry only opening the menu.
    $copyAnchor = 'Copy current line'
    Invoke-NativeFlyoutAction 'Find copy options' 'Copy current line' -Anchor $copyAnchor
    Wait-LocalStatus ('2 / 2 ' + [char]0xb7 + ' Line copied')
    if ([IO.File]::ReadAllText($env:W11TERM_TEST_COPY_FILE) -cne 'ssh-second FLEET.TARGET south') {
        throw 'The full current SSH line was not copied'
    }
    $contextMenu = 'With context (2 lines each side)'
    $crlf = [string][char]13 + [char]10
    $valuesMenu = 'Only matching text'
    # The optional last column is empty on the second hit. Preserve that tab and the original case.
    $tableQuery = '(?<site>fleet\.target)(?: (?<dir>north))?'
    (Find-Edit 'Find in scrollback').GetCurrentPattern($valuePattern).SetValue($tableQuery)
    Wait-LocalStatus '2 / 2'
    Invoke-NativeFlyoutAction 'Find copy options' 'Copy capture table' -Anchor $copyAnchor -Submenu $valuesMenu -VisibleItem
    Wait-LocalStatus ('2 / 2 ' + [char]0xb7 + ' Capture table copied')
    $captureTable = "site`tdir", "Fleet.Target`tnorth", "FLEET.TARGET`t" -join $crlf
    if ([IO.File]::ReadAllText($env:W11TERM_TEST_COPY_FILE) -cne $captureTable) {
        throw 'Expected named columns and both SSH matches with a blank final capture'
    }
    Assert-Query (Find-Edit 'Find in scrollback') $tableQuery
    [IO.File]::WriteAllText($env:W11TERM_TEST_COPY_FILE, 'save captures sentinel')
    Invoke-NativeFlyoutAction 'Find copy options' ('Save capture table' + [char]0x2026) -Anchor $copyAnchor -Submenu $valuesMenu -VisibleItem
    $dialog = Wait-OwnedDialog 'Save capture table'
    $captureName = "pane-$remote-captures.tsv"
    Set-ExportFixtureName $dialog $captureName
    $null = Wait-Until 'save the capture table' { [FixtureDialog]::ClickButton($dialog, 1) }
    $capturePath = Join-Path $State $captureName
    $null = Wait-Until 'capture table file' { [IO.File]::Exists($capturePath) }
    if ([IO.File]::ReadAllText($capturePath) -cne $captureTable -or
        [IO.File]::ReadAllText($env:W11TERM_TEST_COPY_FILE) -cne 'save captures sentinel') {
        throw 'Saving the capture table changed the clipboard or did not match the copied TSV'
    }
    Wait-Focus $remote
    $field = Find-Edit 'Find in scrollback'
    Assert-Query $field $tableQuery
    $field.GetCurrentPattern($valuePattern).SetValue($regex)
    Wait-LocalStatus '2 / 2'
    Assert-Query (Find-Edit 'Find in scrollback') $regex
    $values = 'Fleet.Target north' + $crlf + 'FLEET.TARGET south'
    $groupMenu = @($valuesMenu, 'Group 1')
    Invoke-NativeFlyoutAction 'Find copy options' 'Copy group 1' -Anchor $copyAnchor -Submenu $groupMenu -VisibleItem
    Wait-LocalStatus ('2 / 2 ' + [char]0xb7 + ' Captures copied')
    if ([IO.File]::ReadAllText($env:W11TERM_TEST_COPY_FILE) -cne ('north' + $crlf + 'south')) {
        throw 'Find should extract only the matching compass directions from both SSH lines'
    }
    Invoke-NativeFlyoutAction 'Find copy options' 'Copy counts for group 1' -Anchor $copyAnchor -Submenu $groupMenu -VisibleItem
    Wait-LocalStatus ('2 / 2 ' + [char]0xb7 + ' Counts copied')
    $counts = "Count`tValue", "1`tnorth", "1`tsouth" -join $crlf
    if ([IO.File]::ReadAllText($env:W11TERM_TEST_COPY_FILE) -cne $counts) {
        throw 'Direction counts should contain a header and maintain first-seen order for ties'
    }
    Invoke-NativeFlyoutAction 'Find copy options' ('Browse counts for group 1' + [char]0x2026) -Anchor $copyAnchor -Submenu $groupMenu -VisibleItem
    $filter = Find-Edit 'Filter counted values'
    $southCount = '1 ' + [char]0xb7 + ' south'
    $northCount = '1 ' + [char]0xb7 + ' north'
    $null = Wait-Until 'ranked capture rows' {
        (Find-Element $northCount $buttonType -Visible) -and (Find-Element $southCount $buttonType -Visible)
    }
    $filter.GetCurrentPattern($valuePattern).SetValue('OU')
    $null = Wait-Until 'filtered capture rows' {
        (Find-Element $southCount $buttonType -Visible) -and !(Find-Element $northCount $buttonType -Visible)
    }
    Invoke-FindButton 'Copy counted value'
    $null = Wait-Until 'copy one capture without its count' {
        [IO.File]::ReadAllText($env:W11TERM_TEST_COPY_FILE) -ceq 'south'
    }
    Invoke-NativeFlyoutAction 'Export counted values' 'Copy listed counts' -Anchor 'Copy listed counts'
    $null = Wait-Until 'only the filtered count and header reach the clipboard' {
        [IO.File]::ReadAllText($env:W11TERM_TEST_COPY_FILE) -ceq ("Count`tValue" + $crlf + "1`tsouth")
    }
    $null = Find-Edit 'Filter counted values'
    Invoke-FindButton 'Pin counts as reference'
    $null = Wait-Until 'counts pinned' { Find-Element 'Clear pinned counts' $buttonType -Visible }
    $null = Find-Edit 'Filter counted values'
    Press-Key 27
    Assert-Query (Find-Edit 'Find in scrollback') $regex
    Wait-LocalStatus '2 / 2'
    Assert-Query (Find-Edit 'Find in scrollback') $regex
    Invoke-NativeFlyoutAction 'Find copy options' 'Copy each match' -Anchor $copyAnchor -Submenu $valuesMenu -VisibleItem
    Wait-LocalStatus ('2 / 2 ' + [char]0xb7 + ' Matches copied')
    if ([IO.File]::ReadAllText($env:W11TERM_TEST_COPY_FILE) -cne $values) {
        throw 'Expected just the two highlighted values in their original order and spelling'
    }
    Invoke-NativeFlyoutAction 'Find copy options' 'Copy unique matches' -Anchor $copyAnchor -Submenu $valuesMenu -VisibleItem
    Wait-LocalStatus ('2 / 2 ' + [char]0xb7 + ' Unique matches copied')
    if ([IO.File]::ReadAllText($env:W11TERM_TEST_COPY_FILE) -cne $values) { throw 'Wrong unique matches' }
    [IO.File]::WriteAllText($env:W11TERM_TEST_COPY_FILE, 'save values sentinel')
    Invoke-NativeFlyoutAction 'Find copy options' ('Save unique matches' + [char]0x2026) -Anchor $copyAnchor -Submenu $valuesMenu -VisibleItem
    $dialog = Wait-OwnedDialog 'Save matching text'
    $valuesName = "pane-$remote-unique-values.txt"
    Set-ExportFixtureName $dialog $valuesName
    $null = Wait-Until 'save the unique matches' { [FixtureDialog]::ClickButton($dialog, 1) }
    $valuesPath = Join-Path $State $valuesName
    $null = Wait-Until 'unique values file' { [IO.File]::Exists($valuesPath) }
    if ([IO.File]::ReadAllText($valuesPath) -cne $values -or
        [IO.File]::ReadAllText($env:W11TERM_TEST_COPY_FILE) -cne 'save values sentinel') {
        throw 'Saving unique matches changed the clipboard or wrote different text'
    }
    Wait-Focus $remote
    Assert-Query (Find-Edit 'Find in scrollback') $regex
    $north = 'SSH history row 10','SSH history row 11','ssh-first Fleet.Target north','SSH history row 13','SSH history row 14' -join $crlf
    $south = 'SSH history row 103','SSH history row 104','ssh-second FLEET.TARGET south','SSH history row 106','SSH history row 107' -join $crlf
    $both = $north + $crlf + '--' + $crlf + $south
    Invoke-NativeFlyoutAction 'Find copy options' 'Copy current line with context' -Anchor $copyAnchor -Submenu $contextMenu -VisibleItem
    Wait-LocalStatus ('2 / 2 ' + [char]0xb7 + ' Line and context copied')
    if ([IO.File]::ReadAllText($env:W11TERM_TEST_COPY_FILE) -cne $south) { throw 'Wrong current context' }
    Invoke-NativeFlyoutAction 'Find copy options' 'Copy all matches with context' -Anchor $copyAnchor -Submenu $contextMenu -VisibleItem
    Wait-LocalStatus ('2 / 2 ' + [char]0xb7 + ' Matches and context copied')
    if ([IO.File]::ReadAllText($env:W11TERM_TEST_COPY_FILE) -cne $both) { throw 'Wrong combined search context' }
    Assert-Query (Find-Edit 'Find in scrollback') $regex
    Invoke-NativeFlyoutAction 'Find copy options' 'Copy all matching lines' -Anchor $copyAnchor
    Wait-LocalStatus ('2 / 2 ' + [char]0xb7 + ' Matching lines copied')
    $expectedLines = 'ssh-first Fleet.Target north' + [char]13 + [char]10 + 'ssh-second FLEET.TARGET south'
    if ([IO.File]::ReadAllText($env:W11TERM_TEST_COPY_FILE) -cne $expectedLines) {
        throw 'Copy matching lines missed an offscreen hit or included an unrelated line'
    }
    [IO.File]::WriteAllText($env:W11TERM_TEST_COPY_FILE, 'clipboard is independent')
    $saveAction = 'Save all matching lines' + [char]0x2026
    Invoke-NativeFlyoutAction 'Find copy options' $saveAction -Anchor $copyAnchor
    $dialog = Wait-OwnedDialog 'Save matching lines'
    $suggested = Get-ExportSuggestion $dialog "pane-$remote-matches.txt"
    $null = Wait-Until 'cancel matching lines export' { [FixtureDialog]::ClickButton($dialog, 2) }
    Assert-Query (Find-Edit 'Find in scrollback') $regex
    $saved = Join-Path $State "pane-$remote-matches.txt"
    if (Test-Path -LiteralPath (Join-Path $State $suggested)) { throw 'Cancelling the export wrote a file' }
    Invoke-NativeFlyoutAction 'Find copy options' $saveAction -Anchor $copyAnchor
    $dialog = Wait-OwnedDialog 'Save matching lines'
    Set-ExportFixtureName $dialog ([IO.Path]::GetFileName($saved))
    $null = Wait-Until 'save the SSH matching lines' { [FixtureDialog]::ClickButton($dialog, 1) }
    $null = Wait-Until 'matching lines file is published' { [IO.File]::Exists($saved) }
    if ([IO.File]::ReadAllText($saved) -cne $expectedLines -or
        [IO.File]::ReadAllText($env:W11TERM_TEST_COPY_FILE) -cne 'clipboard is independent') {
        throw 'Saving a filtered log changed the clipboard or included unrelated lines'
    }
    Wait-Focus $remote
    Assert-Query (Find-Edit 'Find in scrollback') $regex
    $contextPath = Join-Path $State 'search-context.txt'
    Invoke-NativeFlyoutAction 'Find copy options' ('Save all matches with context' + [char]0x2026) -Anchor $copyAnchor -Submenu $contextMenu -VisibleItem
    $dialog = Wait-OwnedDialog 'Save matching lines'
    $null = Wait-Until 'set a different filename for matching lines and context' {
        [FixtureDialog]::SetTimestampedFilename($dialog, $contextPath, "pane-$remote-matches.txt")
    }
    $null = Wait-Until 'save nearby SSH lines' { [FixtureDialog]::ClickButton($dialog, 1) }
    $null = Wait-Until 'matching lines and their neighbors saved' { [IO.File]::Exists($contextPath) }
    if ([IO.File]::ReadAllText($contextPath) -cne $both -or
        [IO.File]::ReadAllText($env:W11TERM_TEST_COPY_FILE) -cne 'clipboard is independent') {
        throw 'Saving context changed the clipboard or captured different rows'
    }
    Wait-Focus $remote
    Assert-Query (Find-Edit 'Find in scrollback') $regex
    Press-Key 13
    Wait-LocalStatus '1 / 2'
    Invoke-FindButton 'Copy current match'
    Wait-LocalStatus ('1 / 2 ' + [char]0xb7 + ' Match copied')
    if ([IO.File]::ReadAllText($env:W11TERM_TEST_COPY_FILE) -cne 'Fleet.Target north') {
        throw 'Focused Find reused a previous match after navigation'
    }
    Press-Key 13
    Wait-LocalStatus '2 / 2'
    Close-LocalFind
    $null = Viewport 'palette-ssh' 'ssh-second FLEET.TARGET south'
    Press-Key 0x78
    Wait-Focus $local
    Press-Key 0x75
    $null = Find-Edit 'Find in all panes'
    (Wait-CheckBox 'Regular expression in all panes' ([System.Windows.Automation.ToggleState]::Off)).Toggle()
    $all = Find-Edit 'Find in all panes'
    $all.GetCurrentPattern($valuePattern).SetValue($regex)
    $null = Wait-Results
    (Wait-CheckBox 'Match case in all panes' ([System.Windows.Automation.ToggleState]::Off)).Toggle()
    (Wait-CheckBox 'Whole word in all panes' ([System.Windows.Automation.ToggleState]::Off)).Toggle()
    $null = Find-Edit 'Find in all panes'
    $null = Wait-Results 1
    Select-NativeComboItem 'Pane search scope' 'This profile' -Close
    $null = Wait-Until 'the case-sensitive regex still matches only the active PowerShell profile' {
        $rows = @(Get-PickerRows)
        $rows.Count -eq 1 -and $rows[0] -like "Pane $local *local-only Fleet.Target east*"
    }
    Press-Key 0x76 # F7 cycles back to All windows.
    Assert-Query (Find-Edit 'Find in all panes') $regex
    $null = Wait-Results 1
    Press-Key 13
    Wait-Focus $remote
    $field = Find-Edit 'Find in scrollback'
    Assert-Query $field $regex
    $null = Wait-CheckBox 'Regular expression' ([System.Windows.Automation.ToggleState]::On)
    $null = Wait-CheckBox 'Whole word' ([System.Windows.Automation.ToggleState]::On)
    $null = Wait-CheckBox 'Match case' ([System.Windows.Automation.ToggleState]::On)
    Wait-LocalStatus '1 / 1'
    Press-Key 0x73
    Wait-ContextLines '*SSH history row 10*ssh-first Fleet.Target north*SSH history row 14*' -Pane $remote
    Press-Key 0x73
    Assert-Query (Find-Edit 'Find in scrollback') $regex
    Wait-LocalStatus '1 / 1'
    Invoke-FindButton '1 / 1'
    Wait-ContextLines '*SSH history row 10*ssh-first Fleet.Target north*SSH history row 14*' -Pane $remote
    Press-Key 27
    Assert-Query (Find-Edit 'Find in scrollback') $regex
    Wait-LocalStatus '1 / 1'

    Invoke-Button (Wait-Until 'expand this search from the Find bar' {
        Find-Element 'Search this query in all panes' $buttonType -Visible
    })
    $all = Find-Edit 'Find in all panes'
    Assert-Query $all $regex
    $null = Wait-CheckBox 'Regular expression in all panes' ([System.Windows.Automation.ToggleState]::On)
    $null = Wait-CheckBox 'Match case in all panes' ([System.Windows.Automation.ToggleState]::On)
    $null = Wait-CheckBox 'Whole word in all panes' ([System.Windows.Automation.ToggleState]::On)
    $null = Wait-Results 1
    $all.GetCurrentPattern($valuePattern).SetValue('no-such-regex')
    $null = Wait-Until 'edits stay in the wider search' { Find-Element 'No matching panes' }
    Press-Key 27
    Assert-Query (Find-Edit 'Find in scrollback') $regex
    Wait-LocalStatus '1 / 1'
    Press-Key 0x75 # F6 works while the pane search field owns focus.
    Assert-Query (Find-Edit 'Find in all panes') $regex
    $null = Wait-Results 1
    Press-Key 27
    Assert-Query (Find-Edit 'Find in scrollback') $regex
    Wait-Focus $remote

    # A named query survives the picker and pane switch, including all three options.
    Invoke-FindButton 'Saved terminal searches'
    $null = Find-Edit 'Filter saved searches'
    Invoke-FindButton ('Save current' + [char]0x2026)
    $name = Find-Edit 'Saved search name'
    $name.GetCurrentPattern($valuePattern).SetValue('Fleet errors')
    Press-Key 13
    $null = Wait-Until 'saved query is available' { Find-Element 'Use saved search Fleet errors' $buttonType }
    Press-Key 27
    Assert-Query (Find-Edit 'Find in scrollback') $regex

    # Reuse the same library from a narrower pane search without changing the local Find bar.
    Press-Key 0x75
    $null = Find-Edit 'Find in all panes'
    $null = Wait-Results 1
    Select-NativeComboItem 'Pane search scope' 'This tab' -Close
    $null = Wait-Until 'SSH tab only' {
        $rows = @(Get-PickerRows)
        $rows.Count -eq 1 -and $rows[0] -like "Pane $remote *Fleet.Target north*"
    }
    Invoke-FindButton 'Show newest matches first'
    (Wait-CheckBox 'Regular expression in all panes' ([System.Windows.Automation.ToggleState]::On)).Toggle()
    $all = Find-Edit 'Find in all panes'
    $all.GetCurrentPattern($valuePattern).SetValue('no-such-query')
    $null = Wait-Until 'unmatched pane search' { Find-Element ('No matching panes ' + [char]0xb7 + ' Newest first') }
    Invoke-FindButton 'Saved searches for pane search'
    Invoke-FindButton ('Save current' + [char]0x2026)
    $name = Find-Edit 'Saved search name'
    $name.GetCurrentPattern($valuePattern).SetValue('Future event')
    Invoke-FindButton 'Save search'
    $null = Wait-Until 'saved despite no matches' { Find-Element 'Use saved search Future event' $buttonType }
    if (Find-Element 'Highlight saved search Future event' $buttonType) { throw 'Pane highlights appeared in a window-wide search' }
    Press-Key 27
    Assert-Query (Find-Edit 'Find in all panes') 'no-such-query'
    Invoke-FindButton 'Saved searches for pane search'
    Invoke-FindButton 'Use saved search Fleet errors'
    Assert-Query (Find-Edit 'Find in all panes') $regex
    $null = Wait-CheckBox 'Regular expression in all panes' ([System.Windows.Automation.ToggleState]::On)
    $null = Wait-Until 'restored regex stays newest first and scoped to the SSH tab' {
        $rows = @(Get-PickerRows)
        $rows.Count -eq 1 -and $rows[0] -like "Pane $remote *Fleet.Target north*" -and
            (Find-Element 'Show oldest matches first' $buttonType -Visible)
    }
    Press-Key 27
    Assert-Query (Find-Edit 'Find in scrollback') $regex

    # Compare against a different pane. The pin includes north even though
    # the list was filtered down to south when the user pinned it.
    Close-LocalFind
    Press-Key 0x78
    Wait-Focus $local
    $field = Open-LocalFind
    $null = Wait-CheckBox 'Regular expression' ([System.Windows.Automation.ToggleState]::Off)
    Invoke-FindButton 'Saved terminal searches'
    $filter = Find-Edit 'Filter saved searches'
    $filter.GetCurrentPattern($valuePattern).SetValue('nothing-matches')
    $null = Wait-Until 'empty library filter' { Find-Element 'No searches match this filter.' }
    $filter.GetCurrentPattern($valuePattern).SetValue('SOUTH')
    $null = Wait-Until 'found query by regex source' { Find-Element 'Use saved search Fleet errors' $buttonType }
    Invoke-FindButton 'Highlight saved search Fleet errors'
    $null = Wait-Until 'saved regex assigned without closing the search library' {
        (Find-Element 'Stop highlighting saved search Fleet errors' $buttonType) -and
            (Find-Element 'Clear coral highlights' $buttonType)
    }
    Assert-Query (Find-Edit 'Filter saved searches') 'SOUTH'
    Press-Key 27
    $null = Find-Edit 'Find in scrollback'
    $null = Wait-CheckBox 'Regular expression' ([System.Windows.Automation.ToggleState]::Off)
    Invoke-FindButton 'Saved terminal searches'
    $filter = Find-Edit 'Filter saved searches'
    $filter.GetCurrentPattern($valuePattern).SetValue('SOUTH')
    Invoke-FindButton 'Stop highlighting saved search Fleet errors'
    $null = Wait-Until 'saved pattern unmarked' {
        (Find-Element 'Highlight saved search Fleet errors' $buttonType) -and
            (Find-Element 'Keep coral highlights' $buttonType)
    }
    Assert-Query (Find-Edit 'Filter saved searches') 'SOUTH'
    Press-Key 13
    Assert-Query (Find-Edit 'Find in scrollback') $regex
    $null = Wait-CheckBox 'Regular expression' ([System.Windows.Automation.ToggleState]::On)
    $null = Wait-CheckBox 'Match case' ([System.Windows.Automation.ToggleState]::On)
    $null = Wait-CheckBox 'Whole word' ([System.Windows.Automation.ToggleState]::On)
    Wait-LocalStatus '1 / 1'
    Invoke-FindButton 'Saved terminal searches'
    # Rename without replacing the pattern, then explicitly replace a different query.
    Invoke-FindButton 'Edit saved search Future event'
    $name = Find-Edit 'Saved search name'
    Assert-Query $name 'Future event'
    $name.GetCurrentPattern($valuePattern).SetValue('Later')
    Invoke-FindButton 'Save changes'
    $null = Wait-Until 'renamed saved search' { Find-Element 'Use saved search Later' $buttonType }
    Invoke-FindButton 'Edit saved search Later'
    $null = Find-Edit 'Saved search name'
    (Wait-CheckBox 'Use current Find query and options' ([System.Windows.Automation.ToggleState]::Off)).Toggle()
    Invoke-FindButton 'Save changes'
    $filter = Find-Edit 'Filter saved searches'
    $filter.GetCurrentPattern($valuePattern).SetValue('south')
    $null = Wait-Until 'updated query now matches the pattern filter' { Find-Element 'Use saved search Later' $buttonType }
    Invoke-FindButton 'Remove saved search Fleet errors'
    $null = Wait-Until 'confirm search removal' { Find-Element 'Confirm removal' $buttonType }
    Press-Key 27
    Invoke-FindButton 'Remove saved search Fleet errors'
    Invoke-FindButton 'Confirm removal'
    $null = Wait-Until 'only the chosen search was removed' {
        (Find-Element 'Use saved search Later' $buttonType) -and !(Find-Element 'Use saved search Fleet errors' $buttonType)
    }
    Press-Key 27
    Assert-Query (Find-Edit 'Find in scrollback') $regex
    Invoke-NativeFlyoutAction 'Find copy options' ('Browse counts for group 1' + [char]0x2026) -Anchor $copyAnchor -Submenu $groupMenu -VisibleItem
    $null = Find-Edit 'Filter counted values'
    Invoke-FindButton 'Compare with pinned counts'
    $deltaUp = ' ' + [char]0xb7 + ' 0 ' + [char]0x2192 + ' 1 ' + [char]0xb7 + ' +1'
    $deltaDown = ' ' + [char]0xb7 + ' 1 ' + [char]0x2192 + ' 0 ' + [char]0xb7 + ' -1'
    $null = Wait-Until 'new and removed directions in the PowerShell and SSH count comparison' {
        (Find-Element ('east' + $deltaUp) $buttonType -Visible) -and
        (Find-Element ('north' + $deltaDown) $buttonType -Visible) -and
        (Find-Element ('south' + $deltaDown) $buttonType -Visible)
    }
    [IO.File]::WriteAllText($env:W11TERM_TEST_COPY_FILE,'save counts sentinel')
    Invoke-NativeFlyoutAction 'Export counted values' ('Save listed changes' + [char]0x2026) -Anchor 'Copy listed changes'
    $dialog = Wait-OwnedDialog 'Save matching text'
    $compareName = "pane-$local-group-1-count-changes.txt"
    Set-ExportFixtureName $dialog $compareName
    $null = Wait-Until 'save the comparison' { [FixtureDialog]::ClickButton($dialog,1) }
    $comparePath = Join-Path $State $compareName
    $null = Wait-Until 'saved count comparison' { [IO.File]::Exists($comparePath) }
    $expectedChanges = "Before`tNow`tChange`tValue","0`t1`t+1`teast","1`t0`t-1`tnorth","1`t0`t-1`tsouth" -join $crlf
    if ([IO.File]::ReadAllText($comparePath) -cne $expectedChanges -or
        [IO.File]::ReadAllText($env:W11TERM_TEST_COPY_FILE) -cne 'save counts sentinel') {
        throw 'Expected signed changes in display order with no clipboard writes'
    }
    $null = Find-Edit 'Filter counted values'
    Invoke-FindButton 'Show current counts'
    $null = Wait-Until 'return to current counts' { Find-Element ('1 ' + [char]0xb7 + ' east') $buttonType -Visible }
    Invoke-FindButton 'Clear pinned counts'
    $null = Wait-Until 'release reference' { Find-Element 'Pin counts as reference' $buttonType -Visible }
    $null = Find-Edit 'Filter counted values'
    Press-Key 27
    Assert-Query (Find-Edit 'Find in scrollback') $regex
    Wait-Focus $local
} catch {
    throw "$($_.Exception.Message)$([char]10)$($_.ScriptStackTrace)"
} finally {
    Close-FixtureApp $app
}
