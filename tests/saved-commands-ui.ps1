[CmdletBinding()]
param([Parameter(Mandatory)][string]$Gui, [Parameter(Mandatory)][string]$Cli,
      [Parameter(Mandatory)][string]$State)
$ErrorActionPreference = 'Stop'
. (Join-Path $PSScriptRoot 'support/native-ui.ps1')
$env:W11TERM_DATA_DIR = Join-Path $State 'data'
$env:W11TERM_SETTINGS_PATH = Join-Path $State 'appearance.json'
$profiles = Join-Path $State 'profiles.json'
$catalog = [IO.File]::ReadAllText($profiles) | ConvertFrom-Json
$catalog.profiles.'Palette PowerShell' | Add-Member NoteProperty powershell_integration $true
[IO.File]::WriteAllText($profiles, ($catalog | ConvertTo-Json -Depth 12))
$buttons = [System.Windows.Automation.ControlType]::Button
$edits = [System.Windows.Automation.ControlType]::Edit
$insert = 'Insert command ' + [char]0xb7 + ' Status check'
$findSaved = 'Find saved command' + [char]0x2026
$compose = 'Compose Status check in command draft'
$reviewDraft = 'Review command draft in SSH scratchpad'

function Click([string]$Name) {
    Invoke-Button (Wait-Until "enabled button '$Name'" {
        $item = Find-Element $Name $buttons
        if ($item -and $item.Current.IsEnabled) { $item }
    })
}

function Set-Field([string]$Name, [string]$Value) {
    $edit = Wait-Until "edit field '$Name'" { Find-Element $Name $edits }
    $edit.GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern).SetValue($Value)
}

function Test-ChangedTemplate([string]$Filled, [string]$Button) {
    # Simulate a second window editing the library while this preview is open.
    $path = Join-Path $env:W11TERM_DATA_DIR 'saved-commands.json'
    $original = [IO.File]::ReadAllText($path)
    try {
        $other = $original | ConvertFrom-Json
        ($other | Where-Object name -eq 'Repeated value').text = 'changed {{n}}'
        $replacement = $other | ConvertTo-Json
        [IO.File]::WriteAllText($path, $replacement)
        if ($Button) { Click $Button } else { Press-Key 0x74 }
        $null = Wait-Until 'stale template keeps the inline warning, field and original preview' {
            (Find-Element $warning) -and (Find-Element "'filled-' + ($Filled+$Filled)") -and
                (Find-Element 'Value for n' $edits).GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern).Current.Value -ceq $Filled
        }
        if ((Find-Element 'Command draft' $edits) -or [IO.File]::ReadAllText($path) -cne $replacement) {
            throw 'A stale preview created a draft or rewrote the saved commands'
        }
    } finally {
        [IO.File]::WriteAllText($path, $original)
    }
}

function Wait-SavedDraft([int]$Pane, [string]$Expected) {
    $field = Wait-PickerEditor 'Command draft' "compose in pane $Pane"
    Wait-Focus $Pane
    $draft = $field.GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern)
    if ($draft.Current.Value -cne $Expected -or !(Find-Element ('Compose command ' + [char]0xb7 + " Pane $Pane"))) {
        throw 'Compose lost the exact saved command or its originating pane'
    }
    return $draft
}

function Hide-SavedDraft([string]$Keep = '') {
    Set-Field 'Command draft' $Keep
    $null = Press-FocusedKey 27
    $null = Wait-Until 'Esc closes the command draft' { !(Find-Element 'Command draft' $edits) }
}

function Test-DraftSave([int]$Pane) {
    $saveAs = 'Save as command' + [char]0x2026
    $line = "'archived-'  +  42"
    $path = Join-Path $env:W11TERM_DATA_DIR 'saved-commands.json'
    $before = [IO.File]::ReadAllText($path)
    $screen = (Control @('get-text','--pane',"$Pane")).text
    Set-Field 'Command draft' ''
    $null = Wait-Until 'empty drafts cannot be saved' {
        $action = Find-Element $saveAs $buttons
        $action -and !$action.Current.IsEnabled
    }
    Set-Field 'Command draft' $line
    # Replacing a focused Save button used to send focus to the title bar intermittently.
    # Require the newly mounted field to own focus on each open, including after Escape.
    for ($cycle = 1; $cycle -le 5; $cycle++) {
        $null = Wait-Until 'Save as command has keyboard focus beside enabled Insert' {
            try {
                $save = Find-Element $saveAs $buttons
                $insertDraft = Find-Element 'Insert draft into prompt' $buttons
                if (!$save -or !$save.Current.IsEnabled -or !$insertDraft -or !$insertDraft.Current.IsEnabled) { return }
                if (!$save.Current.HasKeyboardFocus) { $save.SetFocus(); return }
                $true
            } catch {
                if (!(Test-RetiredNativeProvider $_)) { throw }
            }
        }
        $null = Press-FocusedKey 13
        $null = Wait-PickerEditor 'Saved command name' "name a local draft on open $cycle"
        if ($cycle -lt 5) {
            $null = Press-FocusedKey 27
            $null = Wait-SavedDraft $Pane $line
        }
    }
    $null = Wait-Until 'preview, storage warning and blank name validation' {
        $save = Find-Element 'Save to commands' $buttons
        $save -and !$save.Current.IsEnabled -and (Find-Element $line) -and
            ((Get-NativeTextLabels) -join ' ').Contains('saved-commands.json')
    }
    Set-Field 'Saved command name' 'Discarded name'
    $null = Wait-Until 'save is enabled for the test name' { (Find-Element 'Save to commands' $buttons).Current.IsEnabled }
    $null = Press-FocusedKey 13 # Enter must neither submit the name nor insert into the prompt.
    $null = Press-FocusedKey 27
    $null = Wait-SavedDraft $Pane $line
    if ((Control @('get-text','--pane',"$Pane")).text -cne $screen) {
        throw 'Enter on Save as command or in the name field reached PowerShell'
    }
    Click $saveAs
    $name = Wait-PickerEditor 'Saved command name' 'name the draft again'
    if ($name.GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern).Current.Value) {
        throw 'Escape retained the discarded name'
    }
    Set-Field 'Saved command name' 'Canceled name'
    Click 'Cancel saving command'
    $null = Wait-SavedDraft $Pane $line

    Click $saveAs
    Set-Field 'Saved command name' 'status check'
    Click 'Save to commands'
    $null = Wait-Until 'case-insensitive duplicate leaves the form editable' {
        (Find-Element 'A command named status check already exists.') -and (Find-Element 'Saved command name' $edits)
    }
    if ([IO.File]::ReadAllText($path) -cne $before) { throw 'Enter, cancellation or a duplicate changed the library' }
    Set-Field 'Saved command name' 'Archive note'
    Click 'Save to commands'
    $null = Wait-SavedDraft $Pane $line
    $null = Wait-Until 'save confirmed in the draft editor' { Find-Element ('Saved command ' + [char]0xb7 + ' Archive note') }
    $entries = [IO.File]::ReadAllText($path) | ConvertFrom-Json
    if ($entries.Count -ne 3 -or ($entries | Where-Object name -ceq 'Archive note').text -cne $line -or
        ($entries | Where-Object name -ceq 'Status check').text -cne "'saved-' + (40+7)") {
        throw 'Saving should add only the exact edited line and preserve the original command'
    }
    Hide-SavedDraft
    $search = Open-Palette 'Archive note'
    $search.GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern).SetValue('^archive\ note$')
    Click 'Compose Archive note in command draft'
    $null = Wait-SavedDraft $Pane $line
    if ((Control @('get-text','--pane',"$Pane")).text -cne $screen) {
        throw 'Naming or reopening a draft sent input to PowerShell'
    }
}

function Wait-SavedReview([string]$Expected) {
    $null = Wait-Until "editable SSH check '$Expected' awaiting explicit approval" {
        $draft = Find-Element 'Scratchpad command' $edits
        $run = Find-Element 'Run on SSH' $buttons
        $draft -and $draft.GetCurrentPattern($value).Current.Value -ceq $Expected -and
            $run -and $run.Current.IsEnabled -and
            ((Get-NativeTextLabels) -join ' ').Contains("Pane $remote") -and
            !(Find-Element 'Send reviewed request' $buttons)
    }
}

function Select-Pane([int]$Pane) {
    $null = Control @('focus-pane','--pane',"$Pane")
    Wait-Focus $Pane
}

function Insert-Command([switch]$Library) {
    $value = [System.Windows.Automation.ValuePattern]::Pattern
    if ($Library) {
        Run-Palette $findSaved
        $editor = 'Search saved commands'
        $search = Wait-PickerEditor $editor 'the saved command action'
        $search.GetCurrentPattern($value).SetValue('40+7')
        $null = Wait-Until 'ordinary name searches keep command bodies private' {
            Find-Element 'No matching saved commands'
        }
        $search.GetCurrentPattern($value).SetValue('text:40+7')
        $preview = $insert + "    'saved-' + (40+7)"
        $null = Wait-Until 'explicit text search reveals the matching line' { Find-Element $preview $buttons }
        $search.GetCurrentPattern($value).SetValue('text:filled-')
        $null = Wait-Until 'matching template offers Fill' { Find-Element 'Fill placeholders for Repeated value' $buttons }
        Press-Key 0x71 # F2 opens the selected template without inserting it.
        Click 'Cancel placeholder values'
        $search = Wait-PickerEditor $editor 'canceling Fill after a command text match'
        if ($search.GetCurrentPattern($value).Current.Value -cne 'text:filled-') { throw 'Lost the command text search' }
        $query = 'stschk !backup'
    } else {
        $editor = 'Search commands'
        $search = Open-Palette 'Status check'
        $query = '^status\ check$'
    }
    $search.GetCurrentPattern($value).SetValue($query)
    $null = Wait-Until 'saved command result' {
        $row = Find-Element $insert $buttons
        if ($row -and $row.Current.IsEnabled) { $row }
    }
    if ($Library) {
        Press-Key 0x70 # F1 opens saved command search help.
        $null = Wait-Until 'syntax help keeps the query and selected command' {
            (Find-Element 'Saved command search syntax') -and (Find-Element $insert $buttons) -and
                (Find-Element $editor $edits).GetCurrentPattern($value).Current.Value -ceq $query
        }
        Press-Key 0x70
        $null = Wait-Until 'syntax help closes' { !(Find-Element 'Saved command search syntax') }
        $search.GetCurrentPattern($value).SetValue('text:40+7')
        $null = Wait-Until 'the original text match is selectable' { Find-Element $preview $buttons }
        Press-Key 0x71 # A plain result has no fields. F2 must leave Enter to the picker.
    }
    Press-Key 13
    $null = Wait-Until 'command search closes' { !(Find-Element $editor $edits) }
}

$app = Start-Process -FilePath $Gui -ArgumentList @('--profiles', ('"' + $profiles + '"'), '--profile', 'palette-ssh') -WindowStyle Hidden -PassThru -RedirectStandardError (Join-Path $State 'gui.log')
try {
    $window = Wait-InputWindow
    $null = Wait-Until 'control pipe' { Test-Path -LiteralPath (Get-ControlManifestPath $app.Id) }
    $remote = (Control @('list')).sessions[0].id
    $null = Control @('wait-for-text','--pane',"$remote",'--timeout','15','command-fixture-ready')
    Run-Palette 'Split right with Palette PowerShell'
    $local = Wait-Until 'PowerShell neighbor' { ((Control @('list')).sessions | Where-Object label -eq 'Palette PowerShell').id }
    $null = Control @('wait-for-text','--pane',"$local",'--timeout','15','PS ')

    Run-Palette 'Settings'
    Click 'Saved commands'
    Click 'Add command'
    Set-Field 'Command name' 'Status check'
    Set-Field 'Command text' "'saved-' + (40+6)"
    Click 'Save command'
    Click 'Edit command Status check'
    Set-Field 'Command text' ''
    $null = Wait-Until 'editor sees cleared command text' {
        $save = Find-Element 'Save command' $buttons
        $save -and !$save.Current.IsEnabled
    }
    Set-Field 'Command text' "'saved-' + (40+7)"
    Click 'Save command'
    $null = Wait-Until 'edited command appears in list' {
        Find-Element "'saved-' + (40+7)" ([System.Windows.Automation.ControlType]::Text)
    }
    Click 'Add command'
    Set-Field 'Command name' 'Repeated value'
    $template = "'filled-' + ({{n}}+{{n}})"
    Set-Field 'Command text' $template
    Click 'Save command'
    $null = Wait-Until 'template appears in the library' { Find-Element 'Edit command Repeated value' $buttons }
    Click 'Back to settings'

    Select-Pane $local
    $search = Open-Palette 'Status check'
    $search.GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern).SetValue('^status\ check$')
    $null = Wait-Until 'plain command can be composed in the general palette' {
        (Find-Element $compose $buttons).Current.IsEnabled
    }
    Press-Key 0x74 # F5
    $null = Wait-SavedDraft $local "'saved-' + (40+7)"
    if (Find-Element $reviewDraft $buttons) { throw 'PowerShell offered SSH review of a local command draft' }
    Test-DraftSave $local
    Hide-SavedDraft
    if ((Control @('get-text','--pane',"$local")).text.Contains('saved-')) { throw 'F5 inserted the command' }

    $search = Open-Palette 'Repeated value'
    $value = [System.Windows.Automation.ValuePattern]::Pattern
    $search.GetCurrentPattern($value).SetValue('repeated')
    $null = Wait-Until 'template selected in the general palette' { Find-Element 'Fill placeholders for Repeated value' $buttons }
    if (Find-Element 'Review Repeated value in SSH scratchpad' $buttons) {
        throw 'PowerShell offered a remote SSH check'
    }
    Press-Key 0x72 # F3 must not insert or launch a local command.
    Press-Key 0x71
    Set-Field 'Value for n' 'discarded'
    $null = Wait-Until 'a single edit fills both occurrences' { Find-Element "'filled-' + (discarded+discarded)" }
    $warning = 'This saved command changed. Copy your preview before reopening the palette.'
    Test-ChangedTemplate 'discarded' '' # F5
    Press-Key 27
    $null = Wait-Until 'Escape restores the saved search after failed Compose' {
        !(Find-Element $warning) -and !(Find-Element 'Value for n' $edits) -and
            (Find-Element 'Search commands' $edits).GetCurrentPattern($value).Current.Value -ceq 'repeated'
    }
    Click 'Fill placeholders for Repeated value'
    $null = Wait-Until 'values are fresh for the next insertion' { Find-Element "'filled-' + (n+n)" }
    Set-Field 'Value for n' '23'
    $null = Wait-Until 'both placeholders have been filled' { Find-Element "'filled-' + (23+23)" }
    Click 'Compose Repeated value in command draft'
    $draft = Wait-SavedDraft $local "'filled-' + (23+23)"
    $draft.SetValue("'edited-' + 46")
    if ((Control @('get-text','--pane',"$local")).text -match 'filled-|edited-') { throw 'Compose sent the preview to PowerShell' }
    $null = Wait-Until 'edited draft is ready for insertion' { (Find-Element 'Insert draft into prompt' $buttons).Current.IsEnabled }
    $null = Wait-SavedDraft $local "'edited-' + 46"
    $null = Press-FocusedKey 13
    $null = Wait-Until 'Enter in the draft editor returns to the prompt' { !(Find-Element 'Command draft' $edits) }
    $null = Control @('wait-for-text','--pane',"$local",'--timeout','10','edited-')
    if ((Control @('get-text','--pane',"$local")).text -match 'edited-46|filled-') { throw 'Insert ran the draft or sent the preview' }
    Press-Key 13
    $null = Control @('wait-for-text','--pane',"$local",'--timeout','10','edited-46')

    $search = Open-Palette 'Repeated value'
    $search.GetCurrentPattern($value).SetValue('repeated')
    Click 'Fill placeholders for Repeated value'
    Set-Field 'Value for n' '24'
    $null = Wait-Until 'review the exact command' { Find-Element "'filled-' + (24+24)" }
    Test-ChangedTemplate '24' 'Insert into terminal'
    if ((Control @('get-text','--pane',"$local")).text -match 'filled-') { throw 'A stale preview reached PowerShell' }
    Click 'Insert into terminal'
    $null = Control @('wait-for-text','--pane',"$local",'--timeout','10','filled-')
    if ((Control @('get-text','--pane',"$local")).text -match 'filled-48') { throw 'Filling ran the command without Enter' }
    Press-Key 13
    $null = Control @('wait-for-text','--pane',"$local",'--timeout','10','filled-48')
    $library = Get-Content -LiteralPath (Join-Path $env:W11TERM_DATA_DIR 'saved-commands.json') -Raw | ConvertFrom-Json
    if (($library | Where-Object name -eq 'Repeated value').text -cne $template) { throw 'Filling rewrote the template' }

    Insert-Command
    $null = Control @('wait-for-text','--pane',"$local",'--timeout','10','saved-')
    if ((Control @('get-text','--pane',"$local")).text -match 'saved-47') { throw 'Palette selection executed the PowerShell command' }
    Press-Key 13
    $null = Control @('wait-for-text','--pane',"$local",'--timeout','10','saved-47')

    Select-Pane $remote
    Run-Palette $findSaved
    $search = Wait-PickerEditor 'Search saved commands' 'compose on SSH'
    $search.GetCurrentPattern($value).SetValue('text:40+7')
    $null = Wait-Until 'plain command can be composed from a matching line' {
        (Find-Element $compose $buttons).Current.IsEnabled -and (Find-Element ($insert + "    'saved-' + (40+7)") $buttons)
    }
    Press-Key 0x74
    $null = Wait-SavedDraft $remote "'saved-' + (40+7)"
    # This SSH fixture has no OSC 133 prompt. Review must still work while Insert cannot.
    $screen = (Control @('get-text','--pane',"$remote")).text
    Set-Field 'Command draft' ''
    $null = Wait-Until 'empty command cannot be reviewed' {
        $action = Find-Element $reviewDraft $buttons
        $action -and !$action.Current.IsEnabled
    }
    $draftLine = "printf  '%s'  'draft review'"
    Set-Field 'Command draft' $draftLine
    $null = Wait-Until 'SSH review works independently of Insert' {
        $action = Find-Element $reviewDraft $buttons
        $insertDraft = Find-Element 'Insert draft into prompt' $buttons
        $action -and $action.Current.IsEnabled -and $insertDraft -and !$insertDraft.Current.IsEnabled
    }
    foreach ($trigger in 'button','F3') {
        if ($trigger -eq 'button') { Click $reviewDraft } else { $null = Press-FocusedKey 0x72 }
        Wait-SavedReview $draftLine
        Set-Field 'Scratchpad command' 'edited only in review'
        Wait-SavedReview 'edited only in review'
        Click 'Cancel'
        Click 'Back to SSH pane'
        Wait-Focus $remote
        Run-Palette ('Compose command' + [char]0x2026)
        $null = Wait-SavedDraft $remote $draftLine
    }
    if ((Control @('get-text','--pane',"$remote")).text -cne $screen) { throw 'Review changed the SSH screen' }
    Hide-SavedDraft 'keep my SSH edit'

    $check = 'Review Status check in SSH scratchpad'
    Run-Palette $findSaved
    $search = Wait-PickerEditor 'Search saved commands' 'review from saved commands'
    $search.GetCurrentPattern($value).SetValue('text:40+7')
    $null = Wait-Until 'a hidden draft blocks replacement' {
        $item = Find-Element $compose $buttons
        $item -and !$item.Current.IsEnabled
    }
    Press-Key 0x74
    Press-Key 0x70 # Help confirms the disabled shortcut left the same search active.
    $null = Wait-Until 'blocked F5 kept the search and selection' {
        (Find-Element 'Saved command search syntax') -and
            (Find-Element 'Search saved commands' $edits).GetCurrentPattern($value).Current.Value -ceq 'text:40+7'
    }
    Press-Key 0x70
    $null = Wait-Until 'close search help after blocked F5' { !(Find-Element 'Saved command search syntax') }
    $null = Wait-Until 'saved command can be reviewed' {
        $item = Find-Element $check $buttons
        $item -and $item.Current.IsEnabled -and (Find-Element ($insert + "    'saved-' + (40+7)") $buttons)
    }
    Press-Key 0x72
    Wait-SavedReview "'saved-' + (40+7)"
    Set-Field 'Scratchpad command' 'preserve this draft'
    Wait-SavedReview 'preserve this draft'
    Select-Pane $remote
    Run-Palette ('Compose command' + [char]0x2026)
    $null = Wait-SavedDraft $remote 'keep my SSH edit'
    $null = Wait-Until 'the pending scratchpad edit blocks review from Compose' {
        $action = Find-Element $reviewDraft $buttons
        $action -and !$action.Current.IsEnabled
    }
    $null = Press-FocusedKey 0x72
    $null = Press-FocusedKey 27
    $null = Wait-Until 'blocked F3 left the draft open for Escape' { !(Find-Element 'Command draft' $edits) }
    $search = Open-Palette 'Status check'
    $search.GetCurrentPattern($value).SetValue('status check')
    $null = Wait-Until 'another check cannot displace the unsent draft' {
        $item = Find-Element $check $buttons
        $item -and !$item.Current.IsEnabled
    }
    Press-Key 0x72
    Press-Key 27
    $null = Wait-Until 'review shortcut left the palette open for Escape' { !(Find-Element 'Search commands' $edits) }
    Run-Palette ('Open SSH scratchpad' + [char]0x2026)
    Wait-SavedReview 'preserve this draft'
    Click 'Cancel'
    Click 'Back to SSH pane'
    Wait-Focus $remote

    $search = Open-Palette 'Repeated value'
    $search.GetCurrentPattern($value).SetValue('repeated')
    Click 'Fill placeholders for Repeated value'
    Set-Field 'Value for n' '17'
    $null = Wait-Until 'the filled template is ready for a separate SSH channel' { Find-Element "'filled-' + (17+17)" }
    Test-ChangedTemplate '17' 'Review Repeated value in SSH scratchpad'
    Click 'Review Repeated value in SSH scratchpad'
    Wait-SavedReview "'filled-' + (17+17)"
    Click 'Cancel'
    Click 'Back to SSH pane'
    Wait-Focus $remote
    Run-Palette ('Compose command' + [char]0x2026)
    $null = Wait-SavedDraft $remote 'keep my SSH edit'
    Hide-SavedDraft
    if ((Control @('get-text','--pane',"$remote")).text -match 'saved-|keep my SSH edit') { throw 'Compose sent SSH input' }
    # A second window can save a different line under the same name.
    $search = Open-Palette 'Status check'
    $search.GetCurrentPattern($value).SetValue('status check')
    $null = Wait-Until 'can compose the original saved command' { (Find-Element $compose $buttons).Current.IsEnabled }
    $path = Join-Path $env:W11TERM_DATA_DIR 'saved-commands.json'
    $original = [IO.File]::ReadAllText($path)
    try {
        $other = $original | ConvertFrom-Json
        ($other | Where-Object name -eq 'Status check').text = 'changed-in-another-window'
        [IO.File]::WriteAllText($path, ($other | ConvertTo-Json))
        Press-Key 0x74
        $changed = 'This saved command changed. Open the palette again.  ' + [char]0xb7 + '  Dismiss'
        Click $changed
        if (Find-Element 'Command draft' $edits) { throw 'A stale library entry created a draft' }
    } finally {
        [IO.File]::WriteAllText($path, $original)
    }

    # The Rust fixture checks the exact SSH bytes and channel count. Only
    # this normal Enter action may insert a line into the interactive shell.
    Insert-Command -Library
    $null = Control @('wait-for-text','--pane',"$remote",'--timeout','10','saved-')

    Run-Palette 'Settings'
    Click 'Saved commands'
    Click 'Edit command Status check'
    Click 'Remove command'
    $null = Wait-Until 'command removed from Settings' {
        (Find-Element 'Add command' $buttons) -and !(Find-Element 'Edit command Status check' $buttons)
    }
    Select-Pane $remote
    $search = Open-Palette 'Status check'
    $search.GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern).SetValue('status check')
    $null = Wait-Until 'removed command absent from palette' { Find-Element 'No matching commands' }
    if (Find-Element $insert $buttons) { throw 'Removed command still appears in palette' }
} finally {
    Close-FixtureApp $app
}
