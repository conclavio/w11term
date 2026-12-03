param([Parameter(Mandatory)][string]$Gui, [Parameter(Mandatory)][string]$Cli,
      [Parameter(Mandatory)][string]$State)
. (Join-Path $PSScriptRoot 'support/mixed-tab-layout.ps1')

$root = Join-Path $env:W11TERM_DATA_DIR 'command-reference'
$private = Join-Path $root 'pages/linux'
$saved = Join-Path $root 'saved-pages.json'
$only = Join-Path $private 'team-only.md'
$null = [IO.Directory]::CreateDirectory($private)
[IO.File]::WriteAllText((Join-Path $private 'rg.md'), "# Team rg notes`n`n> Search the Team workspace.`n")
[IO.File]::WriteAllText($only, "# Team-only tools`n`n> Private team workflow.`n")
[IO.File]::WriteAllText($profiles, '{"profiles":{"Palette PowerShell":{"backend":"local","executable":"powershell.exe","args":["-NoProfile","-NoLogo"]}}}')

$edit = [System.Windows.Automation.ControlType]::Edit
$value = [System.Windows.Automation.ValuePattern]::Pattern
$expand = [System.Windows.Automation.ExpandCollapsePattern]::Pattern
$savedSection = [System.Windows.Automation.PropertyCondition]::new(
    [System.Windows.Automation.AutomationElement]::AutomationIdProperty, 'saved-reference-pages')
$dot = ' ' + [char]0xb7 + ' '
$script:app = $null

function Click([string]$Name) {
    Invoke-Button (Wait-Until "enabled '$Name'" {
        $control = Find-Element $Name $button
        if ($control -and $control.Current.IsEnabled) { $control }
    })
}

function Start-Reference([string]$Log, [switch]$SkipDrawer) {
    $script:app = Start-Process -FilePath $Gui -ArgumentList @(
        '--profiles', ('"' + $profiles + '"'), '--profile', '"Palette PowerShell"'
    ) -WindowStyle Hidden -PassThru -RedirectStandardError (Join-Path $State $Log)
    $script:window = Wait-InputWindow
    $pane = ((Control @('list')).sessions | Where-Object label -eq 'Palette PowerShell').id
    Wait-Text $pane 'PS '
    if ($SkipDrawer) { return }
    Run-Palette 'Command reference'
    $null = Wait-Until 'bundled catalog available offline' {
        Find-Element "Bundled TLDR pages${dot}v2.3"
    }
}

function Stop-Reference {
    if (!$app) { return }
    Close-FixtureApp $app
    $script:app = $null
}

function Search([string]$Text) {
    $field = Wait-Until 'command reference search field' { Find-Element 'Search command reference' $edit }
    $field.SetFocus()
    $field = Wait-Until 'focused reference search field' {
        $current = Find-Element 'Search command reference' $edit -Visible
        if ($current -and $current.Current.HasKeyboardFocus) { $current }
    }
    $field.GetCurrentPattern($value).SetValue($Text)
}

function Show-Saved {
    $section = Wait-Until 'Saved pages section' {
        $element = [System.Windows.Automation.AutomationElement]::FromHandle($window)
        $element.FindFirst([System.Windows.Automation.TreeScope]::Descendants, $savedSection)
    }
    $pattern = $section.GetCurrentPattern($expand)
    if ($pattern.Current.ExpandCollapseState -eq 'Collapsed') { $pattern.Expand() }
}

function Save-Page {
    Click 'Save page'
    $null = Wait-Until 'manual was saved' {
        $remove = Find-Element 'Remove from saved pages' $button
        $remove -and $remove.Current.IsEnabled
    }
}

function Search-SavedManuals([string]$Text) {
    Run-Palette ('Find saved manual' + [char]0x2026)
    $field = Wait-PickerEditor 'Search saved manuals' 'Find saved manual'
    $field.GetCurrentPattern($value).SetValue($Text)
}

try {
    Start-Reference 'gui.log'
    Search-SavedManuals ''
    $null = Wait-Until 'an empty saved list has its own message' { Find-Element 'No saved manuals' }
    $null = Press-FocusedKey 27
    $null = Wait-Until 'Escape leaves the already open reference panel in place' {
        !(Find-Element 'Search saved manuals' $edit) -and (Find-Element 'Search command reference' $edit)
    }
    Search 'rg'
    $null = Wait-Until 'the Common manual is active' {
        (Find-Element 'rg') -and (Find-Element "Common${dot}tldr-pages (CC BY 4.0)")
    }
    Save-Page

    Select-NativeComboItem 'Command reference platform' 'Linux' -Close
    $null = Wait-Until 'the private Linux manual with the same command name is active' {
        (Find-Element 'Team rg notes') -and (Find-Element "Linux${dot}Custom page")
    }
    Save-Page

    Search 'team-only'
    $null = Wait-Until 'the separate private manual is active' { Find-Element 'Team-only tools' }
    Save-Page
    Stop-Reference
    [IO.File]::Delete($only)

    Start-Reference 'restart.log' -SkipDrawer
    $pane = ((Control @('list')).sessions | Where-Object active).id
    Search-SavedManuals '^team-only$ ^linux$ unavailable'
    $null = Wait-Until 'the missing manual is visible and disabled in the palette' {
        $missing = Find-Element "team-only    Linux${dot}Unavailable" $button
        $missing -and !$missing.Current.IsEnabled
    }
    $null = Press-FocusedKey 27
    $null = Wait-Until 'Escape leaves Command reference closed' {
        !(Find-Element 'Search saved manuals' $edit) -and !(Find-Element 'Search command reference' $edit)
    }
    Wait-Focus $pane

    $query = '^linux$ ^rg$ tmrgn !common'
    Search-SavedManuals $query
    $rowName = "Team rg notes    Linux${dot}rg"
    $null = Wait-Until 'title abbreviation and exact platform and command find the private variant' {
        $row = Find-Element $rowName $button
        $row -and $row.Current.IsEnabled -and !(Find-Element 'rg    Common' $button)
    }
    Press-Key 0x70 # F1 opens syntax help.
    $null = Wait-Until 'syntax help keeps the saved manual query and match' {
        (Find-Element 'Saved manual search syntax') -and (Find-Element $rowName $button) -and
            (Find-Element 'Search saved manuals' $edit).GetCurrentPattern($value).Current.Value -ceq $query
    }
    Press-Key 0x70
    $null = Wait-Until 'syntax help closes' { !(Find-Element 'Saved manual search syntax') }
    $null = Wait-PickerEditor 'Search saved manuals' 'closing saved manual syntax help'
    $savedText = [IO.File]::ReadAllText($saved)
    $withoutLinux = $savedText | ConvertFrom-Json
    $withoutLinux.pages = @($withoutLinux.pages | Where-Object { $_.platform -cne 'linux' -or $_.name -cne 'rg' })
    try {
        [IO.File]::WriteAllText($saved, ($withoutLinux | ConvertTo-Json -Depth 4))
        $null = Press-FocusedKey 13
        $notice = 'This saved manual was removed. Open the search again.  ' + [char]0xb7 + '  Dismiss'
        $null = Wait-Until 'a removed shortcut cannot open from stale search results' {
            (Find-Element $notice $button) -and !(Find-Element 'Search command reference' $edit)
        }
        Click $notice
    } finally {
        [IO.File]::WriteAllText($saved, $savedText)
    }
    Search-SavedManuals $query
    $null = Wait-Until 'the restored shortcut can be selected again' { Find-Element $rowName $button }
    $null = Press-FocusedKey 13
    $null = Wait-Until 'Enter opens the exact Linux page from the palette' {
        (Find-Element 'Team rg notes') -and (Find-Element "Linux${dot}Custom page") -and
            (Find-Element 'Remove from saved pages' $button)
    }
    Wait-Focus $pane

    Show-Saved
    Click "Open saved page rg${dot}Common"
    $null = Wait-Until 'the saved Common manual opens after restart' {
        (Find-Element 'rg') -and (Find-Element "Common${dot}tldr-pages (CC BY 4.0)") -and
            (Find-Element 'Remove from saved pages' $button)
    }
    Show-Saved
    Click "Open saved page Team rg notes${dot}Linux"
    $null = Wait-Until 'the saved Linux variant opens without falling back to Common' {
        (Find-Element 'Team rg notes') -and (Find-Element "Linux${dot}Custom page") -and
            (Find-Element 'Remove from saved pages' $button)
    }

    Click 'Remove from saved pages'
    $null = Wait-Until 'the private manual remains open after removing its shortcut' {
        (Find-Element 'Team rg notes') -and (Find-Element 'Save page' $button)
    }
    Show-Saved
    $unavailable = "Remove unavailable saved page team-only${dot}Linux"
    Click $unavailable
    # Reading the JSON during the save can block Windows from replacing it.
    $null = Wait-Until 'the unavailable shortcut has been removed' {
        $common = Find-Element "Open saved page rg${dot}Common" $button
        $common -and $common.Current.IsEnabled -and !(Find-Element $unavailable $button)
    }
    $entries = ([IO.File]::ReadAllText($saved) | ConvertFrom-Json).pages
    if ($entries.Count -ne 1 -or $entries[0].platform -cne 'common' -or $entries[0].name -cne 'rg') {
        throw 'Only the Common manual should remain saved on disk'
    }
    if (![IO.File]::Exists((Join-Path $private 'rg.md'))) { throw 'Removing a shortcut deleted its manual' }
} finally {
    Stop-Reference
}
