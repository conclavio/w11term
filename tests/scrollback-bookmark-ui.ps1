[CmdletBinding()]
param([Parameter(Mandatory)][string]$Gui, [Parameter(Mandatory)][string]$Cli,
      [Parameter(Mandatory)][string]$State)
$ErrorActionPreference = 'Stop'
. (Join-Path $PSScriptRoot 'support/native-ui.ps1')
Add-Type -Path (Join-Path $PSScriptRoot 'support/save-dialog.cs')
$env:W11TERM_EXPORT_SMOKE_DIR = $State
$env:W11TERM_DATA_DIR = Join-Path $State 'data'
$env:W11TERM_TEST_COPY_FILE = Join-Path $State 'bookmark-clipboard'
$env:W11TERM_SETTINGS_PATH = Join-Path $State 'appearance.json'
[IO.File]::WriteAllText($env:W11TERM_SETTINGS_PATH, '{"shortcuts":{"command_palette":"F7","toggle_scrollback_bookmark":"F2","find_scrollback_bookmark":"F4","find_window_bookmarks":"F6","previous_bookmark":"F8","next_bookmark":"F9"}}')
$profiles = Join-Path $State 'profiles.json'
$picker = 'Search scrollback bookmarks'
$find = 'Find scrollback bookmark' + [char]0x2026

function Run-BoundAction([string]$Command, [string]$Chord) {
    $field = Open-Palette $Command
    $field.GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern).SetValue($Command)
    Invoke-PaletteResult "$Command    $Chord"
}

function Document {
    Find-Element ('Terminal ' + [char]0xb7 + ' palette-ssh') ([System.Windows.Automation.ControlType]::Document)
}

function Visible {
    try {
        $doc = Document
        if ($doc) {
            $pattern = $doc.GetCurrentPattern([System.Windows.Automation.TextPattern]::Pattern)
            $pattern.GetVisibleRanges()[0].GetText(-1)
        }
    } catch {
        if ($_.Exception.GetBaseException() -isnot [System.Windows.Automation.ElementNotAvailableException]) { throw }
    }
}

function Scroll-Viewport([string]$Description, [scriptblock]$Change) {
    $null = Wait-Until $Description {
        try {
            $doc = Document
            if ($doc) {
                $scroll = $doc.GetCurrentPattern([System.Windows.Automation.ScrollPattern]::Pattern)
                if ($scroll.Current.VerticallyScrollable) {
                    & $Change $scroll
                    return $true
                }
            }
        } catch {
            if ($_.Exception.GetBaseException() -isnot [System.Windows.Automation.ElementNotAvailableException]) { throw }
        }
    }
}

function Buttons {
    $root = [System.Windows.Automation.AutomationElement]::FromHandle($window)
    $type = [System.Windows.Automation.PropertyCondition]::new(
        [System.Windows.Automation.AutomationElement]::ControlTypeProperty,
        [System.Windows.Automation.ControlType]::Button)
    foreach ($item in $root.FindAll([System.Windows.Automation.TreeScope]::Descendants, $type)) {
        if ($item.Current.IsEnabled) { $item.Current.Name }
    }
}

function Bookmark-Button([string]$Prefix) {
    Buttons | Where-Object { $_.StartsWith($Prefix) } |
        Select-Object -First 1
}

function Copy-BookmarkRange([string]$Expected, [string]$Editor, [string]$Query) {
    [IO.File]::WriteAllText($env:W11TERM_TEST_COPY_FILE, 'previous contents')
    Invoke-NativeMenuAction 'Bookmark copy options' 'Copy between bookmarks'
    try {
        $null = Wait-Until "inclusive range in terminal order for '$Query'" {
            (Find-Element 'Bookmark range copied') -and
                [IO.File]::ReadAllText($env:W11TERM_TEST_COPY_FILE) -ceq $Expected
        }
    } catch {
        $actual = [IO.File]::ReadAllText($env:W11TERM_TEST_COPY_FILE)
        $i = 0
        while ($i -lt $actual.Length -and $i -lt $Expected.Length -and $actual[$i] -ceq $Expected[$i]) { $i++ }
        $start = [Math]::Max(0, $i - 20)
        $sample = $actual.Substring($start, [Math]::Min(70, $actual.Length - $start))
        throw "$_ First difference at $i. Got $($actual.Length) of $($Expected.Length). Copied=$([bool](Find-Element 'Bookmark range copied')). Sample $($sample | ConvertTo-Json -Compress)"
    }
    $field = Wait-PickerEditor $Editor 'range copy leaves the picker focused'
    if ($field.GetCurrentPattern($value).Current.Value -cne $Query) { throw 'Range copy changed the filter' }
    $field
}

function Copy-BookmarkLine([string]$Expected, [string]$Editor, [string]$Query) {
    [IO.File]::WriteAllText($env:W11TERM_TEST_COPY_FILE, 'previous contents')
    Invoke-Button (Wait-Until 'enabled copy for selected bookmark' {
        $button = Find-Element 'Copy bookmarked line'
        if ($button -and $button.Current.IsEnabled) { $button }
    })
    $null = Wait-Until 'complete bookmarked line without labels, hidden characters or wrap breaks' {
        (Find-Element 'Bookmarked line copied') -and
            [IO.File]::ReadAllText($env:W11TERM_TEST_COPY_FILE) -ceq $Expected
    }
    $field = Wait-PickerEditor $Editor 'return to the bookmark search after copying'
    if ($field.GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern).Current.Value -cne $Query) {
        throw 'Copy changed the bookmark search'
    }
}

$app = Start-Process -FilePath $Gui -ArgumentList @('--profiles', ('"' + $profiles + '"'), '--profile', 'palette-ssh') -WindowStyle Hidden -PassThru -RedirectStandardError (Join-Path $State 'gui.log')
try {
    $window = Wait-InputWindow
    $null = Wait-Until 'control pipe' { Test-Path -LiteralPath (Get-ControlManifestPath $app.Id) }
    $pane = ((Control @('list')).sessions | Where-Object label -eq 'palette-ssh').id
    $null = Control @('wait-for-text','--pane',"$pane",'--timeout','15','deploy-stream-ready')
    Scroll-Viewport 'scroll to oldest row' { param($scroll) $scroll.SetScrollPercent(-1, 0) }
    $null = Wait-Until 'oldest row' { (Visible) -like 'ready*' }
    Scroll-Viewport 'scroll to Alpha anchor' {
        param($scroll)
        $scroll.Scroll([System.Windows.Automation.ScrollAmount]::NoAmount, [System.Windows.Automation.ScrollAmount]::SmallIncrement)
    }
    $null = Wait-Until 'Alpha anchor' { (Visible) -like 'Deploy Alpha checkpoint*' }
    Press-Key 0x71 # F2 adds Alpha directly.
    Press-Key 0x73 # F4 searches the focused pane.
    $null = Wait-PickerEditor $picker 'confirm the keyboard bookmark'
    $null = Wait-Until 'only Alpha is marked before scrolling further' {
        (Bookmark-Button 'Deploy Alpha checkpoint') -and !(Bookmark-Button 'Deploy Omega checkpoint')
    }
    Copy-BookmarkLine 'Deploy Alpha checkpoint' $picker ''
    Press-Key 27
    $null = Wait-Until 'Alpha stays in place after dismissing its preview' {
        !(Find-Element $picker) -and (Visible) -like 'Deploy Alpha checkpoint*'
    }

    Scroll-Viewport 'scroll to Omega anchor' {
        param($scroll)
        $scroll.Scroll([System.Windows.Automation.ScrollAmount]::NoAmount, [System.Windows.Automation.ScrollAmount]::SmallIncrement)
    }
    try {
        $null = Wait-Until 'Omega anchor' { (Visible) -like 'Deploy Omega checkpoint*' }
    } catch {
        $top = [string](Visible)
        throw "$_ top of SSH viewport $($top.Substring(0,[Math]::Min(100,$top.Length)))"
    }
    Run-BoundAction 'Toggle scrollback bookmark' 'F2'

    Scroll-Viewport 'return to live output' { param($scroll) $scroll.SetScrollPercent(-1, 100) }
    $null = Wait-Until 'live tail' { (Visible) -like '*deploy-stream-ready*' }

    # Build live -> Omega -> Alpha, then advance the live edge without shell input.
    $back = 'Jump back in scrollback'
    $forward = 'Jump forward in scrollback'
    Press-Key 0x77 # F8, previous bookmark
    $null = Wait-Until 'previous bookmark from live reaches Omega' { (Visible) -like 'Deploy Omega checkpoint*' }
    Press-Key 0x77
    $null = Wait-Until 'previous bookmark from Omega reaches Alpha' { (Visible) -like 'Deploy Alpha checkpoint*' }
    [IO.File]::Delete([IO.File]::ReadAllText((Join-Path $State 'reader-gate')))
    $null = Control @('wait-for-text','--pane',"$pane",'--timeout','15','after-reader')
    Run-Palette $back
    $null = Wait-Until 'Back restores the intervening bookmark' { (Visible) -like 'Deploy Omega checkpoint*' }
    Run-Palette $back
    $null = Wait-Until 'Back follows the new live edge' { (Visible) -like '*after-reader*' }
    Run-Palette $forward
    $null = Wait-Until 'Forward returns to Omega' { (Visible) -like 'Deploy Omega checkpoint*' }

    # Branch at Omega. The old Forward destination (Alpha) must be discarded.
    $button = [System.Windows.Automation.ControlType]::Button
    Invoke-Button (Wait-Until 'branch to live output' { Find-Element 'Jump to live output' $button -Visible })
    $null = Wait-Until 'live after the new jump' { (Visible) -like '*after-reader*' }
    $field = Open-Palette $forward
    $field.GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern).SetValue($forward)
    $null = Wait-Until 'Forward is disabled after branching' {
        $row = Find-Element $forward $button
        $row -and !$row.Current.IsEnabled
    }
    Press-Key 27
    $null = Wait-Until 'closing the palette keeps the live view' {
        !(Find-Element 'Search commands') -and (Visible) -like '*after-reader*'
    }

    Run-Palette 'Find in scrollback    Ctrl+Shift+F'
    $search = Wait-PickerEditor 'Find in scrollback' 'bookmark from Find'
    $value = [System.Windows.Automation.ValuePattern]::Pattern
    $search.GetCurrentPattern($value).SetValue('Omega')
    try {
        $null = Wait-Until 'Find recognizes the existing Omega bookmark' {
            Bookmark-Button 'Remove bookmark from match'
        }
    } catch {
        throw "$_ Buttons: $((Buttons) -join ', ')"
    }
    Press-Key 0x71
    $null = Wait-Until 'the assigned toggle clears the selected mark while Find stays open' {
        (Bookmark-Button 'Bookmark current match') -and
            ($search.GetCurrentPattern($value).Current.Value -ceq 'Omega')
    }
    Invoke-Button (Find-Element 'Bookmark current match')
    $search = Wait-PickerEditor 'Find in scrollback' 'focus returns after bookmarking the match'
    $null = Wait-Until 'the star restores the Omega bookmark without scrolling' {
        (Bookmark-Button 'Remove bookmark from match') -and
            ($search.GetCurrentPattern($value).Current.Value -ceq 'Omega')
    }
    $search.GetCurrentPattern($value).SetValue('no-such-find-bookmark')
    $null = Wait-Until 'no result disables the star' {
        $star = Find-Element 'Bookmark current match'
        $star -and !$star.Current.IsEnabled
    }
    Press-Key 27
    $null = Wait-Until 'close Find after marking' { !(Find-Element 'Find in scrollback' ([System.Windows.Automation.ControlType]::Edit)) }
    $null = Wait-Until 'the marked match is below the viewport top' { (Visible) -like 'ready*Deploy Omega checkpoint*' }
    Scroll-Viewport 'return from Find to live output' { param($scroll) $scroll.SetScrollPercent(-1, 100) }
    $null = Wait-Until 'live tail after bookmark action' { (Visible) -like '*deploy-stream-ready*' }
    $before = Wait-Until 'live SSH viewport' { Visible }
    # Temporarily mark the final gated row. Even filtered-out Omega is inside this range.
    Press-Key 0x71
    Press-Key 0x73
    $field = Wait-PickerEditor $picker 'Find scrollback bookmark'
    $query = "'alpha' | ^after-reader"
    $field.GetCurrentPattern($value).SetValue($query)
    $null = Wait-Until 'only Alpha and the live row are listed' {
        (Bookmark-Button 'Deploy Alpha checkpoint') -and (Bookmark-Button 'after-reader') -and
            !(Bookmark-Button 'Deploy Omega checkpoint')
    }
    $omega = 'Deploy Omega checkpoint' + (' ' * 7) + 'end ' + ('z' * 224)
    $pair = "Deploy Alpha checkpoint`r`n$omega"
    $numbered = (0..199 | ForEach-Object { 'deploy-log-{0:D3}' -f $_ }) -join "`r`n"
    # The SSH peer acknowledges each window change before releasing the reader gate.
    $range = "$pair`r`n$numbered`r`ndeploy-stream-ready"
    foreach ($ack in ($before -split '\r?\n' -match '^ssh-grid-\d+x\d+ *$')) {
        $range += "`r`n$($ack.TrimEnd())`r`n"
    }
    $range += "`r`nafter-reader"
    $null = Copy-BookmarkRange $range $picker $query
    [IO.File]::WriteAllText($env:W11TERM_TEST_COPY_FILE, 'keep the clipboard')
    $saveRange = 'Save bookmark range as text' + [char]0x2026
    $title = 'Save bookmark range'
    Invoke-NativeMenuAction 'Bookmark copy options' $saveRange
    $dialog = Wait-OwnedDialog $title
    $suggestion = Get-ExportSuggestion $dialog 'scrollback-range.txt'
    $null = Wait-Until 'cancel range export' { [FixtureDialog]::ClickButton($dialog, 2) }
    $null = Wait-Until 'range export canceled' { Find-Element 'Bookmark range save canceled' }
    $field = Wait-PickerEditor $picker 'range cancel restores the picker'
    if ($field.GetCurrentPattern($value).Current.Value -cne $query -or
        [IO.File]::Exists((Join-Path $State $suggestion)) -or
        [IO.File]::ReadAllText($env:W11TERM_TEST_COPY_FILE) -cne 'keep the clipboard') {
        throw 'Cancel changed the range query or clipboard, or created a file'
    }
    Invoke-NativeMenuAction 'Bookmark copy options' $saveRange
    $dialog = Wait-OwnedDialog $title
    $null = Get-ExportSuggestion $dialog 'scrollback-range.txt'
    $path = Join-Path $State 'range.txt'
    Save-ComparisonDialog $title $path
    $null = Wait-Until 'saved the range' { [IO.File]::Exists($path) -and (Find-Element 'Bookmark range saved') }
    $field = Wait-PickerEditor $picker 'range save restores the picker'
    if ($field.GetCurrentPattern($value).Current.Value -cne $query -or
        [IO.File]::ReadAllText($path) -cne $range -or
        [IO.File]::ReadAllText($env:W11TERM_TEST_COPY_FILE) -cne 'keep the clipboard') {
        throw 'Range export changed the filter or clipboard, or differed from the copied text'
    }
    Wait-Focus $pane
    $field.GetCurrentPattern($value).SetValue('^after-reader')
    $null = Wait-Until 'isolate the temporary endpoint' {
        (Bookmark-Button 'after-reader') -and !(Bookmark-Button 'Deploy Alpha checkpoint')
    }
    Press-Key 0x71
    $null = Wait-PickerEditor 'Bookmark name' 'edit the temporary endpoint'
    Invoke-Button (Find-Element 'Remove scrollback bookmark')
    $field = Wait-PickerEditor $picker 'return after removing the temporary endpoint'
    $field.GetCurrentPattern($value).SetValue('')
    try {
        $null = Wait-Until 'both bookmark previews' {
            (Bookmark-Button 'Deploy Alpha checkpoint') -and (Bookmark-Button 'Deploy Omega checkpoint')
        }
    } catch {
        throw "$_ Visible buttons: $((Buttons) -join ', ')"
    }
    $value = [System.Windows.Automation.ValuePattern]::Pattern
    $field.GetCurrentPattern($value).SetValue('missing-marker')
    $null = Wait-Until 'empty bookmark search' { Find-Element 'No matching scrollback bookmarks' }
    if (Bookmark-Button 'Copy bookmarked line') { throw 'Copy enabled with no bookmark' }
    if (Bookmark-Button 'Bookmark copy options') { throw 'List copy enabled with no bookmarks' }
    $query = "^deploy 'alpha' | 'omega' back$"
    $field.GetCurrentPattern($value).SetValue($query)
    $null = Wait-Until 'alternatives and the position suffix keep both marked lines' {
        (Bookmark-Button 'Deploy Alpha checkpoint') -and (Bookmark-Button 'Deploy Omega checkpoint')
    }
    Press-Key 0x70 # F1 opens syntax help.
    $null = Wait-Until 'syntax help keeps the query' {
        (Find-Element 'Scrollback bookmark search syntax') -and
            (Find-Element $picker).GetCurrentPattern($value).Current.Value -ceq $query
    }
    Press-Key 0x70
    $null = Wait-Until 'syntax help closes' { !(Find-Element 'Scrollback bookmark search syntax') }
    $null = Wait-PickerEditor $picker 'closing bookmark syntax help'
    Press-Key 27
    $null = Wait-Until 'bookmark search closes without scrolling' {
        !(Find-Element $picker) -and (Visible) -ceq $before
    }
    Press-Key 0x73
    $field = Wait-PickerEditor $picker 'search before a resize'
    $field.GetCurrentPattern($value).SetValue('^deploy alpha')
    $null = Wait-Until 'first search has the Alpha mark' { Bookmark-Button 'Deploy Alpha checkpoint' }
    $grid = (Control @('list')).sessions | Where-Object id -eq $pane
    $cols = if ($grid.cols -gt 88) { 84 } else { 92 }
    $null = Control @('resize','--pane',"$pane",'--cols',"$cols",'--rows',"$($grid.rows)")
    $null = Wait-Until 'the old coordinates expire' { Find-Element 'The pane changed. Press F5 to refresh bookmarks.' }
    Press-Key 0x74
    $field = Wait-PickerEditor $picker 'F5 refreshes the resized pane'
    $null = Wait-Until 'refresh keeps the query and uses new row coordinates' {
        ($field.GetCurrentPattern($value).Current.Value -ceq '^deploy alpha') -and
            (Bookmark-Button 'Deploy Alpha checkpoint') -and !(Bookmark-Button 'Deploy Omega checkpoint')
    }
    Press-Key 27
    $null = Wait-Until 'return to live SSH output after refreshing' {
        !(Find-Element $picker) -and (Visible) -like '*deploy-stream-ready*'
    }

    $local = (Control @('open','--profile','Palette PowerShell','--activate')).pane
    Wait-Focus $local
    $null = Control @('wait-for-text','--pane',"$local",'--timeout','20','PS ')
    $null = Control @('send-text','--pane',"$local",'--no-paste','#markZebra')
    $null = Control @('wait-for-text','--pane',"$local",'--timeout','15','markZebra')
    Press-Key 0x71
    $windowFind = 'Find bookmarks across panes' + [char]0x2026
    $windowPicker = 'Search bookmarks across panes'
    Run-BoundAction $windowFind 'F6'
    $field = Wait-PickerEditor $windowPicker 'window bookmark search'
    $null = Wait-Until 'marked lines identify both source panes' {
        $rows = Buttons
        ($rows -like "Deploy Alpha checkpoint*Pane $pane *palette-ssh*") -and
            ($rows -like "Deploy Omega checkpoint*Pane $pane *palette-ssh*") -and
            ($rows -like "*markZebra*Pane $local *Palette PowerShell*")
    }
    # A control request updates the app while the flyout is open. Its item
    # and handler must survive a render unrelated to the search.
    $action = Get-NativeMenuAction 'Bookmark copy options' 'Copy all listed lines' -VisibleItem
    Wait-Focus $local
    Invoke-Button $action
    $null = Wait-Until 'all three complete lines, with no labels, hidden text or pane metadata' {
        if (!(Find-Element 'Listed lines copied')) { return $false }
        $copied = [IO.File]::ReadAllText($env:W11TERM_TEST_COPY_FILE) -split "\r\n"
        $copied.Count -eq 3 -and ($copied -ccontains 'Deploy Alpha checkpoint') -and
            ($copied -ccontains $omega) -and ($copied -clike '*markZebra*') -and
            !($copied -clike '*Palette PowerShell*')
    }
    Wait-Focus $local
    $field = Wait-PickerEditor $windowPicker 'copy all leaves the picker active'
    $field.GetCurrentPattern($value).SetValue('^deploy')
    $null = Wait-Until 'only the two SSH bookmarks remain in the window search' {
        $rows = Buttons
        ($rows -like "Deploy Alpha checkpoint*Pane $pane *") -and
            ($rows -like "Deploy Omega checkpoint*Pane $pane *") -and !($rows -like '*markZebra*')
    }
    $field = Copy-BookmarkRange $pair $windowPicker '^deploy'
    Wait-Focus $local
    $field.GetCurrentPattern($value).SetValue('^deploy omega palette-ssh')
    $null = Wait-Until 'window search combines the line with the original profile name' {
        (Bookmark-Button 'Deploy Omega checkpoint') -and !(Bookmark-Button 'Deploy Alpha checkpoint')
    }
    Invoke-NativeMenuAction 'Bookmark copy options' 'Start range here'
    $null = Wait-Until 'Omega is the range start' { Bookmark-Button 'Clear range start' }
    $field = Wait-PickerEditor $windowPicker 'start a range without leaving the picker'
    $field.GetCurrentPattern($value).SetValue('markZebra')
    $null = Wait-Until 'only the local mark is listed' { (Buttons) -like "*markZebra*Pane $local *" }
    # A different pane has no compatible endpoint. Listed copy still works independently.
    $action = Get-NativeMenuAction 'Bookmark copy options' 'Copy all listed lines' -VisibleItem
    $crossPane = Wait-Until 'range action for the local mark' {
        Find-Element 'Copy between bookmarks' ([System.Windows.Automation.ControlType]::MenuItem)
    }
    if ($crossPane.Current.IsEnabled) { throw 'Range copy offered across different panes' }
    Invoke-Button $action
    $null = Wait-Until 'listed copy ignores the range start on SSH' {
        if (!(Find-Element 'Listed lines copied')) { return }
        $line = [IO.File]::ReadAllText($env:W11TERM_TEST_COPY_FILE)
        $line -clike '*markZebra*' -and !$line.Contains('Deploy')
    }
    $field = Wait-PickerEditor $windowPicker 'select an earlier endpoint on SSH'
    $field.GetCurrentPattern($value).SetValue('^deploy alpha')
    $null = Wait-Until 'Alpha is listed while the range start is filtered out' {
        (Bookmark-Button 'Deploy Alpha checkpoint') -and !(Bookmark-Button 'Deploy Omega checkpoint')
    }
    $null = Copy-BookmarkRange $pair $windowPicker '^deploy alpha'
    Wait-Focus $local
    Invoke-Button (Find-Element 'Clear range start' ([System.Windows.Automation.ControlType]::Button))
    $null = Wait-Until 'the range start strip disappears' { !(Find-Element 'Clear range start') }
    $field = Wait-PickerEditor $windowPicker 'clear returns focus to the same search'
    if ($field.GetCurrentPattern($value).Current.Value -cne '^deploy alpha') { throw 'Clear changed the search' }
    Wait-Focus $local
    Press-Key 27
    $null = Wait-Until 'Escape leaves the local tab focused' { !(Find-Element $windowPicker) }
    Wait-Focus $local
    Press-Key 0x75
    $field = Wait-PickerEditor $windowPicker 'reopen window bookmark search'
    $field.GetCurrentPattern($value).SetValue('^deploy omega palette-ssh')
    $null = Wait-Until 'the remote bookmark can be reached from PowerShell' {
        (Bookmark-Button 'Deploy Omega checkpoint') -and !(Bookmark-Button 'Deploy Alpha checkpoint')
    }
    Press-Key 0x71 # F2 edits the result even when F2 toggles a mark outside search.
    $name = Wait-PickerEditor 'Bookmark name' 'name the selected SSH line'
    $name.GetCurrentPattern($value).SetValue('Rollout gate')
    Press-Key 13
    $field = Wait-PickerEditor $windowPicker 'saved name returns to the window query'
    $null = Wait-Until 'the original line still matches alongside its new name' {
        ($field.GetCurrentPattern($value).Current.Value -ceq '^deploy omega palette-ssh') -and
            ((Bookmark-Button 'Rollout gate') -like '*Deploy Omega checkpoint*')
    }
    Invoke-NativeMenuAction 'Bookmark copy options' 'Copy listed bookmarks as Markdown'
    $null = Wait-Until 'the filtered Markdown contains the named SSH mark only' {
        if (!(Find-Element 'Bookmarks copied as Markdown')) { return $false }
        $md = [IO.File]::ReadAllText($env:W11TERM_TEST_COPY_FILE) -replace '\r\n', [char]10
        $md -ceq ("# Scrollback bookmarks`n`n## 1 " + [char]0xb7 + " Pane $pane " + [char]0xb7 +
            " Rollout gate`n`n" + '```text' + "`n$omega`n" + '```' + "`n")
    }
    Wait-Focus $local
    $null = Wait-PickerEditor $windowPicker 'filtered bookmark copy preserves search input'
    $expected = [IO.File]::ReadAllText($env:W11TERM_TEST_COPY_FILE) -replace '\r\n', [char]10
    [IO.File]::WriteAllText($env:W11TERM_TEST_COPY_FILE, 'keep the clipboard')
    $save = 'Save listed bookmarks as Markdown' + [char]0x2026
    Invoke-NativeMenuAction 'Bookmark copy options' $save
    $dialog = Wait-OwnedDialog 'Save scrollback bookmarks'
    $suggestion = Get-ExportSuggestion $dialog 'scrollback-bookmarks.md'
    $null = Wait-Until 'cancel the bookmark export' { [FixtureDialog]::ClickButton($dialog, 2) }
    $null = Wait-Until 'cancellation returns to bookmark search' { Find-Element 'Bookmark save canceled' }
    $field = Wait-PickerEditor $windowPicker 'restore search after canceling'
    if ($field.GetCurrentPattern($value).Current.Value -cne '^deploy omega palette-ssh' -or
        (Test-Path -LiteralPath (Join-Path $State $suggestion))) { throw 'Cancel changed the filter or created a file' }
    Invoke-NativeMenuAction 'Bookmark copy options' $save
    $dialog = Wait-OwnedDialog 'Save scrollback bookmarks'
    # Validate the suggestion once. If Shell interrupts typing, the editor
    # can already contain part of our path on the next attempt.
    $null = Get-ExportSuggestion $dialog 'scrollback-bookmarks.md'
    $path = Join-Path $State 'rollout.md'
    Save-ComparisonDialog 'Save scrollback bookmarks' $path
    $null = Wait-Until 'filtered bookmarks saved' { [IO.File]::Exists($path) -and (Find-Element 'Bookmarks saved') }
    $field = Wait-PickerEditor $windowPicker 'restore search after saving'
    if ($field.GetCurrentPattern($value).Current.Value -cne '^deploy omega palette-ssh' -or
        [IO.File]::ReadAllText($path) -cne $expected -or
        [IO.File]::ReadAllText($env:W11TERM_TEST_COPY_FILE) -cne 'keep the clipboard') {
        throw 'Save changed the filter, included unrelated text or touched the clipboard'
    }
    Wait-Focus $local
    Invoke-Button (Find-Element 'Refresh bookmark search')
    $field = Wait-PickerEditor $windowPicker 'refresh all panes with the toolbar button'
    $null = Wait-Until 'window refresh keeps the query and label' {
        ($field.GetCurrentPattern($value).Current.Value -ceq '^deploy omega palette-ssh') -and
            (Bookmark-Button 'Refresh bookmark search') -and (Bookmark-Button 'Rollout gate')
    }
    Invoke-Button (Find-Element 'Edit scrollback bookmark')
    $name = Wait-PickerEditor 'Bookmark name' 'edit an existing bookmark'
    if ($name.GetCurrentPattern($value).Current.Value -cne 'Rollout gate') { throw 'Missing saved name' }
    $name.GetCurrentPattern($value).SetValue('Discard me')
    Press-Key 27
    $field = Wait-PickerEditor $windowPicker 'Escape cancels just the edit'
    $null = Wait-Until 'cancelling keeps the label' { Bookmark-Button 'Rollout gate' }
    Wait-Focus $local
    Press-Key 13
    Wait-Focus $pane
    $null = Wait-Until 'the original SSH viewport begins at the chosen mark' {
        !(Find-Element $windowPicker) -and (Visible) -like 'Deploy Omega checkpoint*'
    }

    $split = (Control @('split-pane','--pane',"$pane",'--profile','Palette PowerShell','--axis','columns','--activate')).pane
    $null = Control @('wait-for-text','--pane',"$split",'--timeout','20','PS ')
    $null = Control @('zoom-pane','--pane',"$split",'--on')
    $null = Wait-Until 'the SSH pane is hidden behind the zoomed PowerShell split' {
        $states = (Control @('list')).sessions
        ($states | Where-Object { $_.id -eq $split -and $_.active }) -and
            ($states | Where-Object { $_.id -eq $pane -and !$_.visible })
    }
    Press-Key 0x75
    $field = Wait-PickerEditor $windowPicker 'search the hidden SSH split'
    $field.GetCurrentPattern($value).SetValue('^rollout palette-ssh')
    $null = Wait-Until 'the name survives the new split and zoom' {
        ((Bookmark-Button 'Rollout gate') -like '*Deploy Omega checkpoint*') -and !(Bookmark-Button 'Deploy Alpha')
    }
    Copy-BookmarkLine ('Deploy Omega checkpoint' + (' ' * 7) + 'end ' + ('z' * 224)) $windowPicker '^rollout palette-ssh'
    Wait-Focus $split
    $null = Wait-Until 'copy leaves the source hidden behind the zoomed split' {
        $states = (Control @('list')).sessions
        ($states | Where-Object { $_.id -eq $pane -and !$_.visible })
    }
    $field = Wait-PickerEditor $windowPicker 'window bookmark search stays focused'
    $field.GetCurrentPattern($value).SetValue('^deploy dplalph')
    $null = Wait-Until 'the hidden SSH split has its own matching mark' {
        Bookmark-Button 'Deploy Alpha checkpoint'
    }
    Press-Key 13
    Wait-Focus $pane
    try {
        $null = Wait-Until 'zoom follows the chosen SSH bookmark' {
            $states = (Control @('list')).sessions
            ($states | Where-Object { $_.id -eq $split -and !$_.visible }) -and
                (Visible) -like 'Deploy Alpha checkpoint*'
        }
    } catch {
        $states = (Control @('list')).sessions | Select-Object id,active,visible,cols,rows,label
        $top = [string](Visible)
        throw "$_ panes $($states | ConvertTo-Json -Compress), visible $($top.Substring(0,[Math]::Min(110,$top.Length)))"
    }
    Scroll-Viewport 'return to live output before focused search' { param($scroll) $scroll.SetScrollPercent(-1, 100) }
    $null = Wait-Until 'live after the zoomed jump' { (Visible) -like '*deploy-stream-ready*' }

    Run-BoundAction $find 'F4'
    $field = Wait-PickerEditor $picker 'Find scrollback bookmark'
    $field.GetCurrentPattern($value).SetValue('^rollout')
    $null = Wait-Until 'a local lookup also finds the saved name' { Bookmark-Button 'Rollout gate' }
    Press-Key 0x71
    $name = Wait-PickerEditor 'Bookmark name' 'remove only the name'
    $name.GetCurrentPattern($value).SetValue('')
    Invoke-Button (Find-Element 'Save bookmark name')
    $field = Wait-PickerEditor $picker 'cleared name returns to focused search'
    $null = Wait-Until 'the cleared name stops matching' { Find-Element 'No matching scrollback bookmarks' }
    $field.GetCurrentPattern($value).SetValue('^deploy omega')
    $null = Wait-Until 'the underlying bookmark survives' { Bookmark-Button 'Deploy Omega checkpoint' }
    $field.GetCurrentPattern($value).SetValue('^deploy dplalph !omega')
    $null = Wait-Until 'filtered Alpha bookmark' {
        (Bookmark-Button 'Deploy Alpha checkpoint') -and !(Bookmark-Button 'Deploy Omega checkpoint')
    }
    Press-Key 13
    $null = Wait-Until 'selected bookmark at the top of the SSH viewport' {
        !(Find-Element $picker) -and (Visible) -like 'Deploy Alpha checkpoint*'
    }
    Wait-Focus $pane
    Press-Key 0x78
    $null = Wait-Until 'next bookmark shortcut reaches Omega' { (Visible) -like 'Deploy Omega checkpoint*' }
    Press-Key 0x77
    $null = Wait-Until 'previous bookmark shortcut reaches Alpha' { (Visible) -like 'Deploy Alpha checkpoint*' }
    Press-Key 0x75
    $field = Wait-PickerEditor $windowPicker 'remove a different pane bookmark'
    $field.GetCurrentPattern($value).SetValue('markZebra')
    $null = Wait-Until 'select the local mark from SSH' { (Buttons) -like "*markZebra*Pane $local *" }
    Press-Key 0x71
    $null = Wait-PickerEditor 'Bookmark name' 'edit the PowerShell mark'
    Invoke-Button (Find-Element 'Remove scrollback bookmark')
    $field = Wait-PickerEditor $windowPicker 'return to the original search after removal'
    $null = Wait-Until 'remove only the selected result' {
        ($field.GetCurrentPattern($value).Current.Value -ceq 'markZebra') -and
            !((Buttons) -like "*markZebra*Pane $local *")
    }
    Press-Key 27
    $null = Wait-Until 'remove without changing panes or scrolling' {
        !(Find-Element $windowPicker) -and (Visible) -like 'Deploy Alpha checkpoint*'
    }
    Press-Key 0x75
    $null = Wait-PickerEditor $windowPicker 'verify removal against a fresh worker read'
    $null = Wait-Until 'only the SSH marks remain' {
        (Bookmark-Button 'Deploy Alpha checkpoint') -and (Bookmark-Button 'Deploy Omega checkpoint') -and
            !((Buttons) -like "*markZebra*Pane $local *")
    }
    Press-Key 27
    $null = Wait-Until 'bookmark picker closes' { !(Find-Element $windowPicker) }
    Wait-Focus $pane
    foreach ($c in 'after-bookmark'.ToCharArray()) { Post-Key 0x102 ([uint32]$c) }
    $null = Control @('wait-for-text','--pane',"$pane",'--timeout','10','after-bookmark')

    # The selected line comes from SSH, but a bookmark review has no implicit
    # command target or pane capture. A clean fixture has no model credentials.
    [IO.File]::WriteAllText($env:W11TERM_TEST_COPY_FILE, 'unchanged')
    Press-Key 0x75
    $field = Wait-PickerEditor $windowPicker 'choose just the wrapped SSH mark for analysis'
    $field.GetCurrentPattern($value).SetValue('^deploy omega palette-ssh')
    $null = Wait-Until 'filter before opening the review' {
        (Bookmark-Button 'Deploy Omega checkpoint') -and !(Bookmark-Button 'Deploy Alpha checkpoint')
    }
    Invoke-NativeMenuAction 'Bookmark copy options' ('Review listed bookmarks in Analysis' + [char]0x2026)
    $draft = "# Scrollback bookmarks`n`n## 1 " + [char]0xb7 + " Pane $pane`n`n" + '```text' + "`n$omega`n" + '```'
    $null = Wait-Until 'editable bookmark review with no hidden text, filter, profile or other output' {
        $editor = Find-Element 'OpenRouter request preview' ([System.Windows.Automation.ControlType]::Edit)
        $editor -and $editor.Current.IsEnabled -and
            ($editor.GetCurrentPattern($value).Current.Value.TrimEnd() -replace '\r\n?', [char]10) -ceq $draft -and
            (Find-Element 'Review bookmark names and lines for secrets before sharing') -and
            !(Find-Element $windowPicker)
    }
    if ((Find-Element "Go to source pane $pane") -or (Find-Element 'Send reviewed request') -or
        [IO.File]::ReadAllText($env:W11TERM_TEST_COPY_FILE) -cne 'unchanged') {
        throw 'Review inherited a terminal, offered an unconfigured send or changed the clipboard'
    }

    # Start the plain-text review independently of the listed-bookmark Markdown draft.
    Run-Palette 'Close tab    Ctrl+Shift+W'
    $edit = [System.Windows.Automation.ControlType]::Edit
    $null = Wait-Until 'listed bookmark review closed' { !(Find-Element 'OpenRouter request preview' $edit) }
    $null = Control @('focus-pane','--pane',"$pane")
    Wait-Focus $pane
    Press-Key 0x75
    $field = Wait-PickerEditor $windowPicker 'select both SSH bookmarks for review'
    $field.GetCurrentPattern($value).SetValue('^deploy')
    $null = Wait-Until 'both range endpoints are available' {
        (Bookmark-Button 'Deploy Alpha checkpoint') -and (Bookmark-Button 'Deploy Omega checkpoint')
    }
    Invoke-NativeMenuAction 'Bookmark copy options' ('Review bookmark range in Analysis' + [char]0x2026)
    $null = Wait-Until 'editable range review contains only the inclusive plain text' {
        $editor = Find-Element 'OpenRouter request preview' $edit
        $editor -and $editor.Current.IsEnabled -and
            ($editor.GetCurrentPattern($value).Current.Value.TrimEnd() -replace '\r\n?', [char]10) -ceq
                ($pair -replace '\r\n?', [char]10) -and
            (Find-Element 'Review text between bookmarks for secrets before sharing') -and
            !(Find-Element $windowPicker)
    }
    if ((Find-Element "Go to source pane $pane") -or (Find-Element 'Send reviewed request') -or
        [IO.File]::ReadAllText($env:W11TERM_TEST_COPY_FILE) -cne 'unchanged') {
        throw 'Range review inherited a terminal, offered an unconfigured send or changed the clipboard'
    }
} finally {
    Close-FixtureApp $app
}
