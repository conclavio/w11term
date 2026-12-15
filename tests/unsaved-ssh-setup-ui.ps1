param([Parameter(Mandatory)][string]$Gui, [Parameter(Mandatory)][string]$Cli,
      [Parameter(Mandatory)][string]$State)
. (Join-Path $PSScriptRoot 'support/mixed-tab-layout.ps1')
. (Join-Path $PSScriptRoot 'support/analysis.ps1')
. (Join-Path $PSScriptRoot 'support/profile-controls.ps1')

# The catalog deliberately has a profile at exactly this address. Launch the
# address directly so the draft must use the login without adopting that profile.
$original = [IO.File]::ReadAllText($profiles)
$account = ($original | ConvertFrom-Json).profiles.'palette-ssh'
$endpoint = "$($account.user)@$($account.host):$($account.port)"
$peer = [IO.File]::ReadAllText((Join-Path $State 'fixture-root'))
$setup = 'Set up on this SSH account' + [char]0x2026
$dot = ' ' + [char]0xb7 + ' '

function Invoke-SetupButton([string]$Name) {
    $null = Wait-ProfileControl $Name $button -Invoke
}
function Assert-UnboundHistory([int]$Pane) {
    Run-Palette 'Command history'
    $null = Wait-Until "empty command history for pane $Pane" {
        (Find-Element "Command history${dot}Pane $Pane" -Visible) -and
            (Find-Element 'No command markers yet')
    }
    $null = Wait-ProfileControl $setup $button
    if (Find-Element ('Set up for this SSH profile' + [char]0x2026) $button) {
        throw 'The one-off SSH pane acquired a saved profile'
    }
}

$app = Start-Process -FilePath $Gui -ArgumentList @('ssh', $endpoint, '--auth', 'none',
    '--host-key', $account.host_key, '--profiles', ('"' + $profiles + '"'), '--cols', '144', '--rows', '36') `
    -WindowStyle Hidden -PassThru -RedirectStandardError (Join-Path $State 'gui.log')
try {
    $window = Wait-InputWindow
    $null = Wait-Until 'control pipe' { Test-Path -LiteralPath (Get-ControlManifestPath $app.Id) }
    $remote = Wait-Until 'unbound SSH login' {
        Sessions | Where-Object { $_.active -and $_.label -ceq $endpoint -and $_.ssh_transport_id }
    }
    Wait-Text $remote.id 'dotfiles-at-shell:absent'
    Assert-UnboundHistory $remote.id
    Invoke-SetupButton $setup
    $null = Wait-Until 'the new draft reveals the Bash starter' {
        $section = Get-NativeExpander 'SSH dotfiles'
        $section -and $section.Current.ExpandCollapseState -eq 'Expanded' -and
            (Find-Element 'Set up Bash integration' $button -Visible)
    }
    if ((Read-AnalysisField 'Profile name') -cne '' -or
        (Read-AnalysisField 'Host') -cne $account.host -or (Read-AnalysisField 'User') -cne $account.user -or
        (Read-AnalysisField 'Port') -cne "$($account.port)") {
        throw 'The new draft did not preserve the unnamed SSH destination'
    }
    if ((Read-AnalysisField 'Dotfiles bundle') -or [IO.Directory]::Exists((Join-Path $State 'shell-integration'))) {
        throw 'Opening setup prepared a bundle before the shell was chosen'
    }

    Invoke-SetupButton 'Set up Bash integration'
    $bundle = Wait-Until 'the starter uses the connected account and SFTP home' {
        $path = Read-AnalysisField 'Dotfiles bundle'
        if ([IO.File]::Exists($path) -and (Read-AnalysisField 'Remote SFTP home') -ceq '/' -and
            (Read-AnalysisField 'Dotfiles host-key fingerprint') -ceq $account.host_key) { $path }
    }
    $null = Wait-CheckBox 'Pin approved dotfile version' ([System.Windows.Automation.ToggleState]::On)
    if (!([IO.File]::ReadAllText($bundle) | ConvertFrom-Json).bash.Contains(']133;C')) {
        throw 'The Bash starter lacks OSC 133 command markers'
    }
    Invoke-SetupButton 'Review on connected SSH'
    $null = Wait-Until 'SSH review proposes both startup files' {
        (Find-Element 'SFTP home /') -and (Find-Element "Create${dot}/.bashrc") -and
            (Find-Element "Create${dot}/.profile")
    }
    foreach ($path in '.bashrc', '.profile', '.config') {
        if (Test-Path -LiteralPath (Join-Path $peer $path)) { throw "Review wrote $path before Apply" }
    }
    Invoke-SetupButton 'Apply reviewed dotfiles'
    $null = Wait-Until 'the one-time install leaves profile sync off' {
        $disable = Find-Element 'Disable dotfiles sync' $button
        (Find-Element "Dotfiles applied${dot}5 files changed") -and
            $disable -and !$disable.Current.IsEnabled -and (Find-Element 'Sync off')
    }
    $version = [IO.File]::ReadAllText((Join-Path $peer '.config/w11term/dotfiles/bash-current')).Trim()
    if ([IO.Path]::GetFileNameWithoutExtension($bundle) -cne "bash-$version") {
        throw 'Apply did not activate the selected Bash starter'
    }

    Invoke-SetupButton 'Open fresh SSH shell'
    $fresh = Wait-Until 'another shell opens on the original transport' {
        $panes = @(Sessions)
        $child = $panes | Where-Object active
        if ($panes.Count -eq 2 -and $child.visible -and $child.id -ne $remote.id -and
            $child.tab_id -ne $remote.tab_id -and $child.ssh_transport_id -eq $remote.ssh_transport_id) { $child }
    }
    Wait-Text $fresh.id "dotfiles-at-shell:$version"
    Wait-Text $remote.id 'dotfiles-at-shell:absent'
    $null = Control @('focus-pane', '--pane', "$($remote.id)")
    Wait-Focus $remote.id
    Assert-UnboundHistory $remote.id
    $source = Sessions | Where-Object id -eq $remote.id
    if ($source.label -cne $endpoint -or $source.tab_id -ne $remote.tab_id -or
        $source.ssh_transport_id -ne $remote.ssh_transport_id -or
        $source.connection_generation -ne $remote.connection_generation) {
        throw 'One-time setup changed the original SSH pane'
    }

    Invoke-SetupButton 'Return to pane'
    Wait-Focus $remote.id
    Run-Palette ('Set up SSH tools' + [char]0x2026) -Enter
    $null = Wait-Until 'the unbound pane also offers SSH tool setup through the palette' {
        $section = Get-NativeExpander 'SSH tools'
        $section -and $section.Current.ExpandCollapseState -eq 'Expanded' -and
            (Find-Element 'Tool bundle manifest' $edit -Visible)
    }
    Set-NativeExpansion 'SSH dotfiles' $true
    if ((Read-AnalysisField 'Profile name') -or (Read-AnalysisField 'Tool bundle manifest') -or
        (Read-AnalysisField 'Dotfiles bundle')) {
        throw 'Tool setup inherited another draft or profile'
    }
} finally {
    Close-FixtureApp $app
}
if ([IO.File]::ReadAllText($profiles) -cne $original) { throw 'One-time setup wrote to the profile catalog' }
