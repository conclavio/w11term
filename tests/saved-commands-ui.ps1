[CmdletBinding()]
param([Parameter(Mandatory)][string]$Gui, [Parameter(Mandatory)][string]$Cli,
      [Parameter(Mandatory)][string]$State)
$ErrorActionPreference = 'Stop'
. (Join-Path $PSScriptRoot 'support/native-ui.ps1')
$env:W11TERM_DATA_DIR = Join-Path $State 'data'
$env:W11TERM_SETTINGS_PATH = Join-Path $State 'appearance.json'
$profiles = Join-Path $State 'profiles.json'
$buttons = [System.Windows.Automation.ControlType]::Button
$edits = [System.Windows.Automation.ControlType]::Edit
$insert = 'Insert command ' + [char]0xb7 + ' Status check'
$findSaved = 'Find saved command' + [char]0x2026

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

function Select-Pane([string]$Label, [int]$Pane) {
    Picker-Query $Label
    Press-Key 13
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

    Select-Pane 'Palette PowerShell' $local
    $search = Open-Palette 'Repeated value'
    $value = [System.Windows.Automation.ValuePattern]::Pattern
    $search.GetCurrentPattern($value).SetValue('repeated')
    $null = Wait-Until 'template selected in the general palette' { Find-Element 'Fill placeholders for Repeated value' $buttons }
    Press-Key 0x71
    Set-Field 'Value for n' 'discarded'
    $null = Wait-Until 'a single edit fills both occurrences' { Find-Element "'filled-' + (discarded+discarded)" }
    Press-Key 27
    $null = Wait-Until 'Escape restores the saved search' {
        (Find-Element 'Search commands' $edits).GetCurrentPattern($value).Current.Value -ceq 'repeated'
    }
    Click 'Fill placeholders for Repeated value'
    $null = Wait-Until 'values are fresh for the next insertion' { Find-Element "'filled-' + (n+n)" }
    Set-Field 'Value for n' '24'
    $null = Wait-Until 'review the exact command' { Find-Element "'filled-' + (24+24)" }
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

    Select-Pane 'palette-ssh' $remote
    Insert-Command -Library
    $null = Control @('wait-for-text','--pane',"$remote",'--timeout','10','saved-')

    Run-Palette 'Settings'
    Click 'Saved commands'
    Click 'Edit command Status check'
    Click 'Remove command'
    $null = Wait-Until 'command removed from Settings' {
        (Find-Element 'Add command' $buttons) -and !(Find-Element 'Edit command Status check' $buttons)
    }
    Select-Pane 'palette-ssh' $remote
    $search = Open-Palette 'Status check'
    $search.GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern).SetValue('status check')
    $null = Wait-Until 'removed command absent from palette' { Find-Element 'No matching commands' }
    if (Find-Element $insert $buttons) { throw 'Removed command still appears in palette' }
} finally {
    Close-FixtureApp $app
}
