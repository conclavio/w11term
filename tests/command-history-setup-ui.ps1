param([Parameter(Mandatory)][string]$Gui, [Parameter(Mandatory)][string]$Cli,
      [Parameter(Mandatory)][string]$State)
. (Join-Path $PSScriptRoot 'support/mixed-tab-layout.ps1')
. (Join-Path $PSScriptRoot 'support/analysis.ps1')
. (Join-Path $PSScriptRoot 'support/profile-controls.ps1')

$edit = [System.Windows.Automation.ControlType]::Edit
$tab = [System.Windows.Automation.ControlType]::TabItem
$value = [System.Windows.Automation.ValuePattern]::Pattern
$selection = [System.Windows.Automation.SelectionItemPattern]::Pattern
$setup = 'Set up for this SSH profile' + [char]0x2026
$historySetup = 'Set up command history' + [char]0x2026
$preview = 'OpenRouter request preview'
$edited = 'Local edit retained while setting up command history'
$original = [IO.File]::ReadAllText($profiles)
$account = ($original | ConvertFrom-Json).profiles.'palette-ssh'

function Get-DraftValue([string]$Name) {
    $field = Find-Element $Name $edit
    if ($field) { $field.GetCurrentPattern($value).Current.Value }
}
function Invoke-VisibleButton([string]$Name, [switch]$Scroll) {
    $search = @{ scroll = $null }
    $null = Wait-Until "visible and enabled '$Name'" {
        try {
            $control = Find-Element $Name $button -Visible:(!$Scroll)
            if ($control -and $control.Current.IsEnabled) {
                if ($Scroll -and $control.Current.IsOffscreen) {
                    Move-NativeControlIntoView $control $search
                    return
                }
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
function Test-ProfileSelected {
    try {
        $item = Find-Element 'Edit palette-ssh' $tab
        $item -and $item.GetCurrentPattern($selection).Current.IsSelected
    } catch {
        if (!(Test-RetiredNativeProvider $_)) { throw }
    }
}
function Wait-ShellDraft([string]$ExpectedHome, [switch]$ReviewOpen) {
    $null = Wait-Until "unsaved shell setup with home '$ExpectedHome' and review open=$ReviewOpen" {
        try {
            $disable = Find-Element 'Disable dotfiles sync' $button
            $reviewing = [bool](Find-Element 'Back to profile' $button -Visible)
            (Test-ProfileSelected) -and $reviewing -eq $ReviewOpen.IsPresent -and
                $disable -and !$disable.Current.IsEnabled -and (Find-Element 'Sync off') -and
                (Get-DraftValue 'Remote SFTP home') -ceq $ExpectedHome -and
                (Get-DraftValue 'Dotfiles bundle') -ceq $bundle -and
                (Get-DraftValue 'Dotfiles host-key fingerprint') -ceq $account.host_key
        } catch {
            if (!(Test-RetiredNativeProvider $_)) { throw }
        }
    }
    $null = Wait-CheckBox 'Pin approved dotfile version' ([System.Windows.Automation.ToggleState]::On)
}
function Assert-NoStartupChanges {
    foreach ($path in '.bashrc', '.profile', '.config') {
        if (Test-Path -LiteralPath (Join-Path $peer $path)) { throw "Review wrote $path before Apply" }
    }
}

# In a UI smoke build any accidental provider connection would queue here.
$listener = [Net.Sockets.TcpListener]::new([Net.IPAddress]::Loopback, 0)
$listener.Start()
try {
    $env:W11TERM_OPENROUTER_FIXTURE_PORT = "$($listener.LocalEndpoint.Port)"
    $env:W11TERM_TEST_COPY_FILE = Join-Path $State 'history-setup-copy.txt'
    $app = Start-Process -FilePath $Gui -ArgumentList @('--profiles', ('"' + $profiles + '"'), '--profile',
        'palette-ssh','--cols','144','--rows','36') -WindowStyle Hidden -PassThru -RedirectStandardError (Join-Path $State 'gui.log')
    $window = Wait-InputWindow
    $remote = Wait-Until 'original SSH login' { Sessions | Where-Object ssh_transport_id -gt 0 }
    Wait-Text $remote.id 'history-ready'
    Wait-Text $remote.id 'dotfiles-at-shell:absent'
    Run-Palette 'Explain visible pane with OpenRouter' -Enter
    $null = Wait-Until 'editable local analysis of the SSH viewport' {
        $field = Find-Element $preview $edit
        $field -and $field.Current.IsEnabled -and $field.GetCurrentPattern($value).Current.Value.Contains('history-ready')
    }
    if (Find-Element 'Hide model settings' $button) { Click 'Hide model settings' }
    Set-Field $preview $edited
    if (Find-Element 'Last command output' $button) { throw 'An empty SSH pane offered a last command' }
    $heading = 'Command history ' + [char]0xb7 + ' Pane ' + $remote.id
    Invoke-VisibleButton $historySetup
    $null = Wait-Until 'analysis opens history for the original pane' { Find-Element $heading -Visible }
    Invoke-VisibleButton 'Back to analysis'
    $null = Wait-Until 'returning from setup restores the local edit and source choice' {
        (Find-Element $historySetup $button -Visible) -and (Get-DraftValue $preview) -ceq $edited
    }
    Invoke-VisibleButton $historySetup
    $null = Wait-Until 'history recognizes the prompt before the first command' {
        (Find-Element $heading -Visible) -and (Find-Element 'Prompt markers received' -Visible)
    }
    $null = Wait-Until 'temporary setup remains available' { Find-Element 'Copy shell integration' $button -Visible }
    Invoke-VisibleButton 'Review shell integration'
    $null = Wait-Until 'the integration review defaults to Bash' {
        (Find-Element 'Bash shell integration' -Visible) -and (Find-Element 'Shell integration script')
    }
    Invoke-VisibleButton 'Back to setup' -Scroll
    $null = Wait-Until 'cancel returns to the empty history setup' { Find-Element 'Review shell integration' $button -Visible }
    if ([IO.File]::Exists($env:W11TERM_TEST_COPY_FILE)) { throw 'Cancelling setup copied a script' }

    Invoke-VisibleButton 'Review shell integration'
    Select-NativeComboItem 'Integration shell' 'Fish' -Close
    $null = Wait-Until 'the integration preview switches to Fish' {
        (Find-Element 'Fish shell integration' -Visible) -and (Find-Element 'Shell integration script') -and
            (Find-Element ('Review Fish startup files' + [char]0x2026) $button -Visible)
    }
    if ([IO.File]::Exists($env:W11TERM_TEST_COPY_FILE)) { throw 'Selecting Fish copied a script before confirmation' }
    Invoke-VisibleButton 'Copy and return to pane' -Scroll
    Wait-Focus $remote.id
    $parts = foreach ($file in 'fish-directory.fish','fish-integration.fish') {
        [IO.File]::ReadAllText((Join-Path $PSScriptRoot "../src/app/$file"))
    }
    $fish = ($parts -join [char]10).TrimEnd()
    $null = Wait-Until 'the clipboard contains exactly the reviewed Fish setup' {
        [string]::Equals((Read-ClipboardFixture), $fish, [StringComparison]::Ordinal)
    }
    $history = 'History ' + [char]0xb7 + ' ' + $remote.label
    Select-Tab $history
    Invoke-VisibleButton $setup -Scroll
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
    $peer = [IO.File]::ReadAllText((Join-Path $State 'fixture-root'))
    $null = Wait-ProfileControl 'Review on connected SSH' $button -Invoke
    $null = Wait-Until 'review blocks a mismatched SFTP home beside the profile' {
        (Test-ProfileSelected) -and (Find-Element 'SFTP home differs from the profile. Check the home directory before applying.')
    }
    $apply = Find-Element 'Apply reviewed dotfiles' $button
    if ($apply -and $apply.Current.IsEnabled) { throw 'The wrong SFTP home allowed Apply' }
    Assert-NoStartupChanges
    Wait-ShellDraft $manual -ReviewOpen

    Set-Field 'Remote SFTP home' ''
    Set-Field 'Dotfiles host-key fingerprint' ''
    if ((Read-AnalysisField 'Remote SFTP home') -cne '' -or (Read-AnalysisField 'Dotfiles host-key fingerprint') -cne '') {
        throw 'Expected both account fields to be blank before review'
    }
    $null = Wait-ProfileControl 'Review on connected SSH' $button -Invoke
    $dot = ' ' + [char]0xb7 + ' '
    $null = Wait-Until 'review shows the proposed Bash startup changes without leaving the draft' {
        $apply = Find-Element 'Apply reviewed dotfiles' $button -Visible
        $apply -and $apply.Current.IsEnabled -and (Test-ProfileSelected) -and
            (Find-Element 'SFTP home /') -and (Find-Element "Create${dot}/.bashrc") -and
            (Find-Element "Create${dot}/.profile")
    }
    Wait-ShellDraft '/' -ReviewOpen
    Assert-NoStartupChanges
    Invoke-VisibleButton 'Back to profile'
    Wait-ShellDraft '/'
    $null = Wait-ProfileControl 'Review on connected SSH' $button -Invoke
    Invoke-VisibleButton 'Apply reviewed dotfiles'
    $null = Wait-Until 'the explicit Apply updates the remote Bash hooks and managed bundle' {
        Find-Element "Dotfiles applied${dot}5 files changed"
    }
    $version = [IO.File]::ReadAllText((Join-Path $peer '.config/w11term/dotfiles/bash-current')).Trim()
    if ([IO.Path]::GetFileNameWithoutExtension($bundle) -cne "bash-$version") {
        throw 'Apply did not activate the reviewed Bash version'
    }
    # The first shell reserved its deferred output before showing the prompt.
    # Keep its gate closed and give the second shell independent, marker-free output.
    [IO.File]::WriteAllText((Join-Path $peer 'copy-history.vt'), "fresh-shell-ready`r`n")
    [IO.File]::WriteAllText((Join-Path $peer 'deferred-output.vt'), "fresh-shell-released`r`n")
    Invoke-VisibleButton 'Open fresh SSH shell' -Scroll
    $fresh = Wait-Until 'a new SSH tab is active and connected' {
        $panes = @(Sessions)
        $child = $panes | Where-Object active
        if ($panes.Count -eq 2 -and $child.visible -and $child.id -ne $remote.id -and
            $child.tab_id -ne $remote.tab_id -and $child.ssh_transport_id) { $child }
    }
    if ($fresh.ssh_transport_id -ne $remote.ssh_transport_id) { throw 'Fresh shell started another login' }
    Wait-Text $fresh.id 'fresh-shell-ready'
    Wait-Text $fresh.id "dotfiles-at-shell:$version"
    Wait-Text $remote.id 'history-ready'
    Select-Tab 'Edit palette-ssh'
    Wait-ShellDraft '/'

    Select-Tab $history
    $null = Wait-Until 'setup is still waiting for the first command' { Find-Element 'Prompt markers received' -Visible }
    [IO.File]::Delete((Join-Path $peer 'hold-shell-output'))
    $null = Wait-Until 'first completed command replaces setup without refreshing' {
        (Find-Element 'Search command history' $edit -Visible) -and !(Find-Element $setup $button)
    }
    Select-Tab 'OpenRouter assistance'
    $null = Wait-Until 'the new command becomes available without replacing the edited viewport' {
        $last = Find-Element 'Last command output' $button -Visible
        $last -and $last.Current.IsEnabled -and !(Find-Element $historySetup $button) -and
            (Get-DraftValue $preview) -ceq $edited
    }
    if ($listener.Pending()) { throw 'Local shell setup contacted the OpenRouter fixture' }
    if ([IO.File]::ReadAllText($profiles) -cne $original) { throw 'Shell setup wrote to the saved profiles' }
    $remaining = @(Sessions)
    if ($remaining.Count -ne 2) { throw 'Expected the original and fresh SSH shells' }
    foreach ($expected in $remote,$fresh) {
        $pane = $remaining | Where-Object id -eq $expected.id
        if (!$pane -or $pane.tab_id -ne $expected.tab_id -or $pane.ssh_transport_id -ne $remote.ssh_transport_id) {
            throw "Shell setup changed SSH pane $($expected.id)"
        }
    }
} finally {
    try { if ($app) { Close-FixtureApp $app } } finally { $listener.Stop() }
}
