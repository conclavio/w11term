param([Parameter(Mandatory)][string]$Gui, [Parameter(Mandatory)][string]$Cli,
      [Parameter(Mandatory)][string]$State)
[Console]::OutputEncoding = [Text.UTF8Encoding]::new($false)
. (Join-Path $PSScriptRoot 'support/mixed-tab-layout.ps1')
$env:W11TERM_TEST_COPY_FILE = Join-Path $State 'copied-matches.txt'

foreach ($platform in 'linux','windows') {
    $pages = Join-Path $env:W11TERM_DATA_DIR "command-reference/pages/$platform"
    $null = [IO.Directory]::CreateDirectory($pages)
    $label = if ($platform -ceq 'linux') { 'Linux' } else { 'Windows' }
    [IO.File]::WriteAllText((Join-Path $pages 'git-log.md'), "# $label log history manual`n`n> Review Git history.`n")
}

$edit = [System.Windows.Automation.ControlType]::Edit
$combo = [System.Windows.Automation.ControlType]::ComboBox
$value = [System.Windows.Automation.ValuePattern]::Pattern
$selection = [System.Windows.Automation.SelectionPattern]::Pattern
$dot = ' ' + [char]0xb7 + ' '
$find = 'Find command history' + [char]0x2026
$manual = 'Look up command manual'
$query = 'audit-token'
$olderOutput = 'earlier output audit-token v' + [char]0x34f + 'isible literal=\u{34f}'
$olderExcerpt = 'earlier output audit-token v\u{34f}isible literal=\\u{34f}'

function Click([string]$Name) {
    Invoke-Button (Wait-Until "enabled '$Name'" {
        $control = Find-Element $Name $button -Visible
        if ($control -and $control.Current.IsEnabled) { $control }
    })
}

function Picker-Search { Find-Element 'Search commands across panes' $edit }

$app = Start-Process -FilePath $Gui -ArgumentList @('--profiles', ('"' + $profiles + '"'), '--profile','palette-ssh') -WindowStyle Hidden -PassThru -RedirectStandardError (Join-Path $State 'gui.log')
try {
    $window = Wait-InputWindow
    $remote = (Sessions | Where-Object label -ceq 'palette-ssh').id
    Wait-Text $remote 'window-history-reference-ready'
    $ssh = ([IO.File]::ReadAllText($profiles) | ConvertFrom-Json).profiles.'palette-ssh'
    $source = "Pane $remote${dot}$($ssh.user)@$($ssh.host):$($ssh.port)${dot}palette-ssh"
    $newer = "${source}${dot}exit 2${dot}latest output audit-token${dot}git status --short"
    $older = "${source}${dot}exit 5${dot}${olderExcerpt}${dot}git log -5"
    $success = "${source}${dot}exit 0${dot}successful output audit-token${dot}git diff"
    Press-Key 0x76
    $palette = Wait-Until 'command palette from the SSH source' { Find-Element 'Search commands' $edit }
    $palette.GetCurrentPattern($value).SetValue($find)
    Click $find
    $field = Wait-PickerEditor 'Search commands across panes' 'SSH command history'
    $field.GetCurrentPattern($value).SetValue('addr:here cwd:here git')
    $null = Wait-Until 'only commands started in the current folder match' {
        (Find-Element "${source}${dot}exit 5${dot}git log -5" $button -Visible) -and
            !(Find-Element "${source}${dot}exit 2${dot}git status --short" $button) -and
            !(Find-Element "${source}${dot}exit 0${dot}git diff" $button)
    }
    (Picker-Search).GetCurrentPattern($value).SetValue('out:git')
    $null = Wait-Until 'git occurs only in commands, not in their output' {
        $copyAction = Find-Element 'Copy selected command' $button -Visible
        $copyOptions = Find-Element 'Command output options' $button -Visible
        $copyAction -and !$copyAction.Current.IsEnabled -and
        $copyOptions -and !$copyOptions.Current.IsEnabled -and
        (Find-Element 'No matching commands in this window') -and
            !(Find-Element 'Include retained command output').Current.IsEnabled
    }
    (Picker-Search).GetCurrentPattern($value).SetValue('ssh:here exit:0 out:trace-key')
    $null = Wait-Until 'output navigation is available for the selected SSH capture' {
        Find-Element 'Next output match' $button -Visible
    }
    $later = "${source}${dot}exit 0${dot}2 of 2${dot}" + [char]0x2026 + ('x' * 22) + " TRACE-KEY second${dot}test-log"
    (Picker-Search).SetFocus()
    Press-Key 0x72
    $null = Wait-Until 'F3 shows the second output excerpt and the occurrence count' {
        Find-Element $later $button -Visible
    }
    Click 'Next output match'
    $null = Wait-Until 'next wraps to the first match' {
        !(Find-Element $later $button) -and (Find-Element 'Previous output match' $button).Current.IsEnabled
    }
    Click 'Previous output match'
    $null = Wait-Until 'previous wraps to the last match' { Find-Element $later $button }
    Invoke-NativeMenuAction 'Command output options' 'Copy matching output line'
    $null = Wait-Until 'the picker copies the current occurrence beyond the long middle line' {
        (Read-ClipboardFixture) -ceq 'TRACE-KEY second' -and (Find-Element 'Copied matching line') -and
            (Find-Element $later $button -Visible)
    }
    Invoke-NativeMenuAction 'Command output options' 'Copy command and output as Markdown'
    $fullReport = @('**Command**','','```text','test-log','```','','**Output** (exit 0)','','```text','trace-key first',('x' * 9000),'TRACE-KEY second','```','') -join [char]10
    $null = Wait-Until 'Markdown uses the whole capture and preserves the selected output match' {
        ([string](Read-ClipboardFixture)).Replace([string][char]13,'') -ceq $fullReport -and
            (Find-Element 'Copied Markdown') -and (Find-Element $later $button -Visible)
    }
    Invoke-NativeMenuAction 'Command output options' 'Copy command output'
    $null = Wait-Until 'the complete output includes the original line breaks and unpreviewed bytes' {
        (Read-ClipboardFixture) -ceq ('trace-key first' + "`r`n" + ('x' * 9000) + "`r`nTRACE-KEY second`r`n") -and
            (Find-Element 'Copied output') -and (Find-Element $later $button -Visible)
    }
    (Picker-Search).SetFocus()
    Press-Key 13
    $null = Wait-Until 'Enter previews the later occurrence beyond the first 8 KiB' {
        $labels = Get-NativeTextLabels
        !(Picker-Search) -and ($labels -like 'Output match 2 of 2 *') -and
            ($labels | Where-Object { $_.Contains('TRACE-KEY second') -and !$_.StartsWith('Output match') -and !$_.Contains('trace-key first') })
    }
    Click 'First output page'
    $null = Wait-Until 'paging to the start leaves the later match selected' {
        $labels = Get-NativeTextLabels
        ($labels -like 'Output page 1 of *') -and ($labels -like 'Output match 2 of 2 *') -and
            ($labels | Where-Object { $_.StartsWith('trace-key first') }) -and
            (Find-Element 'Return to output match' $button).Current.IsEnabled
    }
    Click 'Return to output match'
    $null = Wait-Until 'return to the selected match without advancing' {
        $labels = Get-NativeTextLabels
        ($labels -like 'Output match 2 of 2 *') -and
            ($labels | Where-Object { $_.Contains('TRACE-KEY second') -and !$_.StartsWith('Output match') }) -and
            !(Find-Element 'Return to output match' $button).Current.IsEnabled
    }
    Invoke-NativeMenuAction 'Matching output options' 'Copy all matching output lines'
    $null = Wait-Until 'copy both scoped matches across the 9000-character gap' {
        (Read-ClipboardFixture) -ceq ('trace-key first' + [Environment]::NewLine + 'TRACE-KEY second') -and
            ((Get-NativeTextLabels) -like 'Output match 2 of 2 *')
    }
    Invoke-NativeMenuAction 'Matching output options' 'Show matching output lines'
    $null = Wait-Until 'matching lines are open over the scoped command preview' {
        Find-Element ('Line 3' + $dot + 'TRACE-KEY second') $button
    }
    Click 'Go back in active view'
    $null = Wait-Until 'window Back preserves the second occurrence before returning to search' {
        !(Find-Element 'Back to output' $button) -and !(Picker-Search) -and
            ((Get-NativeTextLabels) -like 'Output match 2 of 2 *')
    }
    Invoke-NativeMenuAction 'Matching output options' 'Show matching output lines'
    Click ('Line 1' + $dot + 'trace-key first')
    $null = Wait-Until 'select the earlier match in the scoped search' {
        (Get-NativeTextLabels) -like 'Output match 1 of 2 *'
    }
    Invoke-NativeMenuAction 'Matching output options' 'Show matching output lines'
    Click ('Line 3' + $dot + 'TRACE-KEY second')
    $null = Wait-Until 'the line number skips the long nonmatching line' {
        (Get-NativeTextLabels) -like 'Output match 2 of 2 *'
    }
    Press-Key 0x72
    $null = Wait-Until 'F3 inside the preview wraps to the start of the capture' {
        $labels = Get-NativeTextLabels
        ($labels -like 'Output match 1 of 2 *') -and
            ($labels | Where-Object { $_.StartsWith('trace-key first') -and !$_.Contains('TRACE-KEY second') })
    }
    (Wait-CheckBox 'Include command output' ([System.Windows.Automation.ToggleState]::Off)).Toggle()
    (Find-Element 'Search command history' $edit).GetCurrentPattern($value).SetValue('key ')
    $null = Wait-Until 'a different local query starts with its own match' {
        (Get-NativeTextLabels) -like ("Output match" + $dot + "trace-key first*")
    }
    Click 'Next output match'
    $null = Wait-Until 'the local query can move independently to its second occurrence' {
        (Get-NativeTextLabels) -like 'Output match 2 of 2 *TRACE-KEY second*'
    }
    Click 'Back to search results'
    $field = Wait-PickerEditor 'Search commands across panes' 'restore the selected output occurrence'
    $null = Wait-Until 'return keeps the specific match and scoped search' {
        $field.GetCurrentPattern($value).Current.Value -ceq 'ssh:here exit:0 out:trace-key' -and
            !(Find-Element $later $button) -and (Find-Element 'Previous output match' $button).Current.IsEnabled
    }
    Click 'Previous output match'
    $null = Wait-Until 'the restored first match wraps back to the second' { Find-Element $later $button }
    (Picker-Search).GetCurrentPattern($value).SetValue("ssh:here $query")
    (Wait-CheckBox 'Include retained command output' ([System.Windows.Automation.ToggleState]::Off)).Toggle()
    $null = Wait-Until 'the same login includes captures in other folders' {
        (Find-Element $older $button) -and (Find-Element $newer $button) -and (Find-Element $success $button)
    }
    $scoped = "ssh:here cwd:here $query"
    (Picker-Search).GetCurrentPattern($value).SetValue($scoped)
    $null = Wait-Until 'combined scopes filter the retained output worker' {
        (Find-Element $older $button -Visible) -and !(Find-Element $newer $button) -and !(Find-Element $success $button)
    }
    (Picker-Search).SetFocus()
    Press-Key 13
    $null = Wait-Until 'open the scoped command' { Find-Element "Selected, git log -5${dot}exit 5" $button }
    Click 'Back to search results'
    $field = Wait-PickerEditor 'Search commands across panes' 'restored folder search'
    $null = Wait-Until 'the scoped query and selection survive preview' {
        $field.GetCurrentPattern($value).Current.Value -ceq $scoped -and
            (Find-Element $older $button) -and !(Find-Element $newer $button)
    }
    Press-Key 0x75
    $null = Wait-CheckBox 'Fuzzy command history search' ([System.Windows.Automation.ToggleState]::On)
    $field.GetCurrentPattern($value).SetValue('cwd:here ssh:here ^git')
    $null = Wait-Until 'fuzzy search also checks the recorded folder before matching' {
        (Find-Element "${source}${dot}exit 5${dot}git log -5" $button -Visible) -and
            !(Find-Element "${source}${dot}exit 2${dot}git status --short" $button) -and
            !(Find-Element "${source}${dot}exit 0${dot}git diff" $button)
    }
    Press-Key 27
    $null = Wait-Until 'close scoped history' { !(Picker-Search) }
    Wait-Focus $remote
    # An unfinished command permits local composition, but never insertion.
    $compose = 'Compose from history'
    $editor = 'Command draft'
    $beforeDraft = Read-ClipboardFixture
    $running = (Control @('inspect','--pane',"$remote")).running_command
    if ($running.command -cne 'build-demo') { throw 'Expected an active SSH command' }
    Run-Palette $find
    $field = Wait-PickerEditor 'Search commands across panes' 'compose from retained history'
    $field.GetCurrentPattern($value).SetValue('exit:5')
    $null = Wait-Until 'the earlier command is selected' {
        Find-Element "${source}${dot}exit 5${dot}git log -5" $button -Visible
    }
    Click $compose
    $field = Wait-PickerEditor $editor 'draft the earlier command in the busy SSH pane'
    $null = Wait-Until 'command text is editable while prompt insertion is blocked' {
        $insertDraft = Find-Element 'Insert draft into prompt' $button
        $field.GetCurrentPattern($value).Current.Value -ceq 'git log -5' -and
            $insertDraft -and !$insertDraft.Current.IsEnabled
    }
    $field.GetCurrentPattern($value).SetValue('git log -8')
    Press-Key 27
    $null = Wait-Until 'hide the edited command' { !(Find-Element $editor $edit) }
    Wait-Focus $remote
    Run-Palette $find
    $field = Wait-PickerEditor 'Search commands across panes' 'try a different command'
    $field.GetCurrentPattern($value).SetValue('exit:2')
    $null = Wait-Until 'another command cannot replace an existing draft' {
        $action = Find-Element $compose $button
        (Find-Element "${source}${dot}exit 2${dot}git status --short" $button -Visible) -and
            (!$action -or !$action.Current.IsEnabled)
    }
    Press-Key 27
    $null = Wait-Until 'close history without changing the draft' { !(Picker-Search) }
    Run-Palette ('Compose command' + [char]0x2026)
    $field = Wait-PickerEditor $editor 'resume the retained draft'
    if ($field.GetCurrentPattern($value).Current.Value -cne 'git log -8' -or
        (Read-ClipboardFixture) -cne $beforeDraft -or
        (Control @('inspect','--pane',"$remote")).running_command.start_token -ne $running.start_token) {
        throw 'History composition lost the edit, changed the clipboard or interrupted the running command'
    }
    $field.GetCurrentPattern($value).SetValue('')
    Press-Key 27
    $null = Wait-Until 'leave the draft empty' { !(Find-Element $editor $edit) }
    Wait-Focus $remote
    $local = (Control @('open','--profile','Palette PowerShell','--activate')).pane
    Wait-Focus $local
    Wait-Text $local 'PS '

    Press-Key 0x76
    $palette = Wait-Until 'command palette search field' { Find-Element 'Search commands' $edit }
    $palette.GetCurrentPattern($value).SetValue($find)
    Click $find
    $field = Wait-Until 'window command history search' { Picker-Search }
    $field.GetCurrentPattern($value).SetValue('ssh:here')
    $null = Wait-Until 'PowerShell cannot fall back to unrelated SSH commands' {
        Find-Element 'No matching commands on the current SSH connection'
    }
    $field.GetCurrentPattern($value).SetValue('addr:here')
    $null = Wait-Until 'local shells cannot search unrelated SSH addresses' {
        Find-Element 'No matching commands at this SSH address'
    }
    $field.GetCurrentPattern($value).SetValue('missing-retained-command')
    $null = Wait-Until 'no selection offers a manual with no matching history' {
        $lookup = Find-Element $manual $button
        (Find-Element 'No matching commands in this window') -and $lookup -and !$lookup.Current.IsEnabled
    }

    # Both status commands started in /srv/Build Logs/other. SSH has since
    # moved to its parent, and the picker was opened from PowerShell.
    $folder = 'Filter to command folder'
    $clearFolder = 'Clear command folder filter'
    $emptyFolder = 'No matching commands in the selected folder'
    $short = "${source}${dot}exit 2${dot}git status --short"
    $branch = "${source}${dot}exit 0${dot}git status --branch"
    $log = "${source}${dot}exit 5${dot}git log -5"
    $show = "${source}${dot}exit 0${dot}git show"
    $field = Wait-PickerEditor 'Search commands across panes' 'filter by a captured SSH directory'
    $field.GetCurrentPattern($value).SetValue('git status')
    $null = Wait-Until 'two commands in the former folder, newest first' {
        $first = Find-Element $short $button -Visible
        $second = Find-Element $branch $button -Visible
        $first -and $second -and $first.Current.BoundingRectangle.Top -lt $second.Current.BoundingRectangle.Top -and
            (Find-Element $folder $button)
    }
    Press-Key 0x28 # Down to the older result
    Press-Key 0x79 # F10 must not close the tab.
    $null = Wait-Until 'pinning the folder preserves the query and both commands' {
        (Find-Element $clearFolder $button) -and (Find-Element $short $button) -and (Find-Element $branch $button) -and
            (Picker-Search).GetCurrentPattern($value).Current.Value -ceq 'git status'
    }
    Press-Key 13
    $null = Wait-Until 'the older command stays selected through filtering' {
        (Find-Element "Selected, git status --branch${dot}exit 0" $button) -and
            (Find-Element "Working directory${dot}/srv/Build Logs/other")
    }
    Click 'Back to search results'
    $field = Wait-PickerEditor 'Search commands across panes' 'restored command folder filter'
    Wait-Focus $local
    $null = Wait-Until 'Back restores both the folder and the query' {
        (Find-Element $clearFolder $button) -and (Find-Element $branch $button) -and
            $field.GetCurrentPattern($value).Current.Value -ceq 'git status'
    }
    $field.GetCurrentPattern($value).SetValue('git show')
    $null = Wait-Until 'the same folder from a foreign OSC 7 authority is excluded' {
        (Find-Element $emptyFolder) -and !(Find-Element $show $button)
    }
    (Picker-Search).GetCurrentPattern($value).SetValue('git')
    $null = Wait-Until 'a broader query still searches only the two status commands' {
        (Find-Element $short $button) -and (Find-Element $branch $button) -and
            !(Find-Element $log $button) -and !(Find-Element $show $button)
    }
    (Picker-Search).GetCurrentPattern($value).SetValue('git log')
    $null = Wait-Until 'the parent folder is excluded but clearing is still available' {
        (Find-Element $emptyFolder) -and (Find-Element $clearFolder $button).Current.IsEnabled
    }
    Click $clearFolder
    $null = Wait-Until 'clearing with no selection keeps the text and reveals the parent result' {
        (Find-Element $log $button -Visible) -and (Picker-Search).GetCurrentPattern($value).Current.Value -ceq 'git log'
    }
    Click $folder
    $null = Wait-Until 'the toolbar applies the folder filter' { Find-Element $clearFolder $button }
    (Picker-Search).SetFocus()
    $null = Wait-PickerEditor 'Search commands across panes' 'toggle the folder filter off'
    Press-Key 0x79
    $null = Wait-Until 'F10 clears the toolbar filter' {
        (Find-Element $folder $button) -and !(Find-Element $clearFolder $button) -and (Find-Element $log $button)
    }

    (Wait-CheckBox 'Include retained command output' ([System.Windows.Automation.ToggleState]::Off)).Toggle()
    Select-NativeComboItem 'Window command status' 'Failed'
    (Picker-Search).GetCurrentPattern($value).SetValue($query)
    $null = Wait-Until 'both output matches show the pane and endpoint before the escaped excerpt' {
        $first = Find-Element $newer $button -Visible
        $second = Find-Element $older $button -Visible
        $first -and $second -and $first.Current.BoundingRectangle.Top -lt $second.Current.BoundingRectangle.Top -and
            !(Find-Element $success $button)
    }
    (Picker-Search).SetFocus()
    Wait-PickerEditor 'Search commands across panes' 'focus filtered history'
    Press-Key 0x28
    Click $manual

    $selected = "Selected, git log -5${dot}exit 5"
    $null = Wait-Until 'the highlighted SSH result opens with its Linux manual and captured output' {
        !(Picker-Search) -and (Find-Element "Command history${dot}Pane $remote") -and
            (Find-Element $selected $button) -and (Find-Element 'Linux log history manual') -and
            (Get-NativeTextLabels | Where-Object { $_.TrimEnd([char[]]"`r`n") -ceq $olderOutput })
    }
    $history = Control @('list-commands','--pane',"$remote")
    $olderCapture = $history.commands | Where-Object command -ceq 'git log -5'
    $original = Control @('get-command','--pane',"$remote",'--id',"$($olderCapture.id)",
        '--connection-generation',"$($history.connection_generation)")
    if ($original.exit_code -ne 5 -or $original.output -cne ($olderOutput + "`r`n")) {
        throw 'The original history capture lost the invisible character or changed its literal backslash'
    }
    if (Find-Element 'Windows log history manual') { throw 'The lookup used the PowerShell origin platform' }
    Click 'Close command reference'
    Click 'Back to search results'
    Wait-Focus $local
    $null = Wait-Until 'the same search keeps its query, filters, and both results' {
        $field = Picker-Search
        $status = Find-Element 'Window command status' $combo
        if ($field -and $status) {
            $choice = $status.GetCurrentPattern($selection).Current.GetSelection()
            $field.GetCurrentPattern($value).Current.Value -ceq $query -and $choice[0].Current.Name -ceq 'Failed' -and
                (Find-Element $newer $button -Visible) -and (Find-Element $older $button -Visible) -and
                !(Find-Element $success $button)
        }
    }
    $null = Wait-CheckBox 'Include retained command output' ([System.Windows.Automation.ToggleState]::On)
    Wait-PickerEditor 'Search commands across panes' 'focus restored history'
    # The selected result is the second of two failed commands. Cancel an edit,
    # then let the existing Enter check prove the same result is still selected.
    $editorName = 'Edit recalled command'
    Press-Key 0x71 # F2
    Press-Key 0x72 # An F3 already in the queue must not start a new output lookup.
    $draft = Wait-PickerEditor $editorName 'edit the highlighted SSH command'
    if ($draft.GetCurrentPattern($value).Current.Value -cne 'git log -5') {
        throw 'F2 did not prefill the highlighted command'
    }
    $draft.GetCurrentPattern($value).SetValue('git log -9')
    Press-Key 27
    $field = Wait-PickerEditor 'Search commands across panes' 'cancel the command edit'
    $null = Wait-Until 'Escape restores the failed filter, query and original output results' {
        $status = Find-Element 'Window command status' $combo
        !(Find-Element $editorName $edit) -and $status -and
            $status.GetCurrentPattern($selection).Current.GetSelection()[0].Current.Name -ceq 'Failed' -and
            $field.GetCurrentPattern($value).Current.Value -ceq $query -and
            (Find-Element $older $button -Visible) -and (Find-Element $newer $button -Visible) -and
            !(Find-Element $success $button)
    }
    Press-Key 0x0d
    $null = Wait-Until 'Enter opens the same restored capture with no further selection' {
        !(Picker-Search) -and (Find-Element $selected $button)
    }

    Click 'Back to search results'
    $field = Wait-PickerEditor 'Search commands across panes' 'restored history before enabling fuzzy search'
    Press-Key 0x75 # F6 toggles fuzzy history search.
    $null = Wait-CheckBox 'Fuzzy command history search' ([System.Windows.Automation.ToggleState]::On)
    $fuzzyQuery = "^git glg 'log' !status ^palette-ssh"
    $field.GetCurrentPattern($value).SetValue($fuzzyQuery)
    $fuzzyResult = "${source}${dot}exit 5${dot}git log -5"
    $null = Wait-Until 'fuzzy history uses command and pane fields while output is disabled' {
        $output = Find-Element 'Include retained command output'
        (Find-Element $fuzzyResult $button -Visible) -and $output -and !$output.Current.IsEnabled
    }
    Press-Key 0x70
    $null = Wait-Until 'F1 shows history search syntax without changing the result' {
        (Find-Element 'Command history search syntax') -and (Find-Element $fuzzyResult $button)
    }
    Press-Key 0x70
    $null = Wait-Until 'F1 dismisses history search syntax' { !(Find-Element 'Command history search syntax') }
    Press-Key 13
    $null = Wait-Until 'the fuzzy result opens the selected capture' {
        !(Picker-Search) -and (Find-Element $selected $button)
    }
    Click 'Back to search results'
    $field = Wait-PickerEditor 'Search commands across panes' 'return to the fuzzy search'
    $null = Wait-CheckBox 'Fuzzy command history search' ([System.Windows.Automation.ToggleState]::On)
    if ($field.GetCurrentPattern($value).Current.Value -cne $fuzzyQuery) {
        throw 'Returning to fuzzy search changed the query'
    }
    Press-Key 0x75
    $null = Wait-CheckBox 'Fuzzy command history search' ([System.Windows.Automation.ToggleState]::Off)
    $null = Wait-Until 'literal search restores the retained-output setting' {
        $output = Find-Element 'Include retained command output'
        $output -and $output.Current.IsEnabled -and
            $output.GetCurrentPattern([System.Windows.Automation.TogglePattern]::Pattern).Current.ToggleState -eq 'On'
    }

    Press-Key 27
    $null = Wait-Until 'close history before recalling a command into PowerShell' { !(Picker-Search) }
    Wait-Focus $local

    $insert = 'Insert command into current pane'
    Run-Palette 'Enable read-only pane input'
    $null = Wait-Until 'PowerShell is read-only' { (Sessions | Where-Object id -eq $local).read_only }
    Run-Palette $find
    $field = Wait-PickerEditor 'Search commands across panes' 'history from a read-only pane'
    $field.GetCurrentPattern($value).SetValue('git log -5')
    $null = Wait-Until 'a writable SSH source cannot enable insertion into a read-only pane' {
        $action = Find-Element $insert $button -Visible
        (Find-Element $fuzzyResult $button -Visible) -and $action -and !$action.Current.IsEnabled
    }
    Press-Key 0x71 # F2 cannot start editing for a read-only destination.
    Press-Key 0x70 # F1 must still reach the search results after F2.
    $null = Wait-Until 'read-only recall stays in search without an editor' {
        (Find-Element 'Command history search syntax') -and (Find-Element $fuzzyResult $button) -and
            !(Find-Element $editorName $edit)
    }
    Press-Key 0x70
    $null = Wait-Until 'dismiss syntax after read-only recall' { !(Find-Element 'Command history search syntax') }
    Press-Key 27
    $null = Wait-Until 'close history in the read-only pane' { !(Picker-Search) }
    Run-Palette 'Disable read-only pane input'
    $null = Wait-Until 'PowerShell accepts input again' { !(Sessions | Where-Object id -eq $local).read_only }

    Type-Text '#edit['
    Wait-Text $local '#edit['
    Run-Palette $find
    $field = Wait-PickerEditor 'Search commands across panes' 'edit a command from another pane'
    $field.GetCurrentPattern($value).SetValue('out:earlier')
    $null = Wait-Until 'the original SSH capture is still searchable' { Find-Element $older $button -Visible }
    Press-Key 0x71
    $draft = Wait-PickerEditor $editorName 'reopen the command without the cancelled edits'
    if ($draft.GetCurrentPattern($value).Current.Value -cne 'git log -5') { throw 'Cancelled edits persisted' }
    $draft.GetCurrentPattern($value).SetValue('   ')
    $null = Wait-Until 'whitespace cannot be inserted' {
        $action = Find-Element 'Insert edited command' $button -Visible
        $action -and !$action.Current.IsEnabled
    }
    $draft.GetCurrentPattern($value).SetValue('git log -3')
    $null = Wait-Until 'the edited single line is ready to insert' {
        $action = Find-Element 'Insert edited command' $button -Visible
        $action -and $action.Current.IsEnabled
    }
    # The last text change and Enter can arrive before a new frame is drawn.
    $draft.GetCurrentPattern($value).SetValue('git log -2')
    Press-Key 13
    $null = Wait-Until 'inserting an edit closes the editor and search' {
        !(Find-Element $editorName $edit) -and !(Picker-Search)
    }
    Wait-Focus $local
    Wait-Text $local '#edit[git log -2'
    Type-Text ']'
    Wait-Text $local '#edit[git log -2]'
    $unchanged = Control @('get-command','--pane',"$remote",'--id',"$($olderCapture.id)",
        '--connection-generation',"$($history.connection_generation)")
    if ($unchanged.command -cne 'git log -5' -or $unchanged.exit_code -ne 5 -or $unchanged.output -cne $original.output) {
        throw 'Editing the recalled command modified the SSH capture'
    }
    if ((Read-ClipboardFixture) -cne ('trace-key first' + [Environment]::NewLine + 'TRACE-KEY second')) {
        throw 'Edited recall changed the clipboard'
    }
    Press-Key 13 # Finish the verified PowerShell comment before the next recall.

    # Delimit the recalled text on the live input line. A submitted command
    # would put the closing bracket at a new prompt. SSH must receive no bytes.
    Type-Text '#recall['
    Wait-Text $local '#recall['
    Run-Palette $find
    $field = Wait-PickerEditor 'Search commands across panes' 'recall from a different pane'
    $field.GetCurrentPattern($value).SetValue('out:earlier')
    $null = Wait-Until 'find the SSH command by its output' { Find-Element $older $button -Visible }
    Click $insert
    $null = Wait-Until 'insertion closes the picker' { !(Picker-Search) }
    Wait-Focus $local
    Wait-Text $local '#recall[git log -5'
    Type-Text ']'
    Wait-Text $local '#recall[git log -5]'
    if ((Read-ClipboardFixture) -cne ('trace-key first' + [Environment]::NewLine + 'TRACE-KEY second')) {
        throw 'Command recall changed the clipboard'
    }

    # Move the same SSH history to another window, leaving PowerShell active.
    $origin = (Sessions | Where-Object id -eq $local).window_id
    $move = Control @('move-tab','--pane',"$remote",'--new-window','--window-name','History source')
    $null = Wait-Until 'the SSH tab has its own window' {
        $moved = Sessions | Where-Object id -eq $remote
        $moved -and $moved.window_id -eq $move.window_id -and $moved.window_id -ne $origin
    }
    Wait-Focus $local
    $allWindows = 'Search command history in all windows'
    $crossQuery = 'exit:5 out:earlier'
    function Open-LocalHistory {
        Run-Palette $find
        $field = Wait-PickerEditor 'Search commands across panes' 'a fresh history search'
        $null = Wait-CheckBox $allWindows ([System.Windows.Automation.ToggleState]::Off)
        $field.GetCurrentPattern($value).SetValue($crossQuery)
        $null = Wait-Until 'history in the sibling window is excluded by default' {
            (Find-Element 'No matching commands in this window') -and !(Get-PickerRows 'git log -5')
        }
    }

    Type-Text ' cross['
    Wait-Text $local ' cross['
    Open-LocalHistory
    (Picker-Search).SetFocus()
    Press-Key 0x74 # F5 includes sibling windows.
    $null = Wait-CheckBox $allWindows ([System.Windows.Automation.ToggleState]::On)
    $match = Wait-Until 'find the original SSH command in the named sibling window' {
        $rows = @(Get-PickerRows 'git log -5')
        if ($rows.Count -eq 1 -and $rows[0].Contains('History source')) { $rows[0] }
    }
    (Picker-Search).SetFocus()
    Press-Key 13
    $null = Wait-Until 'the original PowerShell window previews the sibling capture' {
        !(Picker-Search) -and (Find-Element $selected $button) -and
            (Get-NativeTextLabels | Where-Object { $_.TrimEnd([char[]]"`r`n") -ceq $olderOutput })
    }
    Click 'Back to search results'
    $field = Wait-PickerEditor 'Search commands across panes' 'return from the sibling capture'
    $null = Wait-CheckBox $allWindows ([System.Windows.Automation.ToggleState]::On)
    $null = Wait-Until 'Back restores the all-window query and selection' {
        $field.GetCurrentPattern($value).Current.Value -ceq $crossQuery -and
            (Find-Element $match $button -Visible)
    }
    Click $insert
    $null = Wait-Until 'cross-window insertion closes the picker' { !(Picker-Search) }
    Wait-Focus $local
    Wait-Text $local 'cross[git log -5'
    Type-Text ']'
    Wait-Text $local 'cross[git log -5]'
    if ((Read-ClipboardFixture) -cne ('trace-key first' + [Environment]::NewLine + 'TRACE-KEY second')) {
        throw 'Cross-window command recall changed the clipboard'
    }
    Open-LocalHistory
    (Picker-Search).SetFocus()
    Press-Key 0x74
    $null = Wait-Until 'copy is available for the sibling SSH command' {
        $copyAction = Find-Element 'Copy selected command' $button -Visible
        (Find-Element $match $button -Visible) -and $copyAction -and $copyAction.Current.IsEnabled
    }
    Invoke-NativeMenuAction 'Command output options' 'Copy matching output line'
    $null = Wait-Until 'cross-window line copy uses original text and omits the line ending' {
        (Read-ClipboardFixture) -ceq $olderOutput -and
            (Picker-Search).GetCurrentPattern($value).Current.Value -ceq $crossQuery -and
            (Find-Element $match $button -Visible)
    }
    Invoke-NativeMenuAction 'Command output options' 'Copy command output'
    $null = Wait-Until 'cross-window output copy includes the line ending' {
        (Read-ClipboardFixture) -ceq ($olderOutput + "`r`n") -and (Find-Element 'Copied output')
    }
    Invoke-NativeMenuAction 'Command output options' 'Copy command and output as Markdown'
    $visible = $olderOutput.Replace([string][char]0x34f, '\u{34f}')
    $markdown = @('**Command**','','```text','git log -5','```','','**Output** (exit 5)','','```text',$visible,'```','') -join [char]10
    $null = Wait-Until 'cross-window Markdown uses the same result and reveals hidden formatting' {
        ([string](Read-ClipboardFixture)).Replace([string][char]13,'') -ceq $markdown -and (Find-Element 'Copied Markdown') -and
            (Picker-Search).GetCurrentPattern($value).Current.Value -ceq $crossQuery
    }
    Click 'Copy selected command'
    $null = Wait-Until 'copy keeps the output search open and copies the command alone' {
        (Read-ClipboardFixture) -ceq 'git log -5' -and (Find-Element 'Copied command') -and
            (Picker-Search).GetCurrentPattern($value).Current.Value -ceq $crossQuery -and
            (Find-Element $match $button -Visible)
    }
    (Picker-Search).GetCurrentPattern($value).SetValue('git diff')
    $null = Wait-Until 'the copy notice clears for a new result' {
        (Get-PickerRows 'git diff') -and !(Find-Element 'Copied command')
    }
    Press-Key 27
    $null = Wait-Until 'close the new local search' { !(Picker-Search) }
    Wait-Focus $local
} finally {
    Close-FixtureApp $app
}
