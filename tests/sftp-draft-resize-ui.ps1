param([Parameter(Mandatory)][string]$Gui, [Parameter(Mandatory)][string]$Cli,
      [Parameter(Mandatory)][string]$State)
$ErrorActionPreference = 'Stop'
. (Join-Path $PSScriptRoot 'support/native-ui.ps1')
$env:W11TERM_DATA_DIR = Join-Path $State 'data'
$env:W11TERM_SETTINGS_PATH = Join-Path $State 'appearance.json'
$env:W11TERM_TEST_COPY_FILE = Join-Path $State 'clipboard-write'
$profiles = Join-Path $State 'profiles.json'
$fixture = [IO.File]::ReadAllText((Join-Path $State 'fixture-root'))
$wire = Join-Path $fixture 'keyboard-input.bin'
$button = [System.Windows.Automation.ControlType]::Button
$launch = @('--profiles', ('"' + $profiles + '"'), '--profile', 'palette-ssh', '--cols', '120', '--rows', '32')
$app = Start-Process -FilePath $Gui -ArgumentList $launch -WindowStyle Hidden -PassThru -RedirectStandardError (Join-Path $State 'gui.log')
try {
    $window = Wait-InputWindow
    $null = Wait-Until 'fixture control pipe' { Test-Path -LiteralPath (Get-ControlManifestPath $app.Id) }
    $pane = (Control @('list')).sessions[0].id
    $initial = Wait-Until 'the original SSH prompt' {
        $frame = Control @('get-text','--pane',"$pane")
        if ($frame.text.Contains('$')) { $frame }
    }
    # Arm the fixture only after the original OSC 133 A/B pair has been rendered.
    [IO.File]::WriteAllBytes($wire, [byte[]]@())
    Run-Palette 'Open files here'
    $null = Wait-Until 'Files narrows the PTY and the peer redraws the prompt at the new width' {
        $frame = Control @('get-text','--pane',"$pane")
        $frame.cols -lt $initial.cols -and $frame.title -ceq "redrawn-$($frame.cols)"
    }
    Invoke-Button (Wait-Until 'probe in the remote working directory' { Find-Element 'probe.txt' $button })
    Invoke-NativeMenuAction 'Folder navigation' 'Append selected entry' -Submenu 'Command draft'
    $editor = Wait-PickerEditor 'Command draft' 'compose from the selected file'
    $value = $editor.GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern)
    if ($value.Current.Value -cne "ls -ld -- '/draft files/probe.txt'") { throw 'Wrong draft after resize' }
    try {
        $insert = Wait-Until 'the empty redrawn prompt accepts a draft' {
            $action = Find-Element 'Insert draft into prompt' $button
            if ($action -and $action.Current.IsEnabled) { $action }
        }
    } catch {
        $frame = Control @('get-text','--pane',"$pane")
        $action = Find-Element 'Insert draft into prompt' $button
        $changes = Get-Content -LiteralPath (Join-Path $fixture 'redraw-on-resize')
        throw "$_ / Grid $($frame.cols)x$($frame.rows) $($frame.title) / Button $([bool]$action) / Input $((Get-Item -LiteralPath $wire).Length) bytes / PTY redraws $changes / Labels $(Get-NativeTextLabels)"
    }
    if ((Get-Item -LiteralPath $wire).Length) { throw 'The draft reached the peer before Insert' }
    Invoke-Button $insert
    $null = Wait-Until 'the composer closes and SSH echoes the unsubmitted draft' {
        !(Find-Element 'Command draft') -and (Control @('get-text','--pane',"$pane")).text.Contains('probe.txt')
    }
    if (Test-Path -LiteralPath $env:W11TERM_TEST_COPY_FILE) { throw 'Draft insertion changed the clipboard' }
} finally {
    Close-FixtureApp $app
}
