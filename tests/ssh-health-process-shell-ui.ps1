param([Parameter(Mandatory)][string]$Gui, [Parameter(Mandatory)][string]$Cli,
      [Parameter(Mandatory)][string]$State)
. (Join-Path $PSScriptRoot 'support/mixed-tab-layout.ps1')
. (Join-Path $PSScriptRoot 'support/analysis.ps1')
. (Join-Path $PSScriptRoot 'support/directory-actions.ps1')

$fixture = [IO.File]::ReadAllText((Join-Path $State 'fixture-root'))
$shellAction = 'Open shell in working directory'
$filesAction = 'Open working directory in Files'
$executableAction = 'Show executable in Files'
$target = Join-Path $fixture 'process-executable-target'

function Test-InspectorShell([string]$Executable, [string]$Back, [string]$Marker) {
    $null = Wait-Until "verified directory for $Executable" {
        (Find-Element $Executable) -and (Find-Element '/work area') -and
            (Find-Element $filesAction $button) -and (Find-Element $shellAction $button).Current.IsEnabled
    }
    $null = Assert-ProcessToolRow
    [IO.File]::WriteAllText($target, $Executable)
    Click $executableAction
    $name = $Executable.Split('/')[-1]
    $null = Wait-Until "SFTP selects $Executable without previewing it" {
        $actions = Find-Element 'Selected entry actions' $button
        (Find-Element '/usr/bin') -and (Find-Element $name $button) -and
            $actions -and $actions.Current.IsEnabled -and !(Find-Element $Back $button)
    }
    Click 'Go back in active view'
    $null = Wait-Until "Back restores $Executable to its inspector" {
        (Find-Element $Executable) -and (Find-Element $Back $button) -and
            (Find-Element $executableAction $button) -and !(Find-Element 'Close files' $button)
    }
    $original = Sessions | Where-Object active
    Click $shellAction
    $child = Wait-DirectoryChild $original 2 'right'
    Wait-Text $child.id 'workspace-command-started'
    Wait-Focus $child.id
    Send-Remote $child.id $Marker
    $null = Wait-Until "same inspector on the new shell for $Executable" {
        (Find-Element $Executable) -and (Find-Element $Back $button) -and
            (Find-Element $shellAction $button).Current.IsEnabled -and !(Find-Element 'Close files' $button)
    }
    $null = Control @('close-pane','--pane',"$($child.id)")
    Wait-Focus $original.id
    Click $Back
}

$app = Start-Process -FilePath $Gui -ArgumentList @('--profiles',('"' + $profiles + '"'),'--profile','palette-ssh','--cols','150','--rows','40') -WindowStyle Hidden -PassThru -RedirectStandardError (Join-Path $State 'gui.log')
try {
    $window = Wait-InputWindow
    $null = Wait-Until 'control pipe' { Test-Path -LiteralPath (Get-ControlManifestPath $app.Id) }
    $source = (Sessions).id
    Wait-Text $source 'ready'
    # The shell reports another folder. Neither split should use it.
    $null = Control @('send-text','--pane',"$source",'--no-paste','report-current')
    Wait-Text $source 'current-reported'
    Run-Palette 'SSH Health'
    Click 'Processes'
    Click 'Inspect PID 42'
    $null = Wait-Until 'a working directory in another filesystem cannot be opened' {
        (Find-Element '/work area') -and !(Find-Element $filesAction $button) -and
            !(Find-Element $shellAction $button)
    }
    [IO.File]::WriteAllText($target, '/usr/bin/different')
    Click $executableAction
    $null = Wait-Until 'a changed executable cannot select a different binary' {
        (Get-NativeTextLabels | Where-Object { $_.Contains('The executable changed') }) -and
            (Find-Element 'Back to processes' $button) -and !(Find-Element 'Close files' $button)
    }
    [IO.File]::WriteAllText((Join-Path $fixture 'process-details-mode'), 'same-directory')
    Click 'Refresh process details'
    Test-InspectorShell '/usr/bin/worker' 'Back to processes' 'process-live'

    Click 'Systemd services'
    Click 'Inspect service worker@demo.service'
    Click 'Inspect main process'
    $null = Wait-Until 'a changed service invocation cannot launch a shell' {
        (Get-NativeTextLabels | Where-Object { $_.Contains('The service main process changed') }) -and
            !(Find-Element $filesAction $button) -and !(Find-Element $shellAction $button)
    }
    [IO.File]::WriteAllText((Join-Path $fixture 'service-main-process-mode'), 'ok')
    Click 'Refresh main process'
    Test-InspectorShell '/usr/bin/service-worker' 'Back to service details' 'service-live'
    Wait-Focus $source
    Send-Remote $source 'parent-live'
    if ((Control @('get-text','--pane',"$source")).text.Contains('workspace-command-started')) {
        throw 'A split replaced the original shell'
    }
} finally {
    Close-FixtureApp $app
}
