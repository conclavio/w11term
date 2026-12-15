param([Parameter(Mandatory)][string]$Gui, [Parameter(Mandatory)][string]$Cli,
      [Parameter(Mandatory)][string]$State)
. (Join-Path $PSScriptRoot 'support/mixed-tab-layout.ps1')
. (Join-Path $PSScriptRoot 'support/analysis.ps1')
. (Join-Path $PSScriptRoot 'support/profile-controls.ps1')

$edit = [System.Windows.Automation.ControlType]::Edit
$tab = [System.Windows.Automation.ControlType]::TabItem
$selection = [System.Windows.Automation.SelectionItemPattern]::Pattern
$value = [System.Windows.Automation.ValuePattern]::Pattern
$dot = ' ' + [char]0xb7 + ' '
$manifest = Join-Path $State 'fleet.json'
$peer = [IO.File]::ReadAllText((Join-Path $State 'fixture-root'))
$fishDirectory = 'xdg settings/fish'
$fishStartup = Join-Path $peer "$fishDirectory/config.fish"
$original = [IO.File]::ReadAllText($profiles)
$account = ($original | ConvertFrom-Json).profiles.'palette-ssh'
$env:W11TERM_TEST_COPY_FILE = Join-Path $State 'tool-review-copy.txt'

function Invoke-ToolButton([string]$Name) {
    $null = Wait-ProfileControl $Name $button -Invoke
}
function File-Sha256([string]$Path) {
    $sha = [Security.Cryptography.SHA256]::Create()
    try {
        [BitConverter]::ToString($sha.ComputeHash([IO.File]::ReadAllBytes($Path))).Replace('-', '').ToLowerInvariant()
    } finally { $sha.Dispose() }
}
function Wait-ToolSyncApproval([string]$Digest = '') {
    $ready = [bool]$Digest
    $label = if ($ready) { "Reviewed manifest SHA-256 $Digest" } else {
        'Choose Review locally to check the manifest for sync, or finish a ready plan with Review on SSH.'
    }
    $null = Wait-Until "tool sync approval enabled=$ready with '$label'" {
        try {
            $approve = Find-Element 'Approve tool sync' $button
            $disable = Find-Element 'Disable tool sync' $button
            $approve -and $approve.Current.IsEnabled -eq $ready -and
                $disable -and !$disable.Current.IsEnabled -and (Find-Element $label)
        } catch {
            if (!(Test-RetiredNativeProvider $_)) { throw }
        }
    }
}
function Assert-ToolDraft([string]$ExpectedHome, [switch]$ReviewOpen, [string]$ExpectedManifest = $manifest) {
    $null = Wait-Until "unsaved tools draft with review open=$ReviewOpen" {
        try {
            $item = Find-Element 'Edit palette-ssh' $tab
            $disable = Find-Element 'Disable tool sync' $button
            $reviewing = [bool](Find-Element 'Back to profile' $button)
            $item -and $item.GetCurrentPattern($selection).Current.IsSelected -and
                $disable -and !$disable.Current.IsEnabled -and $reviewing -eq $ReviewOpen.IsPresent
        } catch {
            if (!(Test-RetiredNativeProvider $_)) { throw }
        }
    }
    if ((Read-AnalysisField 'Tool bundle manifest') -cne $ExpectedManifest -or
        (Read-AnalysisField 'Tool bundle SFTP home') -cne $ExpectedHome -or
        (Read-AnalysisField 'Tool bundle host-key fingerprint') -cne $account.host_key) {
        throw 'The SSH tool draft lost its manifest, home or verified host key'
    }
    if ([IO.File]::ReadAllText($profiles) -cne $original) { throw 'One-time install saved the profile' }
}
function Assert-NoToolWrites {
    if (Find-Element 'Open fresh SSH shell' $button) { throw 'A fresh shell was offered before installation' }
    foreach ($path in '.local', '.bashrc', '.profile', '.config', 'home/keep-my-edit', "$fishDirectory/config.fish") {
        if (Test-Path -LiteralPath (Join-Path $peer $path)) { throw "Review wrote $path before Install" }
    }
}
function Test-DownloadCancelled {
    $install = Find-Element 'Install reviewed bundle' $button
    (!$install -or !$install.Current.IsEnabled) -and
        (Find-Element 'Download cancelled. Verified builds stay in the Windows cache.')
}
function Cancel-ToolDownload([string]$Action, [uint64]$Pane) {
    $gate = Join-Path $peer 'hold-utility-probe'
    $held = Join-Path $peer 'utility-probe-held'
    $checking = 'Checking the full bundle on SSH' + [char]0x2026
    [IO.File]::WriteAllText($gate, '')
    try {
        Invoke-ToolButton $Action
        $null = Wait-Until 'the host review is waiting and download can still be cancelled' {
            if (![IO.File]::Exists($held)) { return }
            $cancel = Find-Element 'Cancel tool download' $button
            $cancel -and $cancel.Current.IsEnabled -and (Find-Element $checking -Visible)
        } -TimeoutSeconds 5
        Invoke-ToolButton 'Cancel tool download'
        $null = Wait-Until 'cancellation clears the plan before the SSH reply' { Test-DownloadCancelled }
    } finally {
        [IO.File]::Delete($gate)
    }
    # This pane's SFTP worker handles stat only after the held review has finished.
    $null = Control @('sftp','--pane',"$Pane",'stat','/utility-probe-held')
    if (!(Test-DownloadCancelled)) { throw 'The late SSH review replaced the cancelled download' }
}

$app = Start-Process -FilePath $Gui -ArgumentList @('--profiles', ('"' + $profiles + '"'), '--profile',
    'palette-ssh','--cols','144','--rows','36') -WindowStyle Hidden -PassThru -RedirectStandardError (Join-Path $State 'gui.log')
try {
    $window = Wait-InputWindow
    $null = Wait-Until 'control pipe' { Test-Path -LiteralPath (Get-ControlManifestPath $app.Id) }
    $remote = Wait-Until 'original SSH login' { Sessions | Where-Object ssh_transport_id -gt 0 }
    Wait-Text $remote.id 'ready'
    Run-Palette ('Set up SSH dotfiles' + [char]0x2026)
    $null = Wait-Until 'the palette reveals dotfile setup for the active SSH profile' {
        $section = Get-NativeExpander 'SSH dotfiles'
        $section -and $section.Current.ExpandCollapseState -eq 'Expanded' -and
            (Find-Element 'Set up Bash integration' $button -Visible)
    }
    if (Read-AnalysisField 'Dotfiles bundle') { throw 'Opening dotfile setup selected a bundle' }
    $null = Control @('focus-pane','--pane',"$($remote.id)")
    Wait-Focus $remote.id
    Run-Palette ('Set up SSH tools' + [char]0x2026) -Enter
    $null = Wait-Until 'the palette reveals the manifest without manual scrolling' {
        $section = Get-NativeExpander 'SSH tools'
        $section -and $section.Current.ExpandCollapseState -eq 'Expanded' -and
            (Find-Element 'Tool bundle manifest' $edit -Visible)
    }
    if ((Read-AnalysisField 'Profile name') -cne 'palette-ssh' -or
        (Read-AnalysisField 'Tool bundle manifest') -or (Read-AnalysisField 'Tool bundle SFTP home')) {
        throw 'The palette did not preserve the original profile'
    }
    Assert-NoToolWrites
    $downloadManifest = Join-Path $State 'download.json'
    $builds = ([IO.File]::ReadAllText($downloadManifest) | ConvertFrom-Json).tools[0].builds
    $x64 = $builds | Where-Object architecture -ceq 'x86_64'
    $arm = $builds | Where-Object architecture -ceq 'aarch64'
    $cache = Join-Path $env:W11TERM_DATA_DIR 'tools/cache/v1'
    $cached = Join-Path $cache $x64.sha256
    $downloadAction = 'Download missing Linux builds'
    Set-Field 'Tool bundle manifest' $downloadManifest
    foreach ($scenario in 'changed','cancelled','ready') {
        Invoke-ToolButton 'Review tools on connected SSH'
        $null = Wait-Until 'only the missing build for this SSH host is offered for download' {
            $download = Find-Element $downloadAction $button
            $install = Find-Element 'Install reviewed bundle' $button
            $download -and $download.Current.IsEnabled -and $install -and !$install.Current.IsEnabled -and
                (Find-Element $x64.download.url) -and !(Find-Element $arm.download.url)
        }
        Assert-ToolDraft '/' -ExpectedManifest $downloadManifest -ReviewOpen
        Wait-ToolSyncApproval
        Assert-NoToolWrites
        # Populate the isolated cache only after review. The explicit fetch can now verify
        # the host build without contacting either example.invalid URL.
        $null = [IO.Directory]::CreateDirectory($cache)
        [IO.File]::Copy((Join-Path $State 'rg'), $cached)
        if ($scenario -eq 'changed') {
            [IO.File]::AppendAllText($downloadManifest, ' ')
            Invoke-ToolButton $downloadAction
            $null = Wait-Until 'download rejects a changed manifest even with a matching cached build' {
                Find-Element 'The tool manifest changed since review. Review the bundle again.'
            }
        } elseif ($scenario -eq 'cancelled') {
            Cancel-ToolDownload $downloadAction $remote.id
            if ((File-Sha256 $cached) -ine $x64.sha256) {
                throw 'Cancellation lost the verified executable'
            }
            Assert-ToolDraft '/' -ExpectedManifest $downloadManifest -ReviewOpen
        } else {
            Invoke-ToolButton $downloadAction
            $null = Wait-Until 'download refreshes the plan and leaves installation to the user' {
                $install = Find-Element 'Install reviewed bundle' $button
                $install -and $install.Current.IsEnabled -and !(Find-Element $downloadAction $button) -and
                    (Find-Element "rg${dot}Create /.local/bin/rg") -and (Find-Element "SHA-256 $($x64.sha256)")
            }
        }
        $digest = if ($scenario -eq 'ready') { File-Sha256 $downloadManifest } else { '' }
        Wait-ToolSyncApproval $digest
        Assert-NoToolWrites
        Invoke-ToolButton 'Back to profile'
        Assert-ToolDraft '/' -ExpectedManifest $downloadManifest
        Wait-ToolSyncApproval $digest
        if ($scenario -eq 'ready') {
            Invoke-ToolButton 'Approve tool sync'
            $null = Wait-Until 'explicit approval pins the exact SSH-reviewed manifest in the draft' {
                (Find-Element 'Approved tool bundle: download-test') -and
                    (Find-Element "Pinned manifest SHA-256 $digest")
            }
            if ([IO.File]::ReadAllText($profiles) -cne $original) { throw 'Approval saved the profile' }
            Assert-NoToolWrites
            Invoke-ToolButton 'Disable tool sync'
            Assert-ToolDraft '/' -ExpectedManifest $downloadManifest
        }
        [IO.File]::Delete($cached)
    }

    Set-Field 'Tool bundle manifest' $manifest
    $wrong = '/home/keep-my-edit'
    Set-Field 'Tool bundle SFTP home' $wrong
    Invoke-ToolButton 'Review tools on connected SSH'
    $null = Wait-Until 'the server review rejects a different SFTP home' {
        Get-NativeTextLabels | Where-Object { $_ -clike 'SFTP home does not match*' }
    }
    Assert-ToolDraft $wrong -ReviewOpen
    Wait-ToolSyncApproval
    $install = Find-Element 'Install reviewed bundle' $button
    if ($install -and $install.Current.IsEnabled) { throw 'Wrong SFTP home allowed Install' }
    Assert-NoToolWrites
    Invoke-ToolButton 'Back to profile'
    Assert-ToolDraft $wrong

    Set-Field 'Tool bundle SFTP home' ''
    Set-Field 'Tool bundle host-key fingerprint' ''
    $null = Wait-ProfileControl 'Tool bundle shell PATH' ([System.Windows.Automation.ControlType]::ComboBox)
    Select-NativeComboItem 'Tool bundle shell PATH' 'Manage Fish PATH' -Close
    Set-Field 'Tool PATH Fish configuration directory' $fishDirectory
    Invoke-ToolButton 'Review tools on connected SSH'
    $null = Wait-Until 'the verified account has an installable Linux launcher plan' {
        $install = Find-Element 'Install reviewed bundle' $button
        $install -and $install.Current.IsEnabled -and
            (Find-Element "rg${dot}Create /.local/bin/rg") -and
            (Get-NativeTextLabels | Where-Object { $_ -clike "portable${dot}Linux x86_64${dot}Home /*" })
    }
    Assert-ToolDraft '/' -ReviewOpen
    Wait-ToolSyncApproval (File-Sha256 $manifest)
    Assert-NoToolWrites
    # The parsed tools and Linux release have not changed. The exact bytes have.
    [IO.File]::AppendAllText($manifest, " ")
    Invoke-ToolButton 'Install reviewed bundle'
    $null = Wait-Until 'an edited manifest needs a fresh review' {
        Get-NativeTextLabels | Where-Object { $_ -clike 'The tool manifest changed since review*' }
    }
    Wait-ToolSyncApproval
    Assert-NoToolWrites
    Invoke-ToolButton 'Review tools on connected SSH'
    Wait-ToolSyncApproval (File-Sha256 $manifest)
    Invoke-ToolButton 'Install reviewed bundle'
    $null = Wait-Until 'one-time tool install completed' { Find-Element 'Installed tool bundle portable' }
    if ([IO.File]::Exists($fishStartup)) { throw 'Install changed the Fish startup file before PATH review' }
    Invoke-ToolButton 'Manage PATH for new shells'
    if ((Read-AnalysisField 'PATH setup Fish configuration directory') -cne $fishDirectory) {
        throw 'PATH setup did not inherit the draft Fish directory'
    }
    Invoke-ToolButton 'Review PATH setup'
    $null = Wait-Until 'PATH review proposes the custom Fish startup file' {
        (Find-Element "Create${dot}/$fishDirectory/config.fish") -and
            (Find-Element 'Apply reviewed PATH setup' $button).Current.IsEnabled
    }
    if ([IO.File]::Exists($fishStartup)) { throw 'PATH review changed the Fish startup file before Apply' }
    Invoke-ToolButton 'Apply reviewed PATH setup'
    $null = Wait-Until 'the reviewed Fish PATH was added for new shells' {
        (Find-Element 'Managed PATH added for new shells') -and [IO.File]::Exists($fishStartup)
    }
    Invoke-ToolButton 'Back to tool installer'

    # Have the peer report which release and launcher exist when the new shell opens.
    $selector = Join-Path $peer '.local/share/w11term/tools/portable/current'
    $installed = [IO.File]::ReadAllText($selector)
    $version = [IO.Path]::GetFileName([IO.File]::ReadAllLines($selector)[1])
    if ($version -cnotmatch '^[0-9a-f]{64}$') { throw 'The installed tool release is missing' }
    $startup = [IO.File]::ReadAllText($fishStartup)
    [IO.File]::WriteAllText((Join-Path $peer 'utility-shell-probe'), 'fish')
    Invoke-ToolButton 'Open fresh SSH shell'
    $fresh = Wait-Until 'a fresh SSH shell is active in a different tab' {
        $panes = @(Sessions)
        $child = $panes | Where-Object active
        if ($panes.Count -eq 2 -and $child -and $child.visible -and $child.id -ne $remote.id -and
            $child.tab_id -ne $remote.tab_id -and $child.ssh_transport_id) { $child }
    }
    if ($fresh.ssh_transport_id -ne $remote.ssh_transport_id) { throw 'Fresh tool shell started another login' }
    Wait-Text $fresh.id "tools-at-shell:$version"
    Wait-Text $remote.id 'ready'
    $null = Wait-Until 'return to the existing SSH tool draft' {
        try {
            $item = Find-Element 'Edit palette-ssh' $tab
            if (!$item) { return }
            $provider = $item.GetCurrentPattern($selection)
            if ($provider.Current.IsSelected) { return $true }
            $provider.Select()
        } catch {
            if (!(Test-RetiredNativeProvider $_)) { throw }
        }
    }
    Assert-ToolDraft '/'
    if ((Read-AnalysisField 'Tool PATH Fish configuration directory') -cne $fishDirectory) {
        throw 'PATH setup changed the draft Fish directory'
    }
    $panes = @(Sessions)
    if ($panes.Count -ne 2) { throw 'Expected the original and fresh SSH shells' }
    foreach ($expected in $remote,$fresh) {
        $pane = $panes | Where-Object id -eq $expected.id
        if (!$pane -or $pane.tab_id -ne $expected.tab_id -or $pane.ssh_transport_id -ne $remote.ssh_transport_id) {
            throw "Opening the tool shell changed SSH pane $($expected.id)"
        }
    }
    if ([IO.File]::ReadAllText($selector) -cne $installed -or [IO.File]::ReadAllText($fishStartup) -cne $startup) {
        throw 'Opening the tool shell changed the reviewed release or Fish startup file'
    }
    if ([IO.File]::Exists($env:W11TERM_TEST_COPY_FILE)) { throw 'Tool review wrote to the clipboard' }
} finally {
    Close-FixtureApp $app
}
