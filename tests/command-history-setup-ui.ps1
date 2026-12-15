param([Parameter(Mandatory)][string]$Gui, [Parameter(Mandatory)][string]$Cli,
      [Parameter(Mandatory)][string]$State)
. (Join-Path $PSScriptRoot 'support/mixed-tab-layout.ps1')

$edit = [System.Windows.Automation.ControlType]::Edit
$tab = [System.Windows.Automation.ControlType]::TabItem
$value = [System.Windows.Automation.ValuePattern]::Pattern
$selection = [System.Windows.Automation.SelectionItemPattern]::Pattern
$setup = 'Set up for this SSH profile' + [char]0x2026
$original = [IO.File]::ReadAllText($profiles)
$account = ($original | ConvertFrom-Json).profiles.'palette-ssh'

function Get-DraftValue([string]$Name) {
    $field = Find-Element $Name $edit
    if ($field) { $field.GetCurrentPattern($value).Current.Value }
}
function Invoke-VisibleButton([string]$Name) {
    $null = Wait-Until "visible and enabled '$Name'" {
        try {
            $control = Find-Element $Name $button -Visible
            if ($control -and $control.Current.IsEnabled) {
                Invoke-Button $control
                return $true
            }
        } catch {
            if (!(Test-RetiredNativeProvider $_)) { throw }
        }
    }
}
function Select-Tab([string]$Name) {
    $null = Wait-Until "select the existing '$Name' tab" {
        try {
            $item = Find-Element $Name $tab
            if (!$item) { return }
            $provider = $item.GetCurrentPattern($selection)
            if ($provider.Current.IsSelected) { return $true }
            $provider.Select()
        } catch {
            if (!(Test-RetiredNativeProvider $_)) { throw }
        }
    }
}

$app = Start-Process -FilePath $Gui -ArgumentList @('--profiles', ('"' + $profiles + '"'), '--profile',
    'palette-ssh','--cols','144','--rows','36') -WindowStyle Hidden -PassThru -RedirectStandardError (Join-Path $State 'gui.log')
try {
    $window = Wait-InputWindow
    $remote = Wait-Until 'original SSH login' { Sessions | Where-Object ssh_transport_id -gt 0 }
    Wait-Text $remote.id 'history-ready'
    Run-Palette 'Command history'
    $null = Wait-Until 'history recognizes the prompt before the first command' {
        Find-Element 'Prompt markers received' -Visible
    }
    $null = Wait-Until 'temporary setup remains available' { Find-Element 'Copy shell integration' $button -Visible }
    Invoke-VisibleButton $setup
    $null = Wait-Until 'profile editor reveals shell setup without manual scrolling' {
        $section = Get-NativeExpander 'SSH dotfiles'
        $section -and $section.Current.ExpandCollapseState -eq 'Expanded' -and
            (Get-DraftValue 'Profile name') -ceq 'palette-ssh' -and
            (Find-Element 'Set up Bash integration' $button -Visible)
    }
    if ((Get-DraftValue 'Dotfiles bundle') -or [IO.Directory]::Exists((Join-Path $State 'shell-integration'))) {
        throw 'Opening setup prepared a local file before the user selected a shell'
    }
    Invoke-VisibleButton 'Set up Bash integration'
    $bundle = Wait-Until 'Bash preset uses the verified server key and SFTP home' {
        $path = Get-DraftValue 'Dotfiles bundle'
        if ([IO.File]::Exists($path) -and (Get-DraftValue 'Remote SFTP home') -ceq '/' -and
            (Get-DraftValue 'Dotfiles host-key fingerprint') -ceq $account.host_key) {
            $path
        }
    }
    $null = Wait-CheckBox 'Pin approved dotfile version' ([System.Windows.Automation.ToggleState]::On)
    if (!([IO.File]::ReadAllText($bundle) | ConvertFrom-Json).bash.Contains(']133;C')) {
        throw 'The Bash bundle lacks OSC 133 command markers'
    }
    $null = Wait-Until 'the preset is still pending approval' {
        $disable = Find-Element 'Disable dotfiles sync' $button
        $disable -and !$disable.Current.IsEnabled -and (Find-Element 'Sync off')
    }

    $manual = '/home/keep-my-edit'
    (Find-Element 'Remote SFTP home' $edit).GetCurrentPattern($value).SetValue($manual)
    $null = Wait-Until 'the unsaved SFTP home edit' { (Get-DraftValue 'Remote SFTP home') -ceq $manual }
    $history = 'History ' + [char]0xb7 + ' ' + $remote.label
    Select-Tab $history
    Invoke-VisibleButton $setup
    $null = Wait-Until 'history reports the unsaved changes without switching tabs' {
        (Find-Element $setup $button -Visible) -and
            (Find-Element 'This profile has unsaved changes. Finish editing it before starting shell setup.' -Visible)
    }
    Select-Tab 'Edit palette-ssh'
    $null = Wait-Until 'the existing draft retains the manual home and chosen bundle' {
        (Get-DraftValue 'Remote SFTP home') -ceq $manual -and (Get-DraftValue 'Dotfiles bundle') -ceq $bundle
    }
    Select-Tab $history
    $null = Wait-Until 'setup is still waiting for the first command' { Find-Element 'Prompt markers received' -Visible }
    $peer = [IO.File]::ReadAllText((Join-Path $State 'fixture-root'))
    [IO.File]::Delete((Join-Path $peer 'hold-shell-output'))
    $null = Wait-Until 'first completed command replaces setup without refreshing' {
        (Find-Element 'Search command history' $edit -Visible) -and !(Find-Element $setup $button)
    }
    if ([IO.File]::ReadAllText($profiles) -cne $original) { throw 'Shell setup wrote to the saved profiles' }
    $remaining = @(Sessions)
    if ($remaining.Count -ne 1 -or $remaining[0].id -ne $remote.id -or
        $remaining[0].ssh_transport_id -ne $remote.ssh_transport_id) {
        throw 'Shell setup changed the original SSH session'
    }
} finally {
    if ($app) { Close-FixtureApp $app }
}
