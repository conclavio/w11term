param([Parameter(Mandatory)][string]$Gui, [Parameter(Mandatory)][string]$Cli,
      [Parameter(Mandatory)][string]$State)
. (Join-Path $PSScriptRoot 'support/mixed-tab-layout.ps1')
. (Join-Path $PSScriptRoot 'support/analysis.ps1')
. (Join-Path $PSScriptRoot 'support/profile-controls.ps1')
Add-Type -Path (Join-Path $PSScriptRoot 'support/save-dialog.cs')

# The catalog deliberately has a profile at exactly this address. Launch the
# address directly so the draft must use the login without adopting that profile.
$original = [IO.File]::ReadAllText($profiles)
$account = ($original | ConvertFrom-Json).profiles.'palette-ssh'
$endpoint = "$($account.user)@$($account.host):$($account.port)"
$peer = [IO.File]::ReadAllText((Join-Path $State 'fixture-root'))
$store = Join-Path $peer '.config/w11term/dotfiles'
$selector = Join-Path $store 'bash-current'
$previous = [IO.File]::ReadAllText($selector).Trim()
$setup = 'Set up on this SSH account' + [char]0x2026
$dot = ' ' + [char]0xb7 + ' '
$edit = [System.Windows.Automation.ControlType]::Edit
$text = [System.Windows.Automation.ControlType]::Text

function Invoke-SetupButton([string]$Name) {
    $null = Wait-ProfileControl $Name $button -Invoke
}
function Assert-NoStartupChanges {
    foreach ($path in '.bashrc', '.profile', '.zshrc', '.config/fish') {
        if (Test-Path -LiteralPath (Join-Path $peer $path)) { throw "Setup wrote $path before Apply" }
    }
    if ([IO.File]::ReadAllText($selector).Trim() -cne $previous -or
        [IO.Directory]::GetFileSystemEntries($store).Count -ne 2) {
        throw 'Setup changed managed versions before Apply'
    }
}
function Assert-BeforeShellReview([int]$Checks) {
    $trace = [IO.File]::ReadAllLines((Join-Path $peer 'session-channel-trace'))
    if (@($trace -clike 'exec *').Count -ne $Checks -or @($trace -clike 'open *').Count -ne (1 + $Checks)) {
        throw "Expected only the original shell and $Checks explicit login shell checks. Got $trace"
    }
    if ((Read-AnalysisField 'Dotfiles bundle') -or [IO.Directory]::Exists((Join-Path $State 'shell-integration')) -or
        (Find-Element 'Back to profile' $button)) {
        throw 'Choosing a shell prepared a bundle or began SSH review'
    }
    Assert-SetupAccount
    Assert-NoStartupChanges
}
function Assert-SetupAccount([switch]$Resolved) {
    $homeLabel = if ($Resolved) { "SFTP home${dot}/" } else { 'Review on SSH will check the SFTP home on this login.' }
    $null = Wait-Until "verified SSH account with '$homeLabel'" {
        (Find-Element 'Verified SSH host key' $text) -and (Find-Element $account.host_key $text) -and
            (Find-Element $homeLabel $text)
    }
    foreach ($name in 'Remote SFTP home','Dotfiles host-key fingerprint',
            'Tool bundle SFTP home','Tool bundle host-key fingerprint') {
        if (Find-Element $name $edit) { throw "One-time setup exposed an editor for '$name'" }
    }
}
function Assert-FocusedSetup([string]$Section, [string]$Other, [switch]$Resolved) {
    $null = Wait-Until "one-time $Section setup for this endpoint" {
        $expanded = Get-NativeExpander $Section
        $expanded -and $expanded.Current.ExpandCollapseState -eq 'Expanded' -and
            (Find-Element 'SSH setup' $text) -and (Find-Element $endpoint $text) -and
            (Find-Element 'Show full profile' $button) -and (Find-Element 'Close setup' $button)
    }
    Assert-SetupAccount -Resolved:$Resolved
    if (Get-NativeExpanderElement $Other) { throw "One-time $Section setup also showed $Other" }
    foreach ($label in 'Profile name','Save and connect','Connect without saving',
            'Approve dotfiles sync','Disable dotfiles sync','Pin approved dotfile version',
            'Approve tool sync','Disable tool sync','Follow changes to the tool manifest') {
        if (Find-Element $label) { throw "One-time $Section setup exposed '$label'" }
    }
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
function Wait-ShellCheck([string]$Status) {
    $null = Wait-Until "fresh SSH shell status '$Status'" {
        (Find-Element $Status $text -Visible) -and (Find-Element 'Dismiss shell check' $button -Visible)
    }
    if ($Status -cne 'Command history is working' -and (Find-Element 'Command history is working' $text -Visible)) {
        throw 'Shell integration was confirmed before the first completed command'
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
    Run-Palette ('Set up SSH dotfiles' + [char]0x2026) -Enter
    Assert-FocusedSetup 'SSH dotfiles' 'SSH tools'
    Invoke-SetupButton 'Close setup'
    Wait-Focus $remote.id
    Assert-UnboundHistory $remote.id
    Invoke-SetupButton $setup
    Assert-FocusedSetup 'SSH dotfiles' 'SSH tools'
    $reviewBash = 'Review Bash integration' + [char]0x2026
    $null = Wait-Until 'the focused setup reveals Bash review' { Find-Element $reviewBash $button -Visible }
    foreach ($shell in 'Zsh','Fish','Bash') {
        Select-NativeComboItem 'Dotfiles shell' $shell -Close
        $label = "Review $shell integration" + [char]0x2026
        $null = Wait-Until "the primary action follows the selected $shell shell" {
            $review = Find-Element $label $button -Visible
            $review -and $review.Current.IsEnabled
        }
    }
    Assert-BeforeShellReview 0
    $suggestion = "Account default${dot}Fish"
    $reviewFish = 'Review Fish integration' + [char]0x2026
    $shellGate = Join-Path $peer 'hold-login-shell'
    [IO.File]::WriteAllText($shellGate, '')
    try {
        Invoke-SetupButton 'Check login shell'
        $null = Wait-Until 'explicit login shell probe on a separate channel' {
            [IO.File]::Exists((Join-Path $peer 'login-shell-held'))
        }
        $null = Control @('focus-pane', '--pane', "$($remote.id)")
        Wait-Focus $remote.id
    } finally {
        [IO.File]::Delete($shellGate)
    }
    $null = Wait-Until 'login shell response while setup is in the background' {
        [IO.File]::Exists((Join-Path $peer 'login-shell-replied'))
    }
    Wait-Focus $remote.id
    $setupTab = "New${dot}$($account.host):$($account.port)"
    $null = Wait-Until 'return to the existing setup tab after the shell probe' {
        try {
            $item = Find-Element $setupTab ([System.Windows.Automation.ControlType]::TabItem)
            if (!$item) { return }
            $selection = $item.GetCurrentPattern([System.Windows.Automation.SelectionItemPattern]::Pattern)
            if ($selection.Current.IsSelected) { return $true }
            $selection.Select()
        } catch {
            if (!(Test-RetiredNativeProvider $_)) { throw }
        }
    }
    $null = Wait-Until 'the login shell check selects Fish and offers Fish review' {
        try {
            $picker = Find-Element 'Dotfiles shell' ([System.Windows.Automation.ControlType]::ComboBox)
            $review = Find-Element $reviewFish $button
            if (!$picker -or !$review -or !$review.Current.IsEnabled) { return }
            $selected = $picker.GetCurrentPattern([System.Windows.Automation.SelectionPattern]::Pattern).Current.GetSelection()
            $selected.Count -eq 1 -and $selected[0].Current.Name -ceq 'Fish' -and (Find-Element $suggestion $text)
        } catch {
            if (!(Test-RetiredNativeProvider $_)) { throw }
        }
    }
    Assert-BeforeShellReview 1
    Select-NativeComboItem 'Dotfiles shell' 'Bash' -Close
    $null = Wait-Until 'manually choosing Bash clears the Fish suggestion' {
        $review = Find-Element $reviewBash $button
        $review -and $review.Current.IsEnabled -and !(Find-Element $suggestion $text)
    }
    Assert-BeforeShellReview 1

    Invoke-SetupButton $reviewBash
    $bundle = Wait-Until 'Bash review prepares the local starter' {
        $path = Read-AnalysisField 'Dotfiles bundle'
        if ([IO.File]::Exists($path)) { $path }
    }
    $starter = [IO.File]::ReadAllText($bundle)
    if (!($starter | ConvertFrom-Json).bash.Contains(']133;C')) {
        throw 'The Bash starter lacks OSC 133 command markers'
    }
    $null = Wait-Until 'the same click opens SSH review and proposes both startup files' {
        (Find-Element "Active version $previous") -and
            (Find-Element 'This keeps the active managed environment and prompt and updates shell integration. Your local starter stays unchanged.') -and
            (Find-Element 'SFTP home /') -and (Find-Element "Create${dot}/.bashrc") -and
            (Find-Element "Create${dot}/.profile")
    }
    Assert-SetupAccount -Resolved
    $null = Wait-Until 'the pending review explains why setup actions are unavailable' {
        $close = Find-Element 'Close setup' $button
        $full = Find-Element 'Show full profile' $button
        $close -and $full -and !$close.Current.IsEnabled -and !$full.Current.IsEnabled -and
            (Find-Element 'Finish the SSH review before closing setup or opening the full profile.')
    }
    Assert-NoStartupChanges
    Invoke-SetupButton 'Back to profile'
    foreach ($shell in 'Zsh','Bash') {
        Select-NativeComboItem 'Dotfiles shell' $shell -Close
        $label = "Review $shell integration" + [char]0x2026
        $null = Wait-Until "changing to $shell retires the previous starter" {
            $action = Find-Element $label $button
            $action -and $action.Current.IsEnabled -and !(Read-AnalysisField 'Dotfiles bundle')
        }
    }
    Invoke-SetupButton $reviewBash
    $null = Wait-Until 'reviewing Bash again keeps the active settings' {
        (Find-Element "Active version $previous") -and
            (Find-Element 'This keeps the active managed environment and prompt and updates shell integration. Your local starter stays unchanged.')
    }
    Assert-NoStartupChanges
    Invoke-SetupButton 'Apply reviewed dotfiles'
    $null = Wait-Until 'the one-time install applies the Bash starter' {
        Find-Element "Dotfiles applied${dot}5 files changed"
    }
    Assert-FocusedSetup 'SSH dotfiles' 'SSH tools' -Resolved
    $version = [IO.File]::ReadAllText($selector).Trim()
    if ($version -ceq $previous -or [IO.Path]::GetFileNameWithoutExtension($bundle) -ceq "bash-$version") {
        throw 'Apply did not activate a merged version'
    }

    # Save the installed fragments, including the account's previous prompt
    # and environment. The local starter contains only the integration script.
    $installed = Join-Path $store "bash-$version"
    $environment = [IO.File]::ReadAllText((Join-Path $installed 'environment.sh'))
    $prompt = [IO.File]::ReadAllText((Join-Path $installed 'prompt.sh'))
    $saveInstalled = 'Save installed bundle' + [char]0x2026
    $saveTitle = 'Save new dotfiles bundle'
    $destination = Join-Path $State 'Installed Bash bundle.json'
    Invoke-SetupButton $saveInstalled
    $dialog = Wait-OwnedDialog $saveTitle
    $null = Wait-Until 'enter an export filename before cancelling' {
        [FixtureDialog]::SetCommonDialogFilename($dialog, $destination)
    }
    $null = Wait-Until 'cancel the installed bundle picker' { [FixtureDialog]::ClickButton($dialog, 2) }
    $null = Wait-Until 'cancelling keeps the starter and fresh shell available' {
        $open = Find-Element 'Open fresh SSH shell' $button
        $open -and $open.Current.IsEnabled -and !(Find-OwnedDialog $saveTitle) -and
            [FixtureDialog]::SameFile($bundle, (Read-AnalysisField 'Dotfiles bundle'))
    }
    if ([IO.File]::Exists($destination)) { throw 'Cancelling the picker wrote an installed bundle' }
    Invoke-SetupButton $saveInstalled
    Save-ComparisonDialog $saveTitle $destination
    $null = Wait-Until 'setup selects the installed version and still offers a fresh shell' {
        $open = Find-Element 'Open fresh SSH shell' $button
        $open -and $open.Current.IsEnabled -and (Find-Element "Saved dotfile version $version" $text) -and
            (Find-Element 'Saved the installed bundle and selected it in setup. Sync is still off.' $text) -and
            [FixtureDialog]::SameFile($destination, (Read-AnalysisField 'Dotfiles bundle'))
    }
    $saved = [IO.File]::ReadAllText($destination) | ConvertFrom-Json
    if ($saved.version -ne 1 -or $saved.environment -cne $environment -or $saved.bash -cne $prompt -or
        $null -ne $saved.zsh -or $null -ne $saved.fish -or $null -ne $saved.fish_environment) {
        throw 'The exported JSON did not match the installed Bash bundle'
    }
    if ([IO.File]::ReadAllText($bundle) -cne $starter -or [IO.File]::ReadAllText($selector) -cne "$version`n" -or
        [IO.File]::ReadAllText($profiles) -cne $original) {
        throw 'Export changed the starter, the remote selector, or the saved profiles'
    }
    Assert-FocusedSetup 'SSH dotfiles' 'SSH tools' -Resolved

    # Arm the fixture after the original shell started. Release each OSC 133
    # stage only after verifying the previous state, without sending PTY input.
    $promptGate = Join-Path $peer 'hold-shell-output'
    $startGate = "$promptGate-start"
    $finishGate = "$promptGate-finish"
    try {
        foreach ($gate in $promptGate,$startGate,$finishGate) { [IO.File]::WriteAllText($gate, '') }
        Invoke-SetupButton 'Open fresh SSH shell'
        $fresh = Wait-Until 'another shell opens on the original transport' {
            $panes = @(Sessions)
            $child = $panes | Where-Object active
            if ($panes.Count -eq 2 -and $child.visible -and $child.id -ne $remote.id -and
                $child.tab_id -ne $remote.tab_id -and $child.ssh_transport_id -eq $remote.ssh_transport_id) { $child }
        }
        Wait-Text $fresh.id "dotfiles-at-shell:$version"
        Wait-ShellCheck 'Waiting for Bash prompt markers'
        [IO.File]::Delete($promptGate)
        Wait-ShellCheck 'Prompt markers received'
        [IO.File]::Delete($startGate)
        Wait-ShellCheck 'Command start received'
        $null = Control @('focus-pane', '--pane', "$($remote.id)")
        Wait-Focus $remote.id
        $null = Wait-Until 'the original pane does not show the fresh shell check' {
            !(Find-Element 'Dismiss shell check' $button -Visible) -and !(Find-Element 'Command start received' $text -Visible)
        }
        $null = Control @('focus-pane', '--pane', "$($fresh.id)")
        Wait-Focus $fresh.id
        Wait-ShellCheck 'Command start received'
        [IO.File]::Delete($finishGate)
        Wait-ShellCheck 'Command history is working'
    } finally {
        foreach ($gate in $promptGate,$startGate,$finishGate) { [IO.File]::Delete($gate) }
    }
    $history = Control @('list-commands','--pane',"$($fresh.id)")
    if ($history.commands.Count -ne 1 -or $history.commands[0].command -cne 'echo marker-test' -or
        $history.commands[0].exit_code -ne 0 -or !$history.commands[0].output_available) {
        throw 'Fresh shell verification did not match the captured command'
    }
    Invoke-SetupButton 'View history'
    $null = Wait-Until 'the shell check opens the fresh pane history' {
        (Find-Element "Command history${dot}Pane $($fresh.id)" -Visible) -and
            (Find-Element 'Search command history' $edit -Visible) -and
            !(Find-Element 'Dismiss shell check' $button)
    }
    Invoke-SetupButton 'Return to pane'
    Wait-Focus $fresh.id
    Wait-ShellCheck 'Command history is working'
    Invoke-SetupButton 'Dismiss shell check'
    $null = Wait-Until 'the confirmed check can be dismissed' {
        !(Find-Element 'Dismiss shell check' $button) -and !(Find-Element 'Command history is working' $text)
    }
    Wait-Focus $fresh.id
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

    Invoke-SetupButton 'Review shell integration'
    Select-NativeComboItem 'Integration shell' 'Fish' -Close
    $fish = 'Review Fish startup files' + [char]0x2026
    $null = Wait-Until 'the startup action follows the script being inspected' {
        (Find-Element $fish $button -Visible) -and !(Find-Element ('Review Bash startup files' + [char]0x2026) $button)
    }
    Invoke-SetupButton $fish
    Assert-FocusedSetup 'SSH dotfiles' 'SSH tools' -Resolved
    $null = Wait-Until 'the selected Fish script opens its own live startup comparison' {
        $path = Read-AnalysisField 'Dotfiles bundle'
        [IO.File]::Exists($path) -and ([IO.File]::ReadAllText($path) | ConvertFrom-Json).fish -and
            (Find-Element "Create${dot}/.config/fish/config.fish") -and
            (Find-Element 'Apply reviewed dotfiles' $button)
    }
    Invoke-SetupButton 'Back to profile'
    Invoke-SetupButton 'Close setup'
    Invoke-SetupButton 'Discard and close'
    $null = Wait-Until 'the Fish setup closes without installing' {
        !(Find-Element 'Discard and close' $button) -and !(Find-Element 'Close setup' $button)
    }
    if ([IO.Directory]::Exists((Join-Path $peer '.config/fish')) -or
        [IO.File]::Exists((Join-Path $store 'fish-current')) -or
        [IO.File]::ReadAllText($selector).Trim() -cne $version) {
        throw 'The Fish review changed the account without Apply'
    }
    $null = Control @('focus-pane', '--pane', "$($remote.id)")
    Wait-Focus $remote.id
    Run-Palette ('Set up SSH tools' + [char]0x2026) -Enter
    Assert-FocusedSetup 'SSH tools' 'SSH dotfiles'
    $null = Wait-Until 'the focused setup reveals the manifest field' { Find-Element 'Tool bundle manifest' $edit -Visible }
    if (Read-AnalysisField 'Tool bundle manifest') { throw 'Tool setup inherited an existing manifest' }
    $null = Wait-ProfileControl 'Built-in tool options' $button
    $null = Get-NativeMenuAction 'Built-in tool options' 'Download both architectures' -VisibleItem
    Close-NativeMenu 'Download both architectures'
    Invoke-SetupButton 'Review Linux essentials on SSH'
    $manifest = Wait-Until 'the local preset manifest is selected' {
        $path = Read-AnalysisField 'Tool bundle manifest'
        if ([IO.File]::Exists($path)) { $path }
    }
    # Review filters the download plan, while the local file keeps every executable and archive pin.
    $essentials = [IO.File]::ReadAllText((Join-Path $PSScriptRoot '../examples/tool-bundles/essentials.json'))
    if ([IO.File]::ReadAllText($manifest) -cne $essentials) {
        throw 'The selected manifest did not retain the full Linux essentials preset'
    }
    $tools = ($essentials | ConvertFrom-Json).tools
    $rg = $tools | Where-Object name -ceq 'rg'
    $arm = $rg.builds | Where-Object architecture -ceq 'aarch64'
    $null = Wait-Until 'preset review offers the ARM64 build and requires an explicit download' {
        $download = Find-Element 'Download missing Linux builds' $button
        $install = Find-Element 'Install reviewed bundle' $button
        $download -and $download.Current.IsEnabled -and $install -and !$install.Current.IsEnabled -and
            (Find-Element $arm.download.url $text) -and (Find-Element "SHA-256 $($arm.sha256)" $text)
    }
    $labels = Get-NativeTextLabels
    foreach ($build in $tools.builds) {
        if ($build.architecture -cne 'aarch64' -and $labels -ccontains $build.download.url) {
            throw 'The ARM64 host was offered another architecture for download'
        }
    }
    Assert-SetupAccount -Resolved
    if (Test-Path -LiteralPath (Join-Path $peer '.local')) { throw 'Preset review installed remote tools' }
    Invoke-SetupButton 'Back to profile'
    $null = Wait-Until 'the selected preset remains editable after SSH review' {
        $close = Find-Element 'Close setup' $button
        $close -and $close.Current.IsEnabled -and !(Find-Element 'Back to profile' $button) -and
            (Read-AnalysisField 'Tool bundle manifest') -ceq $manifest
    }
    Assert-FocusedSetup 'SSH tools' 'SSH dotfiles' -Resolved
    Invoke-SetupButton 'Close setup'
    $null = Wait-Until 'closing an edited setup asks before discarding the selected manifest' {
        (Find-Element 'Discard and close' $button -Visible) -and (Find-Element 'Resume draft' $button -Visible)
    }
    Click 'Resume draft'
    $null = Wait-Until 'the draft survives dismissal of the close review' {
        !(Find-Element 'Discard and close' $button) -and
            (Read-AnalysisField 'Tool bundle manifest') -ceq $manifest
    }
    Invoke-SetupButton 'Show full profile'
    $null = Wait-Until 'the full profile exposes both connection actions' {
        (Find-Element 'Profile name' $edit) -and (Find-Element 'Save and connect' $button) -and
            (Find-Element 'Connect without saving' $button) -and !(Find-Element 'Show full profile' $button)
    }
    if ((Read-AnalysisField 'Profile name') -cne '' -or
        (Read-AnalysisField 'Host') -cne $account.host -or (Read-AnalysisField 'User') -cne $account.user -or
        (Read-AnalysisField 'Port') -cne "$($account.port)") {
        throw 'The full profile did not preserve the unnamed SSH destination'
    }
    Set-NativeExpansion 'SSH tools' $true
    $null = Wait-Until 'the full profile restores both editable SSH account fields with the verified values' {
        try {
            $homeField = Find-Element 'Tool bundle SFTP home' $edit
            $keyField = Find-Element 'Tool bundle host-key fingerprint' $edit
            if (!$homeField -or !$keyField -or !$homeField.Current.IsEnabled -or !$keyField.Current.IsEnabled) { return }
            $value = [System.Windows.Automation.ValuePattern]::Pattern
            $homeValue = $homeField.GetCurrentPattern($value).Current
            $keyValue = $keyField.GetCurrentPattern($value).Current
            !$homeValue.IsReadOnly -and !$keyValue.IsReadOnly -and
                $homeValue.Value -ceq '/' -and $keyValue.Value -ceq $account.host_key
        } catch {
            if (!(Test-RetiredNativeProvider $_)) { throw }
        }
    }
    $null = Wait-Until 'the manifest still requires sync approval in the full profile' {
        $approve = Find-Element 'Approve tool sync' $button
        $disable = Find-Element 'Disable tool sync' $button
        $approve -and !$approve.Current.IsEnabled -and $disable -and !$disable.Current.IsEnabled
    }
    $null = Wait-CheckBox 'Follow changes to the tool manifest' ([System.Windows.Automation.ToggleState]::Off)
    if ((Read-AnalysisField 'Tool bundle manifest') -cne $manifest) {
        throw 'Opening the full profile lost the selected manifest'
    }
    $cache = Join-Path $env:W11TERM_DATA_DIR 'tools/cache/v1'
    if ([IO.Directory]::Exists($cache) -and [IO.Directory]::GetFiles($cache).Count) {
        throw 'Reviewing a preset downloaded Linux binaries'
    }
    Set-NativeExpansion 'SSH dotfiles' $true
    if (Read-AnalysisField 'Dotfiles bundle') {
        throw 'The full profile inherited the earlier one-time Bash setup'
    }
} finally {
    Close-FixtureApp $app
}
if ([IO.File]::ReadAllText($profiles) -cne $original) { throw 'One-time setup wrote to the profile catalog' }
