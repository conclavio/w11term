[CmdletBinding()]
param([Parameter(Mandatory)][string]$Gui, [Parameter(Mandatory)][string]$Cli,
      [Parameter(Mandatory)][string]$State)
. (Join-Path $PSScriptRoot 'support/mixed-tab-layout.ps1')
. (Join-Path $PSScriptRoot 'support/profile-controls.ps1')

$dot = ' ' + [char]0xb7 + ' '
$updatedLabel = "Dotfiles at login${dot}Bash${dot}Updated"
$skippedLabel = "Dotfiles at login${dot}Bash${dot}Skipped"
$bundle = (Get-Content -Raw -LiteralPath $profiles | ConvertFrom-Json).profiles.'palette-ssh'.dotfiles.bundle

function Assert-DotfileSetup([uint64]$PaneId, [uint64]$Generation, [string]$Expected) {
    $status = (Control @('inspect','--pane',"$PaneId")).ssh_setup
    if ($status.connection_generation -ne $Generation -or $status.dotfiles.status -cne $Expected -or
        $status.PSObject.Properties['tools'] -or $status.dotfiles.PSObject.Properties['detail'] -or
        !$status.shell_markers) {
        throw 'Expected only the current SSH login dotfiles status and shell marker state in inspect.'
    }
}

function Click([string]$Name) {
    $search = @{ scroll = $null }
    Invoke-Button (Wait-Until "visible and enabled '$Name'" {
        $control = Find-Element $Name $button
        if ($control -and $control.Current.IsEnabled) {
            if (!$control.Current.IsOffscreen) { return $control }
            Move-NativeControlIntoView $control $search
        }
    })
}

$app = Start-Process -FilePath $Gui -ArgumentList @('--profiles',('"' + $profiles + '"'),'--profile','"Palette PowerShell"') -WindowStyle Hidden -PassThru -RedirectStandardError (Join-Path $State 'gui.log')
try {
    $window = Wait-InputWindow
    $localPane = (Sessions | Where-Object label -eq 'Palette PowerShell').id
    Wait-Text $localPane 'PS '
    if ((Control @('inspect','--pane',"$localPane")).PSObject.Properties['ssh_setup']) {
        throw 'Local PowerShell unexpectedly returned SSH setup details'
    }
    $pane = (Control @('open','--profile','palette-ssh','--activate')).pane
    Wait-Focus $pane
    $generation = (Control @('wait-ssh-connected','--pane',"$pane",'--timeout','15')).connection_generation
    Assert-DotfileSetup $pane $generation 'updated'
    Run-Palette 'SSH setup status'
    $null = Wait-Until 'login results and live command markers are independent' {
        (Find-Element "Pane $pane${dot}Login $generation") -and (Find-Element $updatedLabel) -and
            (Find-Element 'No command markers yet') -and
            (Find-Element 'No tool sync recorded for this login') -and
            !(Find-Element 'Command history is working')
    }
    $null = Control @('focus-pane','--pane',"$localPane")
    Wait-Focus $localPane
    $null = Wait-Until 'SSH setup never shows the previous account in PowerShell' {
        (Find-Element 'Select a connected SSH pane to see its setup status.') -and
            !(Find-Element $updatedLabel) -and !(Find-Element 'View command history')
    }
    $null = Control @('focus-pane','--pane',"$pane")
    Wait-Focus $pane
    $null = Wait-Until 'return to the same SSH login' { Find-Element $updatedLabel }
    Click 'Back to command reference'
    $null = Wait-Until 'updated login result in command reference' { Find-Element $updatedLabel }
    Click 'Apply SSH dotfiles'
    $null = Wait-Until 'updated login result in dotfile installer' { Find-Element $updatedLabel }

    [IO.File]::WriteAllText($bundle, '{')
    $null = Control @('send-text','--pane',"$pane",'--connection-generation',"$generation",'--no-paste','--base64','BA==')
    $connected = Control @('wait-ssh-connected','--pane',"$pane",'--after-generation',"$generation",'--timeout','15')
    Assert-DotfileSetup $pane $connected.connection_generation 'skipped'
    $null = Wait-Until 'installer opened on the prior connection no longer shows a login result' {
        (Find-Element 'Return to the original SSH connection, or reopen this panel after reconnecting') -and
            !(Find-Element $updatedLabel) -and !(Find-Element $skippedLabel)
    }
    Click 'Back to command reference'
    $null = Wait-Until 'skipped login result on the reconnected pane' { Find-Element $skippedLabel }
    $null = Wait-ProfileControl 'SSH setup status' ([System.Windows.Automation.ControlType]::Hyperlink) -Invoke
    $null = Wait-Until 'the status view shows the new failure without opening the installer' {
        (Find-Element "Pane $pane${dot}Login $($connected.connection_generation)") -and
            (Find-Element $skippedLabel) -and !(Find-Element $updatedLabel) -and
            (Get-NativeTextLabels | Where-Object { $_.Contains('Reading the dotfiles bundle JSON') })
    }
    Click 'Back to command reference'
    Click 'Apply SSH dotfiles'
    $null = Wait-Until 'installer explains why login sync was skipped' {
        (Find-Element $skippedLabel) -and
            (Get-NativeTextLabels | Where-Object { $_.Contains('Reading the dotfiles bundle JSON') })
    }

    $reports = (Control @('events','--pane',"$pane",'--kind','dotfiles-sync')).journal.events
    if ($reports.Count -ne 2 -or $reports[0].data.status -cne 'updated' -or
        $reports[0].data.generation -ne $generation -or $reports[1].data.status -cne 'skipped' -or
        $reports[1].data.generation -ne $connected.connection_generation) {
        throw 'The dotfiles event journal did not preserve the two connection outcomes'
    }
    Click 'Back to command reference'
    $null = Control @('focus-pane','--pane',"$localPane")
    Wait-Focus $localPane
    $null = Wait-Until 'local PowerShell has no SSH dotfile result' {
        (Find-Element 'Search command reference') -and !(Find-Element $updatedLabel) -and !(Find-Element $skippedLabel)
    }
} finally {
    if ($app) { Close-FixtureApp $app }
}
