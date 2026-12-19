[CmdletBinding()]
param([Parameter(Mandatory)][string]$Gui, [Parameter(Mandatory)][string]$Cli,
      [Parameter(Mandatory)][string]$State)
$ErrorActionPreference = 'Stop'
. (Join-Path $PSScriptRoot 'support/native-ui.ps1')
Add-Type -Path (Join-Path $PSScriptRoot 'support/save-dialog.cs')
[Console]::OutputEncoding = [Text.UTF8Encoding]::new($false)
$verifyClipboard = $env:GITHUB_ACTIONS -eq 'true' -and $env:RUNNER_ENVIRONMENT -eq 'github-hosted'
if ($verifyClipboard) { . (Join-Path $PSScriptRoot 'support/clipboard.ps1') }
$env:W11TERM_DATA_DIR = Join-Path $State 'data'
$env:W11TERM_SETTINGS_PATH = Join-Path $State 'appearance.json'
$env:W11TERM_EXPORT_SMOKE_DIR = $State
$profiles = Join-Path $State 'profiles.json'
$word = '[' + [char]0xc5 + 'ngstr' + [char]0xf6 + 'm]'
$command = 'deploy ' + ('x' * 128) + ' ' + $word
$output = 'archived deploy output ' + $word + ' ' + ('y' * 90) + "`r`n`r`nsecond         line`r`n"
$multiline = "echo first`n  echo second"
$button = [System.Windows.Automation.ControlType]::Button
$edit = [System.Windows.Automation.ControlType]::Edit
$dot = ' ' + [char]0xb7 + ' '
$saveOutput = 'Save output as text' + [char]0x2026
function Click([string]$Label) {
    $invoke = Wait-Until "invoke provider for '$Label'" {
        $b = Find-Element $Label $button
        $provider = $null
        if ($b -and $b.Current.IsEnabled -and
            $b.TryGetCurrentPattern([System.Windows.Automation.InvokePattern]::Pattern, [ref]$provider)) {
            $provider
        }
    }
    $invoke.Invoke()
}
function Edit-Provider([string]$Label) {
    Wait-Until "value provider for '$Label'" {
        $field = Find-Element $Label $edit
        $provider = $null
        if ($field -and $field.TryGetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern, [ref]$provider)) { $provider }
    }
}
function Search([string]$Text) {
    (Edit-Provider 'Search command history').SetValue($Text)
}
function Visible-TerminalText {
    $doc = Find-Element ("Terminal" + $dot + "palette-ssh") ([System.Windows.Automation.ControlType]::Document)
    $provider = $null
    if ($doc -and $doc.TryGetCurrentPattern([System.Windows.Automation.TextPattern]::Pattern, [ref]$provider)) {
        $ranges = @($provider.GetVisibleRanges())
        if ($ranges.Count) { $ranges[0].GetText(-1) }
    }
}
function Find-OutputDialog {
    foreach ($handle in [FixtureDialog]::Windows($app.Id)) {
        if ([FixtureDialog]::GetWindow($handle, 4) -ne $window) { continue }
        $dialog = [System.Windows.Automation.AutomationElement]::FromHandle($handle)
        if ($dialog.Current.ClassName -eq '#32770' -and $dialog.Current.Name -eq 'Save command output as text') {
            return $handle
        }
    }
}
function Pick-Output([string]$Path, [int]$ButtonId, [string]$Suggestion, [switch]$Matches) {
    if ($Matches) {
        Invoke-NativeMenuAction 'Matching output options' ('Save matching output lines' + [char]0x2026)
    } else {
        Click $saveOutput
    }
    $dialog = Wait-Until 'save dialog for the selected command' { Find-OutputDialog }
    $null = Wait-Until 'set the output filename' { [FixtureDialog]::SetTimestampedFilename($dialog, $Path, $Suggestion) }
    $null = Wait-Until 'close the output save dialog' { [FixtureDialog]::ClickButton($dialog, $ButtonId) }
    $null = Wait-Until 'the output dialog has closed' { !(Find-OutputDialog) }
}
function Status-Box([string]$Expected) {
    Wait-Until "command status selector showing '$Expected'" {
        $box = Find-Element 'Command status' ([System.Windows.Automation.ControlType]::ComboBox)
        $provider = $null
        if ($box -and $box.TryGetCurrentPattern([System.Windows.Automation.SelectionPattern]::Pattern, [ref]$provider)) {
            $items = $provider.Current.GetSelection()
            $popup = $null
            if ($items.Count -eq 1 -and $items[0].Current.Name -ceq $Expected -and
                $box.TryGetCurrentPattern([System.Windows.Automation.ExpandCollapsePattern]::Pattern, [ref]$popup)) {
                $popup
            }
        }
    }
}
function Change-Status([string]$From, [string]$To) {
    (Status-Box $From).Expand()
    $choice = Wait-Until "status option '$To'" {
        $item = Find-Element $To ([System.Windows.Automation.ControlType]::ListItem)
        $selection = $null
        if ($item -and $item.Current.IsEnabled -and !$item.Current.IsOffscreen -and
            $item.TryGetCurrentPattern([System.Windows.Automation.SelectionItemPattern]::Pattern, [ref]$selection)) {
            $selection
        }
    }
    $choice.Select()
    $popup = Status-Box $To
    if ($popup.Current.ExpandCollapseState -eq 'Expanded') { $popup.Collapse() }
}
function Check-List([string]$Status, [string[]]$Expected) {
    $request = @('list-commands','--pane',"$remote")
    if ($Status) { $request += '--status', $Status }
    $result = Control $request
    $rows = @($result.commands)
    if ($result.pane -ne $remote -or $result.connection_generation -ne $generation -or $rows.Count -ne $Expected.Count) {
        throw "Unexpected history for '$Status': $($result | ConvertTo-Json -Depth 4 -Compress)"
    }
    for ($i = 0; $i -lt $Expected.Count; $i++) {
        if ($rows[$i].command -cne $Expected[$i]) {
            throw "Command $i with status '$Status' was '$($rows[$i].command)', expected '$($Expected[$i])'"
        }
    }
}

$app = Start-Process -FilePath $Gui -ArgumentList @('--profiles',('"' + $profiles + '"'),'--profile','palette-ssh','--cols','70') -WindowStyle Hidden -PassThru -RedirectStandardError (Join-Path $State 'gui.log')
try {
    $window = Wait-InputWindow
    $remote = ((Control @('list')).sessions | Where-Object label -eq 'palette-ssh').id
    $null = Control @('wait-for-text','--pane',"$remote",'--timeout','15','history-search-ready')
    $generation = (Control @('inspect','--pane',"$remote")).connection_generation
    $all = @('check-status','deploy retry','deploy audit',$multiline,$command)
    Check-List '' $all
    Check-List 'all' $all
    Check-List 'failed' @('deploy retry',$command)
    Check-List 'succeeded' @('check-status',$multiline)
    Check-List 'unknown' @('deploy audit')
    $archivedId = ((Control @('list-commands','--pane',"$remote")).commands |
        Where-Object command -CEQ $command).id
    $suggestion = "pane-$remote-command-$archivedId.txt"
    Run-Palette 'Command history'
    $recent = 'check-status' + $dot + 'exit 0'
    $old = $command.Substring(0,120) + $dot + 'exit 17'
    $retry = 'deploy retry' + $dot + 'exit 2'
    $unknown = 'deploy audit' + $dot + 'status unknown'
    $null = Wait-Until 'newest command selected' { Find-Element "Selected, $recent" $button }
    $saveAs = 'Save as command' + [char]0x2026
    $null = Wait-Until 'the labeled command and output tools share a single visible row' {
        $previous = $null
        $explain = 'Explain output with OpenRouter' + [char]0x2026
        foreach ($label in @('Look up command manual','Insert command',$saveAs,'Show output in pane',$saveOutput,$explain)) {
            $tool = Find-Element $label $button -Visible
            if (!$tool) { return }
            $rect = $tool.Current.BoundingRectangle
            if ($rect.Width -le 0 -or ($previous -and ($rect.Left -lt $previous.Right -or
                [Math]::Abs($rect.Top - $previous.Top) -gt 2))) { return }
            $previous = $rect
        }
        $true
    }
    $null = Wait-Until 'long command opens on page one without match controls' {
        (Find-Element 'Output page 1 of 2') -and (Find-Element 'Next output page' $button -Visible) -and
            !(Find-Element 'Previous output page' $button).Current.IsEnabled -and
            !(Find-Element 'Return to output match' $button)
    }
    Click 'Next output page'
    $null = Wait-Until 'the second page contains the final Unicode line without a search' {
        (Find-Element 'Output page 2 of 2') -and !(Find-Element 'Next output page' $button).Current.IsEnabled -and
            ((Get-NativeTextLabels) | Where-Object { $_.Contains("$word appears only in this output") })
    }
    Click 'Previous output page'
    $null = Wait-Until 'previous restores the first page' { Find-Element 'Output page 1 of 2' }
    Click 'Last output page'
    $null = Wait-Until 'last jumps to the end again' { Find-Element 'Output page 2 of 2' }
    Click 'Collect output in SSH scratchpad'
    Click 'Add to scratchpad'
    Click 'Edit scratchpad result 1'
    Click 'View original output for scratchpad result 1'
    $null = Wait-Until 'the local preview starts on its own first page' {
        (Find-Element 'Output page 1 of 2') -and (Find-Element 'Next output page' $button).Current.IsEnabled
    }
    Click 'Next output page'
    $null = Wait-Until 'the original retains its final Unicode line' {
        (Find-Element 'Output page 2 of 2') -and
            ((Get-NativeTextLabels) | Where-Object { $_.Contains("$word appears only in this output") })
    }
    Click 'First output page'
    $null = Wait-Until 'the preview can return to the first page' { Find-Element 'Output page 1 of 2' }
    Click 'Hide original output for scratchpad result 1'
    Click 'Remove scratchpad result 1'
    $null = Wait-Until 'the temporary result is gone' { !(Find-Element 'Edit scratchpad result 1' $button) }
    Click 'Go back in active view'
    $null = Wait-Until 'the history selection still has its original page' {
        (Find-Element 'Output page 2 of 2') -and (Find-Element "Selected, $recent" $button)
    }
    Change-Status 'All commands' 'Failed'
    $null = Wait-Until 'both failures visible and newest failure selected' {
        (Find-Element "Selected, $retry" $button) -and (Find-Element $old $button) -and
            !(Find-Element 'Next output page' $button) -and
            !(Find-Element $recent $button) -and !(Find-Element $unknown $button)
    }
    Click $old
    Search 'DEPLOY'
    $null = Wait-Until 'text filter kept the selected older failure' {
        (Find-Element "Selected, $old" $button) -and (Find-Element $retry $button)
    }
    Click 'Refresh history'
    $null = Wait-Until 'refresh selected the newest matching failure' { Find-Element "Selected, $retry" $button }
    $fuzzy = 'Fuzzy pane command history search'
    Click 'Show pane command history search syntax'
    $null = Wait-Until 'pane history syntax opens' { Find-Element 'Pane command history search syntax' }
    Click 'Hide pane command history search syntax'
    $null = Wait-Until 'pane history syntax closes' { !(Find-Element 'Pane command history search syntax') }
    (Wait-CheckBox $fuzzy Off).Toggle()
    Search "dply $word !retry"
    $null = Wait-Until 'an abbreviation finds the full command beyond its abbreviated label' {
        (Find-Element "Selected, $old" $button) -and (Find-Element $command) -and !(Find-Element $retry $button)
    }
    (Wait-CheckBox $fuzzy On).Toggle()
    $null = Wait-Until 'the fuzzy expression stops matching in literal mode' { Find-Element 'No matching commands' }
    Search $word.ToUpperInvariant()
    $null = Wait-Until 'older full command found beyond its row label' {
        (Find-Element "Selected, $old" $button) -and (Find-Element $command) -and !(Find-Element $retry $button)
    }
    $canceled = Join-Path $State 'canceled-output.txt'
    Pick-Output $canceled 2 $suggestion
    if ([IO.File]::Exists($canceled)) { throw 'Cancel created an output file' }
    $path = Join-Path $State 'selected-output.txt'
    Pick-Output $path 1 $suggestion
    $null = Wait-Until 'selected command output saved' { [IO.File]::Exists($path) }
    $bytes = [IO.File]::ReadAllBytes($path)
    if ([Convert]::ToBase64String($bytes) -cne [Convert]::ToBase64String([Text.Encoding]::UTF8.GetBytes($output))) {
        throw "The output file contained unexpected bytes: $([Convert]::ToBase64String($bytes))"
    }
    $savePrefix = "Saved command output from pane $remote to "
    $root = [System.Windows.Automation.AutomationElement]::FromHandle($window)
    $buttonFilter = [System.Windows.Automation.PropertyCondition]::new(
        [System.Windows.Automation.AutomationElement]::ControlTypeProperty, $button)
    $null = Wait-Until 'output export success on the history page' {
        foreach ($candidate in $root.FindAll([System.Windows.Automation.TreeScope]::Descendants, $buttonFilter)) {
            $name = $candidate.Current.Name
            if ($name.StartsWith($savePrefix) -and [FixtureDialog]::SameFile($path, $name.Substring($savePrefix.Length))) {
                return $candidate
            }
        }
    }
    if ($verifyClipboard) {
        $before = [FixtureClipboard]::GetClipboardSequenceNumber()
        Click 'Copy command'
        $null = Wait-Until 'full original command on the clipboard' { [FixtureClipboard]::ContainsNewText($before, $command) }
        $before = [FixtureClipboard]::GetClipboardSequenceNumber()
        Click 'Copy output'
        $null = Wait-Until 'independent output on the clipboard' { [FixtureClipboard]::ContainsNewText($before, $output) }
    }
    Change-Status 'Failed' 'Succeeded'
    $null = Wait-Until 'matching successful output alone cannot enable copy' {
        (Find-Element 'No matching commands') -and !(Find-Element 'Copy command' $button).Current.IsEnabled -and
            !(Find-Element 'Copy output' $button).Current.IsEnabled -and !(Find-Element $saveOutput $button).Current.IsEnabled
    }
    $includeOutput = 'Include command output'
    Search 'out:check-status'
    $null = Wait-Until 'the command line is excluded in output-only mode' {
        (Find-Element 'No matching commands') -and !(Find-Element $includeOutput).Current.IsEnabled
    }
    Search 'out:progress details'
    $null = Wait-Until 'the prefix searches capture text with output previously off' {
        (Find-Element "Selected, $recent" $button) -and (Find-Element 'Next output match' $button)
    }
    Click 'Next output match'
    $null = Wait-Until 'stepping searches the output term alone' {
        (Get-NativeTextLabels) -like 'Output match 2 of 150 *'
    }
    Search $word
    (Wait-CheckBox $includeOutput Off).Toggle()
    $null = Wait-Until 'output-only match in the selected status' {
        (Find-Element "Selected, $recent" $button) -and !(Find-Element $old $button)
    }
    $textFilter = [System.Windows.Automation.PropertyCondition]::new(
        [System.Windows.Automation.AutomationElement]::ControlTypeProperty,
        [System.Windows.Automation.ControlType]::Text)
    $null = Wait-Until 'output preview jumps beyond its initial limit to the matching line' {
        foreach ($candidate in $root.FindAll([System.Windows.Automation.TreeScope]::Descendants, $textFilter)) {
            if ($candidate.Current.Name.Contains("$word appears only in this output")) { return $candidate }
        }
    }
    Search 'progress details'
    $null = Wait-Until 'the output match controls follow a new literal search' {
        (Get-NativeTextLabels) -like 'Output match *progress details*'
    }
    Click 'Next output match'
    $null = Wait-Until 'per-pane history counts repeated output matches' {
        (Get-NativeTextLabels) -like 'Output match 2 of 150 *'
    }
    $copyLine = 'Copy matching output line'
    $null = Wait-Until 'copy a matching line is available beside the arrows' {
        $copy = Find-Element $copyLine $button -Visible
        $next = Find-Element 'Next output match' $button -Visible
        $copy -and $copy.Current.IsEnabled -and $next -and
            $copy.Current.BoundingRectangle.Left -gt $next.Current.BoundingRectangle.Right -and
            [math]::Abs($copy.Current.BoundingRectangle.Top - $next.Current.BoundingRectangle.Top) -lt 3
    }
    if ($verifyClipboard) {
        $before = [FixtureClipboard]::GetClipboardSequenceNumber()
        Click $copyLine
        $null = Wait-Until 'the clipboard holds one complete matching line without a line ending' {
            [FixtureClipboard]::ContainsNewText($before, 'progress details for finding the final line beyond the preview')
        }
    }
    $recentId = ((Control @('list-commands','--pane',"$remote")).commands |
        Where-Object command -CEQ 'check-status').id
    $matchPath = Join-Path $State 'matching-output.txt'
    Pick-Output $matchPath 1 "pane-$remote-command-$recentId-matches.txt" -Matches
    $expectedLines = (@('progress details for finding the final line beyond the preview') * 150) -join [Environment]::NewLine
    $null = Wait-Until 'the saved output includes all 150 matching lines and no unrelated lines' {
        [IO.File]::Exists($matchPath) -and [IO.File]::ReadAllText($matchPath) -ceq $expectedLines
    }
    $null = Wait-Until 'export preserves the preview occurrence' {
        (Get-NativeTextLabels) -like 'Output match 2 of 150 *'
    }
    Click 'Previous output match'
    $null = Wait-Until 'per-pane history steps back to the first match' {
        (Get-NativeTextLabels) -like 'Output match 1 of 150 *'
    }
    $lineText = 'progress details for finding the final line beyond the preview'
    Invoke-NativeMenuAction 'Matching output options' 'Show matching output lines'
    $null = Wait-Until 'matching records open on the selected page and omit later pages' {
        (Find-Element ("Line 1" + $dot + $lineText) $button -Visible) -and
            !(Find-Element ("Line 33" + $dot + $lineText) $button) -and
            !(Find-Element 'Previous matching lines' $button).Current.IsEnabled
    }
    Click 'Last matching lines'
    $targetLine = 'Line 129' + $dot + $lineText
    $null = Wait-Until 'the last page starts at record 129' {
        (Find-Element $targetLine $button -Visible) -and !(Find-Element 'Next matching lines' $button).Current.IsEnabled
    }
    Click ('Explain this page of matches with OpenRouter' + [char]0x2026)
    $null = Wait-Until 'draft has only the displayed matches without the command or the unmatched final line' {
        $field = Find-Element 'OpenRouter request preview' $edit
        if ($field -and $field.Current.IsEnabled) {
            $text = $field.GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern).Current.Value
            $text.Contains('exit 0') -and $text.Contains("129: $lineText") -and $text.Contains("150: $lineText") -and
                $text -notmatch '128:|check-status|appears only in this output|palette-ssh' -and
                (Find-Element 'Include command line' $button) -and !(Find-Element 'Send reviewed request' $button)
        }
    }
    Click 'Back to command history'
    $null = Wait-Until 'return restores the last page of matches' {
        (Find-Element $targetLine $button -Visible) -and !(Find-Element 'Next matching lines' $button).Current.IsEnabled
    }
    Click $targetLine
    $null = Wait-Until 'choosing the line moves directly to match 129' {
        ((Get-NativeTextLabels) -like 'Output match 129 of 150 *') -and !(Find-Element 'Back to output' $button)
    }
    Invoke-NativeMenuAction 'Matching output options' 'Show matching output lines'
    $null = Wait-Until 'reopening finds the page containing the selected line' { Find-Element $targetLine $button -Visible }
    Click 'First matching lines'
    $null = Wait-Until 'browse back to the first page' { Find-Element ("Line 1" + $dot + $lineText) $button -Visible }
    Click 'Back to output'
    $null = Wait-Until 'leaving the list without choosing another line preserves match 129' {
        ((Get-NativeTextLabels) -like 'Output match 129 of 150 *') -and !(Find-Element 'Back to output' $button)
    }
    Search $word
    $null = Wait-Until 'changing the query clears the old count' {
        (Get-NativeTextLabels) -like ('Output match' + $dot + '*appears only in this output*')
    }
    if ($verifyClipboard) {
        $before = [FixtureClipboard]::GetClipboardSequenceNumber()
        Click $copyLine
        $null = Wait-Until 'the clipboard follows the new Unicode match beyond the preview limit' {
            [FixtureClipboard]::ContainsNewText($before, "$word appears only in this output")
        }
    }
    (Wait-CheckBox $fuzzy Off).Toggle()
    $null = Wait-Until 'fuzzy search suspends output-only matches' {
        $outputOption = Find-Element $includeOutput ([System.Windows.Automation.ControlType]::CheckBox)
        (Find-Element 'No matching commands') -and $outputOption -and !$outputOption.Current.IsEnabled -and
            !(Find-Element 'Next output match' $button) -and !(Find-Element $copyLine $button)
    }
    Search 'ckst ^check-status$ !retry'
    $null = Wait-Until 'fuzzy command search keeps the successful status filter' {
        (Find-Element "Selected, $recent" $button) -and !(Find-Element $old $button)
    }
    Search $word
    $null = Wait-Until 'the output term has no successful command match' { Find-Element 'No matching commands' }
    (Wait-CheckBox $fuzzy On).Toggle()
    $null = Wait-Until 'returning to literal mode restores the output-only match' { Find-Element "Selected, $recent" $button }
    (Wait-CheckBox $includeOutput On).Toggle()
    $null = Wait-Until 'turning off output search restores the command-only filter' { Find-Element 'No matching commands' }
    Search ''
    $null = Wait-Until 'the successful command is selected' {
        (Find-Element "Selected, $recent" $button) -and !(Find-Element $unknown $button) -and
            !(Find-Element $old $button) -and !(Find-Element $retry $button)
    }
    Change-Status 'Succeeded' 'Status unknown'
    $null = Wait-Until 'only the command with no exit code is offered' {
        (Find-Element "Selected, $unknown" $button) -and !(Find-Element $recent $button) -and
            !(Find-Element $old $button) -and !(Find-Element $retry $button)
    }
    Change-Status 'Status unknown' 'All commands'
    $null = Wait-Until 'all results restored with the same command selected' {
        (Find-Element "Selected, $unknown" $button) -and (Find-Element $recent $button) -and
            (Find-Element $old $button) -and (Find-Element $retry $button)
    }
    Click $saveAs
    (Edit-Provider 'Saved command name').SetValue('Audit deployment')
    Click 'Cancel saving command'
    $null = Wait-Until 'history save editor closes' { !(Find-Element 'Saved command name' $edit) }
    Click $saveAs
    $value = Edit-Provider 'Saved command name'
    if ($value.Current.Value) { throw 'Canceled name carried into a new save' }
    $value.SetValue('Audit deployment')
    Click 'Save to commands'
    $null = Wait-Until 'history reports the saved command' { Find-Element 'Saved command' }

    Click 'Return to pane'
    Wait-Focus $remote
    Run-Palette ('Insert command' + $dot + 'Audit deployment')
    Run-Palette 'Command history'
    Search 'deploy retry'
    Click 'Insert command'
    Wait-Focus $remote
    Run-Palette 'Command history'
    Search 'echo first'
    $multilineRow = 'Selected, ' + ($multiline -replace '\s', ' ') + $dot + 'exit 0'
    if ((Control @('inspect','--pane',"$remote")).bracketed_paste) {
        throw 'Expected ordinary paste for the first history check'
    }
    $null = Wait-Until 'unbracketed multiline insertion is disabled' {
        $candidate = Find-Element 'Insert command' $button
        (Find-Element $multilineRow $button) -and $candidate -and !$candidate.Current.IsEnabled
    }
    $mode = [Convert]::ToBase64String([Text.Encoding]::ASCII.GetBytes(([char]27 + "[?2004hhistory-paste-ready`r`n")))
    $null = Control @('send-text','--pane',"$remote",'--no-paste','--base64',$mode)
    $null = Control @('wait-for-text','--pane',"$remote",'--timeout','15','history-paste-ready')
    Click 'Refresh history'
    if (-not (Control @('inspect','--pane',"$remote")).bracketed_paste) {
        throw 'Expected bracketed paste for the second history check'
    }
    $null = Wait-Until 'bracketed multiline insertion is disabled' {
        $candidate = Find-Element 'Insert command' $button
        (Find-Element $multilineRow $button) -and $candidate -and !$candidate.Current.IsEnabled
    }
    if ($verifyClipboard) {
        $before = [FixtureClipboard]::GetClipboardSequenceNumber()
        Click 'Copy command'
        $null = Wait-Until 'multiline history command can still be copied' {
            [FixtureClipboard]::ContainsNewText($before, $multiline)
        }
    }
    Search 'deploy retry'
    $null = Wait-Until 'single-line command selected in bracketed mode' {
        Find-Element "Selected, $retry" $button
    }
    Click 'Insert command'
    Wait-Focus $remote
    foreach ($char in 'history-resumed'.ToCharArray()) { Post-Key 0x102 ([uint32]$char) }
    try {
        $null = Control @('wait-for-text','--pane',"$remote",'--timeout','15','history-resumed')
    } catch {
        throw "$_ Screen: $((Control @('get-text','--pane',"$remote")).text)"
    }
    $beforeJump = Wait-Until 'live viewport with the oldest command offscreen' { Visible-TerminalText }
    if ($beforeJump.Contains('archived deploy output')) { throw 'The old command must begin above the viewport' }
    $null = Control @('resize','--pane',"$remote",'--cols','84','--rows','28')
    Run-Palette 'Command history'
    Search $word
    Click 'Show output in pane'
    Wait-Focus $remote
    $null = Wait-Until 'the selected output starts the viewport after reflow' {
        (Visible-TerminalText) -like 'archived deploy output*'
    }
    Run-Palette 'Clear scrollback'
    Run-Palette 'Command history'
    Search $word
    Click 'Show output in pane'
    $missing = 'This command' + [char]0x2019 + 's output location is no longer available.'
    $null = Wait-Until 'cleared output reports its missing location in history' { Find-Element $missing }
} catch {
    throw "$($_.Exception.Message)`n$($_.ScriptStackTrace)"
} finally {
    Close-FixtureApp $app
}
