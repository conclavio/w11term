[CmdletBinding()]
param([Parameter(Mandatory)][string]$Gui, [Parameter(Mandatory)][string]$Cli,
      [Parameter(Mandatory)][string]$State)
$ErrorActionPreference = 'Stop'
. (Join-Path $PSScriptRoot 'support/native-ui.ps1')
$env:W11TERM_DATA_DIR = Join-Path $State 'data'
$env:W11TERM_SETTINGS_PATH = Join-Path $State 'appearance.json'
$profiles = Join-Path $State 'profiles.json'
$button = [System.Windows.Automation.ControlType]::Button
$menuItem = [System.Windows.Automation.ControlType]::MenuItem
$tab = [System.Windows.Automation.ControlType]::TabItem

$app = Start-Process -FilePath $Gui -ArgumentList @('--profiles', ('"' + $profiles + '"'), '--profile', 'palette-ssh') -WindowStyle Hidden -PassThru -RedirectStandardError (Join-Path $State 'gui.log')
try {
    $window = Wait-InputWindow
    $null = Wait-Until 'fixture control pipe' { Test-Path -LiteralPath (Get-ControlManifestPath $app.Id) }
    $pane = ((Control @('list')).sessions | Where-Object label -eq 'palette-ssh').id
    $null = Control @('wait-for-text','--pane',"$pane",'--timeout','15','ready')
    Invoke-Button (Wait-Until 'tab menu button' { Find-Element 'Tab menu' $button })
    $original = Wait-Until 'original Settings menu item' { Find-Element 'Settings' $menuItem }
    $invoke = $original.GetCurrentPattern([System.Windows.Automation.InvokePattern]::Pattern)

    foreach ($percent in 20, 40, 60, 80) {
        $osc = [Text.Encoding]::ASCII.GetBytes("$([char]27)]9;4;1;$percent$([char]7)")
        $null = Control @('send-text','--pane',"$pane",'--no-paste','--base64',[Convert]::ToBase64String($osc))
        $caption = "$percent% $([char]0xb7) palette-ssh"
        $null = Wait-Until "native tab header '$caption'" { Find-Element $caption $tab }
        $shown = Find-Element 'Settings' $menuItem
        if (!$shown -or ![System.Windows.Automation.Automation]::Compare($original, $shown)) {
            throw "The visible Settings item disappeared or was replaced at $percent% progress."
        }
    }
    $invoke.Invoke()
    $null = Wait-Until 'Settings page opened by the original flyout item' { Find-Element 'Edit profile palette-ssh' $button }
    $edit = [System.Windows.Automation.ControlType]::Edit
    $value = [System.Windows.Automation.ValuePattern]::Pattern
    $search = Wait-Until 'Settings search editor' { Find-Element 'Search settings' $edit }
    $settingsQuery = '^interaction$ atcpsl !block'
    $search.GetCurrentPattern($value).SetValue($settingsQuery)
    $condition = [System.Windows.Automation.AndCondition]::new(
        [System.Windows.Automation.PropertyCondition]::new([System.Windows.Automation.AutomationElement]::NameProperty, 'Automatically copy selection'),
        [System.Windows.Automation.PropertyCondition]::new([System.Windows.Automation.AutomationElement]::IsTogglePatternAvailableProperty, $true)
    )
    $root = [System.Windows.Automation.AutomationElement]::FromHandle($window)
    $null = Wait-Until 'copy-on-select setting is visible without unrelated settings' {
        $item = $root.FindFirst([System.Windows.Automation.TreeScope]::Descendants, $condition)
        $item -and !$item.Current.IsOffscreen -and !(Find-Element 'Edit profile palette-ssh' $button)
    }
    Invoke-Button (Find-Element 'Show settings search syntax' $button)
    $null = Wait-Until 'settings syntax guide keeps the query and matching control' {
        (Find-Element 'Settings search syntax') -and $root.FindFirst([System.Windows.Automation.TreeScope]::Descendants, $condition) -and
            (Find-Element 'Search settings' $edit).GetCurrentPattern($value).Current.Value -ceq $settingsQuery
    }
    Invoke-Button (Find-Element 'Hide settings search syntax' $button)
    $null = Wait-Until 'settings syntax guide closes' { !(Find-Element 'Settings search syntax') }
    $togglePattern = [System.Windows.Automation.TogglePattern]::Pattern
    $toggleState = [System.Windows.Automation.ToggleState]
    $toggle = Wait-Until 'the filtered toggle is visible and on after syntax help' {
        $item = $root.FindFirst([System.Windows.Automation.TreeScope]::Descendants, $condition)
        if ($item -and $item.Current.IsEnabled -and !$item.Current.IsOffscreen) {
            $pattern = $item.GetCurrentPattern($togglePattern)
            if ($pattern.Current.ToggleState -eq $toggleState::On) { $pattern }
        }
    }
    $toggle.Toggle()
    try {
        $null = Wait-Until 'editing a filtered setting saves its value' {
            $item = $root.FindFirst([System.Windows.Automation.TreeScope]::Descendants, $condition)
            if ($item -and $item.GetCurrentPattern($togglePattern).Current.ToggleState -eq $toggleState::Off) {
                $appearance = Get-Content -LiteralPath $env:W11TERM_SETTINGS_PATH -Raw | ConvertFrom-Json
                $appearance.interaction.copyOnSelect -eq $false
            }
        }
    } catch {
        $item = $root.FindFirst([System.Windows.Automation.TreeScope]::Descendants, $condition)
        $current = if ($item) { $item.GetCurrentPattern($togglePattern).Current.ToggleState } else { 'missing' }
        $failure = (Get-NativeTextLabels) | Where-Object { $_ -like 'Settings could not be saved:*' }
        throw "$($_.Exception.Message). Switch state $current. Save error $failure"
    }

    $search = Find-Element 'Search settings' $edit
    $search.GetCurrentPattern($value).SetValue('^interaction$ hover')
    $focusCondition = [System.Windows.Automation.AndCondition]::new(
        [System.Windows.Automation.PropertyCondition]::new([System.Windows.Automation.AutomationElement]::NameProperty, 'Focus follows mouse'),
        [System.Windows.Automation.PropertyCondition]::new([System.Windows.Automation.AutomationElement]::IsTogglePatternAvailableProperty, $true)
    )
    $focusToggle = Wait-Until 'hover finds the opt-in split focus setting' {
        $item = $root.FindFirst([System.Windows.Automation.TreeScope]::Descendants, $focusCondition)
        if ($item -and $item.Current.IsEnabled -and !$item.Current.IsOffscreen) {
            $pattern = $item.GetCurrentPattern($togglePattern)
            if ($pattern.Current.ToggleState -eq $toggleState::Off) { $pattern }
        }
    }
    $focusToggle.Toggle()
    $null = Wait-Until 'focus follows mouse saves without reverting copy on select' {
        $settings = Read-AtomicFixtureJson $env:W11TERM_SETTINGS_PATH
        $settings.interaction.focusFollowsMouse -eq $true -and $settings.interaction.copyOnSelect -eq $false
    }

    $search = Find-Element 'Search settings' $edit
    $search.GetCurrentPattern($value).SetValue('no matching option 7e82b')
    $null = Wait-Until 'a settings search with no matches has a visible status' {
        Find-Element 'No settings match this search.' -Visible
    }
    $shortcutQuery = '^keyboard$ cmdplt ^f7$ !close'
    $search.GetCurrentPattern($value).SetValue($shortcutQuery)
    Invoke-Button (Wait-Until 'a shortcut query finds Keyboard' { Find-Element 'Keyboard' $button -Visible })
    $shortcuts = Wait-Until 'Keyboard receives the query from Settings' {
        $item = Find-Element 'Search keyboard shortcuts' $edit
        if ($item -and $item.GetCurrentPattern($value).Current.Value -ceq $shortcutQuery) { $item }
    }
    $null = Wait-Until 'only the matching shortcut is editable' {
        (Find-Element 'Edit Command palette' $button -Visible) -and !(Find-Element 'Edit Close pane' $button)
    }
    $shortcuts.GetCurrentPattern($value).SetValue('^focus fcslt left$ !right')
    $null = Wait-Until 'Keyboard can refine its own query' {
        (Find-Element 'Edit Focus left' $button -Visible) -and !(Find-Element 'Edit Command palette' $button)
    }
    Invoke-Button (Find-Element 'Edit Focus left' $button)
    $null = Wait-Until 'the filtered shortcut opens its editor' {
        Find-Element 'Shortcut for Focus left' $edit -Visible
    }
    Invoke-Button (Find-Element 'Cancel' $button)
    $null = Wait-Until 'cancelling a shortcut edit keeps its filter' {
        (Find-Element 'Edit Focus left' $button -Visible) -and !(Find-Element 'Edit Command palette' $button)
    }
    Invoke-Button (Find-Element 'Back to settings' $button)
    $search = Wait-Until 'Back restores the Settings query' {
        $item = Find-Element 'Search settings' $edit
        if ($item -and $item.GetCurrentPattern($value).Current.Value -ceq $shortcutQuery) { $item }
    }
    $search.GetCurrentPattern($value).SetValue('')
    $null = Wait-Until 'clearing search restores the profile controls' { Find-Element 'Edit profile palette-ssh' $button }
} finally {
    Close-FixtureApp $app
}
