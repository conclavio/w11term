param([Parameter(Mandatory)][string]$Gui, [Parameter(Mandatory)][string]$Cli,
      [Parameter(Mandatory)][string]$State)
. (Join-Path $PSScriptRoot 'support/mixed-tab-layout.ps1')
$keymap.shortcuts.drop_down = 'F13'
[IO.File]::WriteAllText($env:W11TERM_SETTINGS_PATH, ($keymap | ConvertTo-Json))
Add-Type -Path (Join-Path $PSScriptRoot 'support/window-bounds.cs')

function Wait-Bounds([string]$Expected, [string]$Reason) {
    try {
        $null = Wait-Until $Reason { [WindowBounds]::Read($window) -eq $Expected }
    } catch {
        throw "$Reason expected $Expected, saw $([WindowBounds]::Read($window)). $_"
    }
}

function Open-HeightPicker {
    Run-Palette ('Set drop-down height' + [char]0x2026)
    $field = Wait-PickerEditor 'Drop-down height' 'change the live drop-down height'
    $field.GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern)
}

$app = Start-Process -FilePath $Gui -ArgumentList @('--profiles',('"' + $profiles + '"'),'--profile','palette-ssh','--tab','"Palette PowerShell"') -WindowStyle Hidden -PassThru -RedirectStandardError (Join-Path $State 'gui.log')
try {
    $window = Wait-InputWindow
    $null = Wait-Until 'control pipe' { Test-Path -LiteralPath (Get-ControlManifestPath $app.Id) }
    $remote = (Sessions | Where-Object label -eq 'palette-ssh').id
    $local = (Sessions | Where-Object label -eq 'Palette PowerShell').id
    Wait-Text $remote 'ready'
    Wait-Text $local 'PS '
    Press-Key 0x77
    Wait-Focus $remote
    $normal = [WindowBounds]::Read($window)
    $half = [WindowBounds]::Target($window, 50)
    $full = [WindowBounds]::Target($window, 100)
    Run-Palette 'Enter drop-down mode    F13'
    Wait-Bounds $half 'upper half of monitor work area'
    $placements = Join-Path $env:W11TERM_DATA_DIR 'windows.json'
    $snapshot = [IO.File]::ReadAllText($placements)
    $failed = & $Cli --pid $app.Id resize --pane $remote --cols 91 --rows 25 | ConvertFrom-Json
    if ($LASTEXITCODE -eq 0 -or $failed.ok -or $failed.error -notlike '*drop-down*') {
        throw "Expected an actionable resize refusal, got $($failed.error)"
    }
    $failed = & $Cli --pid $app.Id open --activate --profile 'Palette PowerShell' --cols 97 --rows 31 | ConvertFrom-Json
    if ($LASTEXITCODE -eq 0 -or $failed.ok -or $failed.error -notlike '*drop-down*') {
        throw "Expected a fixed-grid launch refusal, got $($failed.error)"
    }
    Press-Key 0x78
    Wait-Focus $local
    Wait-Bounds $half 'PowerShell stays docked'
    Press-Key 0x7a
    Wait-Bounds $full 'F11 from drop-down'
    Press-Key 0x7a
    Wait-Bounds $half 'F11 restores drop-down'
    Press-Key 0x77
    Wait-Focus $remote
    if ([IO.File]::ReadAllText($placements) -cne $snapshot) {
        throw 'Temporary layouts replaced a saved profile placement'
    }
    Run-Palette 'Exit drop-down mode    F13'
    Wait-Bounds $normal 'restore the original frame'
    $null = [FixtureMessages]::ShowWindowAsync($window, 3)
    $null = Wait-Until 'maximized window' { [WindowBounds]::IsZoomed($window) }
    Press-Key 0x7c
    Wait-Bounds $half 'drop down from maximized'
    Press-Key 0x7c
    $null = Wait-Until 'restored maximization' { [WindowBounds]::IsZoomed($window) }
    $null = [FixtureMessages]::ShowWindowAsync($window, 9)
    Wait-Bounds $normal 'restore after maximized drop-down'

    $height = Open-HeightPicker
    $height.SetValue('5')
    $null = Wait-Until 'partial input explains the range' { Find-Element 'Enter a whole percentage from 25 to 90.' }
    Press-Key 27
    $null = Wait-Until 'cancel height' { !(Find-Element 'Drop-down height') }
    Wait-Bounds $normal 'cancel preserves the original layout'
    $height = Open-HeightPicker
    $height.SetValue('37%')
    $null = Wait-Until 'exact height' { Find-Element '37% of work area' $button -Visible }
    Press-Key 13
    $custom = [WindowBounds]::Target($window, 37)
    Wait-Bounds $custom 'custom height'
    $height = Open-HeightPicker
    $null = Wait-Until 'current height is identified' { Find-Element '37% of work area    Current height' $button -Visible }
    $height.SetValue('50')
    Invoke-PaletteResult '50% of work area    Default'
    Wait-Bounds $half 'apply a preset without leaving drop-down mode'
    Press-Key 0x7c
    Wait-Bounds $normal 'live sizing retains the original frame'
    Wait-Text $remote 'ready'
    Wait-Text $local 'PS '
    if (@(Sessions).Count -ne 2) { throw 'Changing the layout replaced a shell' }
} finally {
    Close-FixtureApp $app
}
