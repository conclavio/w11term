param([Parameter(Mandatory)][string]$Gui, [Parameter(Mandatory)][string]$Cli,
      [Parameter(Mandatory)][string]$State)
. (Join-Path $PSScriptRoot 'support/mixed-tab-layout.ps1')
. (Join-Path $PSScriptRoot 'support/directory-actions.ps1')

$keymap.shortcuts.compose_command = 'F13'
[IO.File]::WriteAllText($env:W11TERM_SETTINGS_PATH, ($keymap | ConvertTo-Json))
$env:W11TERM_TEST_COPY_FILE = Join-Path $State 'compose-clipboard'
$env:W11TERM_RUNNING_WORK = Join-Path $State ('Project 100% ' + [char]0x96ea)
$env:W11TERM_RUNNING_GATE = Join-Path $State 'finish'
$null = [IO.Directory]::CreateDirectory($env:W11TERM_RUNNING_WORK)
[IO.File]::WriteAllText((Join-Path $env:W11TERM_RUNNING_WORK 'running-proof'), 'original')
$catalog = [IO.File]::ReadAllText($profiles) | ConvertFrom-Json
$shell = $catalog.profiles.'Palette PowerShell'
$shell | Add-Member NoteProperty cwd $State
$shell | Add-Member NoteProperty powershell_integration $true
[IO.File]::WriteAllText($profiles, ($catalog | ConvertTo-Json -Depth 12))
$menu = 'Open shell in running command directory'
function Send-Line([int]$Pane, [string]$Line) {
    $encoded = [Convert]::ToBase64String([Text.Encoding]::UTF8.GetBytes($Line + [char]13))
    $null = Control @('send-text','--pane',"$Pane",'--no-paste','--base64',$encoded)
}
function Wait-DraftAction([bool]$Enabled) {
    try {
        $null = Wait-Until "Insert draft into prompt enabled=$Enabled" {
            $action = Find-Element 'Insert draft into prompt' $button
            $action -and $action.Current.IsEnabled -eq $Enabled
        }
    } catch {
        throw "$_ / Visible labels $(Get-NativeTextLabels)"
    }
}
function Find-RunningShell([string]$Query) {
    Run-Palette ('Find running commands' + [char]0x2026)
    $field = Wait-PickerEditor 'Search running commands' 'select the source command'
    $field.GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern).SetValue($Query)
    $null = Wait-Until 'shell menu available' { Find-Element $menu $button -Visible }
}

$app = Start-Process -FilePath $Gui -ArgumentList @('--profiles', ('"' + $profiles + '"'), '--profile',
    'palette-ssh','--cols','144','--rows','36') -WindowStyle Hidden -PassThru -RedirectStandardError (Join-Path $State 'gui.log')
try {
    $window = Wait-InputWindow
    $remote = Wait-Until 'original SSH login' { Sessions | Where-Object ssh_transport_id -gt 0 }
    Wait-Text $remote.id 'live-build-ready'
    $capture = (Control @('inspect','--pane',"$($remote.id)")).running_command
    $local = (Control @('open','--profile','Palette PowerShell','--activate')).pane
    Wait-Text $local 'PS '
    Wait-Focus $local
    Find-RunningShell 'build-release'
    # Keep the menu open across an elapsed-time refresh, then select the split.
    $item = Get-NativeMenuAction $menu 'Split right of source pane'
    $root = [System.Windows.Automation.AutomationElement]::FromHandle($window)
    $rows = [System.Windows.Automation.PropertyCondition]::new(
        [System.Windows.Automation.AutomationElement]::ControlTypeProperty, $button)
    function Build-Caption {
        $root.FindAll([System.Windows.Automation.TreeScope]::Descendants, $rows) |
            ForEach-Object { $_.Current.Name } |
            Where-Object { $_ -match 'build-release    [0-9]+ s$' } | Select-Object -First 1
    }
    $before = Wait-Until 'elapsed time in live build row' { Build-Caption }
    $null = Wait-Until 'the live counter ticks while the menu stays open' {
        $caption = Build-Caption
        $caption -and $caption -ne $before -and !$item.Current.IsOffscreen
    }
    Invoke-Button $item
    $child = Wait-DirectoryChild $remote 3 'right'
    Wait-Text $child.id 'workspace-command-started'
    $null = Wait-Until 'the new shell uses the original SSH transport' {
        (Sessions | Where-Object id -eq $child.id).ssh_transport_id -eq $remote.ssh_transport_id
    }
    $after = (Control @('inspect','--pane',"$($remote.id)")).running_command
    if (!$capture.start_token -or $after.start_token -ne $capture.start_token) { throw 'Original command changed' }

    Send-Line $local 'Set-Location -LiteralPath $env:W11TERM_RUNNING_WORK'
    Wait-Text $local ('Project 100% ' + [char]0x96ea + '>')
    $line = 'while (![IO.File]::Exists($env:W11TERM_RUNNING_GATE)) { Start-Sleep -Milliseconds 25 }; "parent-" + "complete"'
    Send-Line $local $line
    $null = Wait-Until 'running PowerShell command' {
        (Control @('inspect','--pane',"$local")).running_command.command -ceq $line
    }
    # The gate keeps the shell busy while the draft is edited and dismissed.
    $null = Control @('focus-pane','--pane',"$local")
    Wait-Focus $local
    $editor = 'Command draft'
    $value = [System.Windows.Automation.ValuePattern]::Pattern
    $draft = "'draft-'  + 4"
    Press-Key 0x7c # F13
    $field = Wait-PickerEditor $editor 'compose during the running command'
    if (Find-Element 'Use selection' $button) { throw 'No selection should be offered on a fresh pane' }
    $field.GetCurrentPattern($value).SetValue($draft)
    Wait-DraftAction $false
    Press-Key 27
    $null = Wait-Until 'Escape hides the draft' { !(Find-Element $editor) }
    Wait-Focus $local

    $parent = Sessions | Where-Object id -eq $local
    $null = Control @('focus-pane','--pane',"$($child.id)")
    Wait-Focus $child.id
    Find-RunningShell 'W11TERM_RUNNING_GATE'
    Invoke-NativeMenuAction $menu 'New tab'
    $tab = Wait-DirectoryChild $parent 4 'tab'
    Wait-Text $tab.id 'PS '
    Send-Line $tab.id 'if ([IO.File]::Exists([IO.Path]::Combine($PWD.ProviderPath,"running-proof"))) { "correct-" + "folder" }'
    Wait-Text $tab.id 'correct-folder'
    if ((Control @('inspect','--pane',"$local")).running_command.command -cne $line) {
        throw 'The original local command stopped early'
    }
    [IO.File]::WriteAllText($env:W11TERM_RUNNING_GATE, 'finish')
    Wait-Text $local 'parent-complete'
    Wait-Focus $tab.id

    $finder = 'Find unsaved drafts' + [char]0x2026
    $sep = ' ' + [char]0xb7 + ' '
    $resume = "Resume command draft${sep}Palette PowerShell${sep}pane $local"
    Run-Palette $finder
    $field = Wait-PickerEditor 'Search unsaved drafts' 'find a draft from the sibling shell'
    $null = Wait-Until 'only the draft metadata is displayed' { Find-Element $resume $button }
    $field.GetCurrentPattern($value).SetValue("'draft-")
    $null = Wait-Until 'the command text is not searchable' { Find-Element 'No matching unsaved drafts' }
    $field.GetCurrentPattern($value).SetValue("Palette PowerShell pane $local")
    Invoke-PaletteResult $resume -Enter
    $field = Wait-PickerEditor $editor 'resume in the original PowerShell pane'
    Wait-Focus $local
    if ($field.GetCurrentPattern($value).Current.Value -cne $draft -or
        (Control @('get-text','--pane',"$local")).text.Contains($draft)) {
        throw 'Resuming changed the draft or sent it to the shell'
    }
    Press-Key 27
    $null = Wait-Until 'hide the resumed draft' { !(Find-Element $editor) }
    $before = Wait-Until 'the gated command has finished in the original shell' {
        $history = Control @('list-commands','--pane',"$local")
        if ($history.commands[0].command -ceq $line) { $history.latest_id }
    }
    Run-Palette ('Compose command' + [char]0x2026 + '    F13')
    $field = Wait-PickerEditor $editor 'restore the busy pane draft'
    $inputDraft = $field.GetCurrentPattern($value)
    if ($inputDraft.Current.Value -cne $draft) { throw 'The retained draft changed' }
    Wait-DraftAction $true
    $inputDraft.SetValue("1 + 1`r2 + 2")
    Wait-DraftAction $false
    $inputDraft.SetValue($draft)
    Wait-DraftAction $true
    Press-Key 13
    $null = Wait-Until 'insertion closes the editor' { !(Find-Element $editor) }
    Wait-Focus $local
    Wait-Text $local $draft
    Run-Palette $finder
    $null = Wait-Until 'insertion removed the saved draft' { Find-Element 'No unsaved drafts in this window' }
    Press-Key 27
    $null = Wait-Until 'return to the occupied prompt' { !(Find-Element 'Search unsaved drafts') }

    # A second draft cannot append to an occupied prompt. Ordinary terminal
    # input can still extend the line before the user submits it.
    Press-Key 0x7c
    $field = Wait-PickerEditor $editor 'compose with an occupied prompt'
    $field.GetCurrentPattern($value).SetValue('1 + 1')
    Wait-DraftAction $false
    if ($field.GetCurrentPattern($value).Current.Value -cne '1 + 1') { throw 'Occupied prompt lost the new draft' }
    $field.GetCurrentPattern($value).SetValue('')
    Press-Key 27
    $null = Wait-Until 'return to the unsubmitted line' { !(Find-Element $editor) }
    Type-Text ' + 2'
    Wait-Text $local "$draft + 2"
    if ((Control @('list-commands','--pane',"$local")).latest_id -ne $before) {
        throw 'Inserting the draft submitted a command'
    }
    Press-Key 13
    $executed = Control @('wait-command','--pane',"$local",'--after-id',"$before",
        '--connection-generation',"$($parent.connection_generation)",'--timeout','15')
    if ($executed.command -cne "$draft + 2" -or ($executed.output -split '\r?\n') -cnotcontains 'draft-42') {
        throw 'The terminal did not execute the edited line after Enter'
    }

    # The SSH fixture also asserts that its input capture stays empty.
    $null = Control @('focus-pane','--pane',"$($remote.id)")
    Wait-Focus $remote.id
    Select-NativeTerminalText 'palette-ssh' 'live-build-ready'
    Press-Key 0x7c
    $field = Wait-PickerEditor $editor 'compose from selected SSH output'
    if ($field.GetCurrentPattern($value).Current.Value) { throw 'Selection must be opt-in' }
    Invoke-Button (Wait-Until 'offer the selected line' { Find-Element 'Use selection' $button })
    $entry = Wait-Until 'selection becomes an editable draft and cannot overwrite it' {
        $field = Find-Element $editor ([System.Windows.Automation.ControlType]::Edit)
        if (!$field -or (Find-Element 'Use selection' $button)) { return }
        $entry = $field.GetCurrentPattern($value)
        if (!$entry.Current.IsReadOnly -and $entry.Current.Value -ceq 'live-build-ready') { $entry }
    }
    Wait-DraftAction $false
    $entry.SetValue('')
    Press-Key 27
    $null = Wait-Until 'dismiss without sending SSH input' { !(Find-Element $editor) }
    if (Test-Path -LiteralPath $env:W11TERM_TEST_COPY_FILE) { throw 'Composing changed the clipboard' }
} finally {
    [IO.File]::WriteAllText($env:W11TERM_RUNNING_GATE, 'finish')
    Close-FixtureApp $app
}
