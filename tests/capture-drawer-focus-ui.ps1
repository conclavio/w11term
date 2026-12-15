param([Parameter(Mandatory)][string]$Gui, [Parameter(Mandatory)][string]$Cli,
      [Parameter(Mandatory)][string]$State)
$ErrorActionPreference = 'Stop'
. (Join-Path $PSScriptRoot 'support/native-ui.ps1')
$env:W11TERM_DATA_DIR = Join-Path $State 'data'
$env:W11TERM_SETTINGS_PATH = Join-Path $State 'appearance.json'
$env:W11TERM_UI_SMOKE = '1'
$env:W11TERM_WORD_SELECTION_SMOKE = $State
$profiles = Join-Path $State 'profiles.json'
$button = [System.Windows.Automation.ControlType]::Button
$edit = [System.Windows.Automation.ControlType]::Edit
$value = [System.Windows.Automation.ValuePattern]::Pattern
# The existing loopback-only pointer harness dispatches two clicks to a known
# terminal cell. Disable copy-on-select in this fixture's isolated settings.
$settings = [IO.File]::ReadAllText($env:W11TERM_SETTINGS_PATH) | ConvertFrom-Json
$settings | Add-Member NoteProperty interaction ([pscustomobject]@{copyOnSelect=$false})
[IO.File]::WriteAllText($env:W11TERM_SETTINGS_PATH, ($settings | ConvertTo-Json -Depth 8))

function Enter-Digit([uint32]$Digit, [string]$Expected) {
    (Wait-Until 'PID field' { Find-Element 'Linux process ID' $edit }).SetFocus()
    $null = Wait-Until 'PID keyboard focus' { (Find-Element 'Linux process ID' $edit).Current.HasKeyboardFocus }
    $null = Press-FocusedKey 0x23 # End, including when focus selected the text
    $null = Press-FocusedKey $Digit
    $null = Wait-Until "PID value $Expected" {
        (Find-Element 'Linux process ID' $edit).GetCurrentPattern($value).Current.Value -ceq $Expected
    }
}
function Wait-ToolbarBack([bool]$Enabled) {
    Wait-Until "title bar Back enabled=$Enabled" {
        $arrow = Find-Element 'Go back in active view' $button -Visible
        if ($arrow -and $arrow.Current.AutomationId -eq 'w11term-title-back' -and
            $arrow.Current.IsEnabled -eq $Enabled) { $arrow }
    }
}
function Focus-TerminalCanvas {
    $request = Join-Path $State 'double-click'
    $pending = Join-Path $State 'double-click.tmp'
    [IO.File]::WriteAllText($pending,'ready')
    [IO.File]::Move($pending,$request)
    $null = Wait-Until 'click on the terminal canvas' { !(Test-Path -LiteralPath $request) }
}

$app = Start-Process -FilePath $Gui -ArgumentList @('--profiles',('"' + $profiles + '"'),'--profile','palette-ssh') -WindowStyle Hidden -PassThru -RedirectStandardError (Join-Path $State 'gui.log')
try {
    $window = Wait-InputWindow
    $null = Wait-Until 'control pipe' { Test-Path -LiteralPath (Get-ControlManifestPath $app.Id) }
    $root = [System.Windows.Automation.AutomationElement]::FromHandle($window)
    $root.GetCurrentPattern([System.Windows.Automation.TransformPattern]::Pattern).Resize(1150,900)
    $pane = ((Control @('list')).sessions | Where-Object label -eq 'palette-ssh').id
    $null = Control @('wait-for-text','--pane',"$pane",'--timeout','15','ready')
    $null = Wait-ToolbarBack $false
    $before = Control @('inspect','--pane',"$pane")
    $bounds = $root.Current.BoundingRectangle
    Run-Palette 'CPU flame graph'
    $null = Wait-Until 'flame graph uses rows and leaves all terminal columns available' {
        $after = Control @('inspect','--pane',"$pane")
        $after.cols -eq $before.cols -and $after.rows -lt $before.rows -and $after.rows -gt 0
    }
    if (!$bounds.Equals($root.Current.BoundingRectangle)) { throw 'The CPU panel moved the window' }
    Invoke-Button (Wait-Until 'capture' { Find-Element 'Capture from SSH' $button })
    Enter-Digit 0x34 '4'
    Focus-TerminalCanvas
    foreach ($ch in 'canvas'.ToCharArray()) { Post-Key 0x102 ([uint32]$ch) }
    $null = Control @('wait-for-text','--pane',"$pane",'--timeout','10','canvas')
    Enter-Digit 0x32 '42'
    Invoke-Button (Wait-Until 'Home from the CPU draft' {
        Find-Element 'Return to diagnostics overview' $button -Visible
    })
    Invoke-Button (Wait-Until 'reopen CPU flame graph' { Find-Element 'CPU flame graph' $button })
    $null = Wait-Until 'Home preserves the pending PID draft' {
        $field = Find-Element 'Linux process ID' $edit
        $field -and $field.GetCurrentPattern($value).Current.Value -ceq '42'
    }
    Invoke-Button (Wait-ToolbarBack $true)
    $null = Wait-Until 'Back to CPU flame graph' {
        (Find-Element 'Capture from SSH' $button) -and !(Find-Element 'Linux process ID' $edit)
    }
    $null = Wait-ToolbarBack $true
    # WM_APPCOMMAND with FAPPCOMMAND_MOUSE and APPCOMMAND_BROWSER_BACKWARD.
    if (![FixtureMessages]::PostMessage($window, 0x319, [UIntPtr]::Zero, [IntPtr](0x8001 -shl 16))) {
        throw 'Could not post mouse Back to the fixture window'
    }
    $null = Wait-Until 'Back to diagnostics' { Find-Element 'Diagnostics overview panel' }
    Invoke-Button (Wait-ToolbarBack $true)
    $null = Wait-ToolbarBack $false
    if (Find-Element 'Diagnostics overview panel') { throw 'Back did not close the overview' }
} finally {
    Close-FixtureApp $app
}
