param([Parameter(Mandatory)][string]$Gui, [Parameter(Mandatory)][string]$Cli,
      [Parameter(Mandatory)][string]$State)
. (Join-Path $PSScriptRoot 'support/mixed-tab-layout.ps1')

function Edit-Summon {
    Invoke-Button (Wait-Until 'summon action' { Find-Element 'Edit Summon this window' $button })
    $field = Wait-Until 'summon editor' { Find-Element 'Shortcut for Summon this window' }
    $field.GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern)
}
function Save-Summon([string]$Chord) {
    $value.SetValue($Chord)
    Invoke-Button (Wait-Until "recognize $Chord" {
        $save = Find-Element 'Save shortcut' $button
        if ($save -and $save.Current.IsEnabled -and $value.Current.Value -eq $Chord) { $save }
    })
}
function Send-Summon {
    # Target only our fixture HWND. WM_HOTKEY for Ctrl+Alt+Shift+F20.
    if (![FixtureMessages]::PostMessage($window, 0x0312, [UIntPtr]::new([uint32]0x57a0), [IntPtr]0x830007)) {
        throw 'Could not post the hotkey message'
    }
}

$app = Start-Process -FilePath $Gui -ArgumentList @('--profiles',('"' + $profiles + '"'),'--profile','palette-ssh') -WindowStyle Hidden -PassThru -RedirectStandardError (Join-Path $State 'gui.log')
try {
    $window = Wait-InputWindow
    $null = Wait-Until 'control pipe' { Test-Path -LiteralPath (Get-ControlManifestPath $app.Id) }
    $pane = (Sessions | Where-Object label -eq 'palette-ssh').id
    Wait-Text $pane 'ready'
    $original = [IO.File]::ReadAllText($env:W11TERM_SETTINGS_PATH)
    Run-Palette 'Settings'
    Invoke-Button (Wait-Until 'keyboard settings' { Find-Element 'Keyboard' $button })
    $value = Edit-Summon
    if ($value.Current.Value) { throw 'A new window claimed a shortcut automatically' }
    Save-Summon 'Ctrl+Alt+Up'
    $null = Wait-Until 'local shortcut conflict' {
        Find-Element 'Ctrl+Alt+Up is already assigned to Focus above. Clear or change that shortcut first.'
    }
    Save-Summon 'Ctrl+Alt+Shift+F20'
    $null = Wait-Until 'registered shortcut' { Find-Element 'Ctrl+Alt+Shift+F20' }
    $null = [FixtureMessages]::ShowWindowAsync($window, 7)
    $null = Wait-Until 'minimized window' { [FixtureMessages]::IsIconic($window) }
    Send-Summon
    $null = Wait-Until 'restored window' { ![FixtureMessages]::IsIconic($window) }
    $value = Edit-Summon
    if ($value.Current.Value -ne 'Ctrl+Alt+Shift+F20') { throw 'The assigned shortcut was lost' }
    Invoke-Button (Wait-Until 'clear shortcut' { Find-Element 'Clear shortcut' $button })
    $value = Edit-Summon
    if ($value.Current.Value) { throw 'The shortcut was not cleared' }
    if ($original -cne [IO.File]::ReadAllText($env:W11TERM_SETTINGS_PATH)) { throw 'The global shortcut affected saved settings' }
    if ((Sessions | Where-Object label -eq 'palette-ssh').id -ne $pane) { throw 'The SSH session changed' }
    Wait-Text $pane 'ready'
} finally {
    Close-FixtureApp $app
}
