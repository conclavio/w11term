param([Parameter(Mandatory)][string]$Gui, [Parameter(Mandatory)][string]$Cli,
      [Parameter(Mandatory)][string]$State)
. (Join-Path $PSScriptRoot 'support/mixed-tab-layout.ps1')
. (Join-Path $PSScriptRoot 'support/profile-controls.ps1')
Add-Type -Path (Join-Path $PSScriptRoot 'support/save-dialog.cs')

$keyFolder = Join-Path $State 'other keys'
$env:USERPROFILE = Join-Path $State 'ssh-home'
$sshFolder = Join-Path $env:USERPROFILE '.ssh'
$null = [IO.Directory]::CreateDirectory($keyFolder)
$null = [IO.Directory]::CreateDirectory($sshFolder)
$typed = 'other keys\typed key'
$chosen = Join-Path $keyFolder 'new key'
$homeKey = Join-Path $sshFolder 'home key'
foreach ($path in (Join-Path $State $typed), $chosen, $homeKey) {
    [IO.File]::WriteAllText($path, 'test placeholder')
}
$catalog = [IO.File]::ReadAllText($profiles)
$menu = [System.Windows.Automation.ControlType]::MenuItem
$edit = [System.Windows.Automation.ControlType]::Edit
$value = [System.Windows.Automation.ValuePattern]::Pattern
$dot = ' ' + [char]0xb7 + ' '
$pickTitle = 'Choose SSH private key'
$browseLabel = 'Browse for private key'

function Read-SavedFixtureProfile {
    # A save may still be replacing the catalog while UI automation polls it.
    # Always obtain the profile before checking for a removed approval.
    Wait-Until 'readable saved fixture profile' { (Read-AtomicFixtureJson $profiles).profiles.fixture }
}

function Click([string]$Name, $Type = $button) {
    Invoke-Button (Wait-Until "enabled '$Name' control" {
        $control = Find-Element $Name $Type
        if ($control -and $control.Current.IsEnabled) { $control }
    })
}
function Key-Field {
    $field = Wait-Until 'private key path field' { Find-Element 'Private key file' $edit }
    return $field.GetCurrentPattern($value)
}
function Set-Field([string]$Name, [string]$Text) {
    $field = Wait-Until "'$Name' field" { Find-Element $Name $edit }
    $field.SetFocus()
    $field = Wait-Until "'$Name' editor focused" {
        $current = Find-Element $Name $edit -Visible
        if ($current -and $current.Current.HasKeyboardFocus) { $current }
    }
    $field.GetCurrentPattern($value).SetValue($Text)
    $null = Wait-Until "'$Name' contains the entered value" {
        (Find-Element $Name $edit).GetCurrentPattern($value).Current.Value -ceq $Text
    }
}
function Wait-Browse {
    $null = Wait-Until 'key picker releases the draft' {
        $control = Find-Element $browseLabel $button
        $control -and $control.Current.IsEnabled
    }
}
function File-Sha256([string]$Path) {
    $hash = [System.Security.Cryptography.SHA256]::Create()
    try {
        [BitConverter]::ToString($hash.ComputeHash([IO.File]::ReadAllBytes($Path))).Replace('-', '').ToLowerInvariant()
    } finally {
        $hash.Dispose()
    }
}
function Save-PinnedToolApproval([string]$BundleName, [string]$Digest) {
    # UI Automation invocation can return before the draft is updated. A
    # revision can reuse the same name, so wait for the exact pin as well.
    $null = Wait-Until "review of the selected $BundleName manifest" {
        Find-Element "Reviewed manifest SHA-256 $Digest"
    }
    Click 'Approve tool sync'
    $null = Wait-Until "approval of the selected $BundleName manifest before saving" {
        (Find-Element "Approved tool bundle: $BundleName") -and
            (Find-Element "Pinned manifest SHA-256 $Digest") -and !(Find-Element 'Changes saved.')
    }
    Click 'Save profile changes'
    $null = Wait-Until "profile editor confirms the $BundleName save" { Find-Element 'Changes saved.' }
}
function Test-ReviewedToolBuilds([string]$Body, [hashtable[]]$Builds) {
    $lines = @($Body -split '\r\n|\r|\n' | Where-Object { $_ -ne '' })
    $index = 0
    foreach ($build in $Builds) {
        if ($lines[$index] -cne $build.Architecture -or $lines[$index + 2] -cne "Executable SHA-256 $($build.Digest)") {
            return $false
        }
        if ($build.File) {
            if (![FixtureDialog]::SameFile($build.File, $lines[$index + 1])) { return $false }
        } elseif ($lines[$index + 1] -cne $build.Url) {
            return $false
        }
        $index += 3
        if ($build.Member) {
            if ($lines[$index] -cne "Archive member $($build.Member)" -or
                $lines[$index + 1] -cne "Archive SHA-256 $($build.ArchiveDigest)") { return $false }
            $index += 2
        }
    }
    return $index -eq $lines.Count
}
function Wait-ToolBuildReview([string]$Name, [hashtable[]]$Builds) {
    Set-NativeExpansion $Name $true
    $text = [System.Windows.Automation.TextPattern]::Pattern
    $typedText = [System.Windows.Automation.PropertyCondition]::new(
        [System.Windows.Automation.AutomationElement]::ControlTypeProperty, [System.Windows.Automation.ControlType]::Text)
    $hasText = [System.Windows.Automation.PropertyCondition]::new(
        [System.Windows.Automation.AutomationElement]::IsTextPatternAvailableProperty, $true)
    $query = [System.Windows.Automation.OrCondition]::new($typedText, $hasText)
    $observed = @{ Offscreen = $null; Text = '(missing)' }
    $search = @{ scroll = $null }
    try {
        $null = Wait-Until "the reviewed builds for '$Name'" {
            try {
                $expander = Get-NativeExpanderElement $Name
                if (!$expander) { return }
                $observed.Offscreen = $expander.Current.IsOffscreen
                $contents = foreach ($item in $expander.FindAll([System.Windows.Automation.TreeScope]::Descendants, $query)) {
                    $provider = $null
                    if ($item.TryGetCurrentPattern($text, [ref]$provider)) { $provider.DocumentRange.GetText(-1) }
                    $item.Current.Name
                }
                $observed.Text = $contents -join ' | '
                foreach ($body in $contents) {
                    if (Test-ReviewedToolBuilds $body $Builds) { return $true }
                }
                Move-NativeControlIntoView $expander $search
            } catch [System.Windows.Automation.ElementNotAvailableException] {
                $search.scroll = $null
            }
        }
    } catch {
        throw "$_ Expander offscreen=$($observed.Offscreen). Last review text [$($observed.Text)]."
    }
}
function Pick-LinuxExecutable([string]$Action, [string]$Name) {
    Click $Action
    $dialog = Wait-OwnedDialog 'Choose a Linux executable'
    $path = Join-Path $State $Name
    $null = Wait-Until "enter the absolute path for '$Name'" {
        [FixtureDialog]::SetFilename($dialog, $path, '')
    }
    $null = Wait-Until "accept '$Name' in the native picker" { [FixtureDialog]::ClickButton($dialog, 1) }
}
function Assert-ToolBundleRows {
    # Focus an edit just below the rows. WinUI then scrolls the owning form
    # directly without stepping through every control above the bundle.
    $homeField = Wait-Until 'the SFTP home after the two tool rows' { Find-Element 'Tool bundle SFTP home' $edit }
    $homeField.SetFocus()
    $rows = @(
        [ordered]@{
            'Browse for tool bundle' = $button
            'Create bundle from local tools' = $button
            'Revise selected tool bundle' = $button
        }
        [ordered]@{
            'Built-in Linux tool bundle' = [System.Windows.Automation.ControlType]::ComboBox
            'Use Linux essentials' = $button
            'Built-in tool options' = $button
        }
    )
    $observed = @{ last = 'Waiting for SSH tools' }
    $probe = {
        try {
            $section = Get-NativeExpanderElement 'SSH tools'
            if (!$section) { $observed.last = 'Missing SSH tools section'; return }
            $bounds = $section.Current.BoundingRectangle
            $above = [double]::NegativeInfinity
            foreach ($row in $rows) {
                $previous = $null
                $bottom = $above
                foreach ($name in $row.Keys) {
                    $observed.last = "Missing $name"
                    $item = Find-Element $name $row[$name]
                    if (!$item) { return }
                    $info = $item.Current
                    $box = $info.BoundingRectangle
                    $observed.last = "$name bounds $box, enabled $($info.IsEnabled), offscreen $($info.IsOffscreen), section $bounds, previous $previous, row above ends at $above"
                    if (!$info.IsEnabled -or $info.IsOffscreen) { return }
                    if ($box.Width -le 0 -or $box.Height -le 0 -or $box.Top -lt $above -or
                        $box.Left -lt ($bounds.Left - 2) -or $box.Right -gt ($bounds.Right + 2)) { return }
                    if ($previous -and ($box.Left -lt $previous.Right -or
                        $box.Top -ge $previous.Bottom -or $box.Bottom -le $previous.Top)) { return }
                    $previous = $box
                    $bottom = [Math]::Max($bottom, $box.Bottom)
                }
                $above = $bottom
            }
            return $true
        } catch {
            if (!(Test-RetiredNativeProvider $_)) { throw }
            $observed.last = "UIA provider changed while reading $($observed.last)"
        }
    }
    try {
        $null = Wait-Until 'two tool rows within the SSH tools section' $probe
    } catch {
        throw "$_ ($($observed.last))"
    }
}
function Assert-DotfileIssue([string]$Name, [string]$Hint) {
    # Start with the approval action in view. From this point the app owns focus and scrolling.
    Invoke-Button (Wait-ProfileControl 'Approve dotfiles sync' $button)
    $null = Wait-Until "approval explains the problem with '$Name'" { Find-Element $Hint }
    $null = Wait-Until "approval scrolls '$Name' into view" { Find-Element $Name $edit -Visible }
    $null = Wait-Until "approval focuses '$Name'" {
        $field = Find-Element $Name $edit -Visible
        $field -and $field.Current.HasKeyboardFocus
    }
    $null = Wait-Until "the '$Name' hint is visible beside the focused input" {
        $field = Find-Element $Name $edit -Visible
        $field -and $field.Current.HasKeyboardFocus -and (Find-Element $Hint -Visible)
    }
}
function Dotfile-Fragment([string]$Name) {
    (Wait-ProfileControl $Name $edit).GetCurrentPattern($value).Current.Value -replace '\r\n?', "`n"
}
function Set-DotfileFragment([string]$Name, [string]$Text) {
    $field = Wait-ProfileControl $Name $edit
    $field.SetFocus()
    $field.GetCurrentPattern($value).SetValue($Text.Replace("`n", "`r"))
    $null = Wait-Until "the multiline dotfile fragment '$Name' is retained" { (Dotfile-Fragment $Name) -ceq $Text }
}
function Get-BundleMenuAction([string]$TriggerName, [string]$ItemName) {
    $search = @{ scroll = $null; attemptedReveal = $false }
    Get-NativeMenuAction $TriggerName $ItemName -VisibleItem -Reveal {
        try {
            $trigger = Find-Element $TriggerName $button
            if ($trigger -and $trigger.Current.IsEnabled -and !$search.attemptedReveal) {
                $search.attemptedReveal = $true
                $scrollItem = $null
                if ($trigger.TryGetCurrentPattern([System.Windows.Automation.ScrollItemPattern]::Pattern, [ref]$scrollItem)) {
                    $scrollItem.ScrollIntoView()
                    return
                }
                if ($trigger.Current.IsKeyboardFocusable) {
                    $trigger.SetFocus()
                    return
                }
            }
            Move-NativeControlIntoView $trigger $search
        } catch [System.Windows.Automation.ElementNotAvailableException] {
            $search.attemptedReveal = $false
            $search.scroll = $null
        }
    }
}
function Import-ShellFragment([string]$Destination, [string]$Source) {
    $import = 'Import shell fragment'
    Invoke-Button (Get-BundleMenuAction $import $Destination)
    $title = 'Choose a shell fragment file'
    $dialog = Wait-OwnedDialog $title
    if ($Source) {
        $null = Wait-Until "enter the path for '$([IO.Path]::GetFileName($Source))'" {
            [FixtureDialog]::SetFilename($dialog, $Source, '')
        }
        $command = 1
    } else { $command = 2 }
    $null = Wait-Until 'close the shell fragment picker' { [FixtureDialog]::ClickButton($dialog, $command) }
    $null = Wait-Until 'the editor is ready after the import picker' {
        $control = Find-Element $import $button
        $control -and $control.Current.IsEnabled -and !(Find-OwnedDialog $title)
    }
}
function Add-ShellSetup([string]$Mode) {
    Invoke-Button (Get-BundleMenuAction 'Add shell setup' $Mode)
}
function Save-DotfilesBundle([string]$Action, [string]$Path) {
    Invoke-Button (Wait-ProfileControl $Action $button)
    $dialog = Wait-Until 'owned dotfiles bundle save dialog' { Find-OwnedDialog 'Save new dotfiles bundle' }
    $null = Wait-Until "enter a draft filename for '$Action'" {
        [FixtureDialog]::SetCommonDialogFilename($dialog, "$Path.draft")
    }
    $null = Wait-Until "replace the draft filename for '$Action'" {
        [FixtureDialog]::SetCommonDialogFilename($dialog, $Path)
    }
    $null = Wait-Until 'save the local dotfiles bundle' { [FixtureDialog]::ClickButton($dialog, 1) }
    $null = Wait-Until 'the created bundle is selected in the profile' {
        $field = Find-Element 'Dotfiles bundle' $edit
        $field -and [FixtureDialog]::SameFile($Path, $field.GetCurrentPattern($value).Current.Value)
    }
}
function Select-ToolPreset([string]$Name) {
    Select-NativeComboItem 'Built-in Linux tool bundle' $Name -Close
}
function Tool-Check([string]$Name) {
    $type = [System.Windows.Automation.ControlType]::CheckBox
    $check = Wait-Until "checkbox for '$Name'" { Find-Element "Include $Name" $type }
    return $check.GetCurrentPattern([System.Windows.Automation.TogglePattern]::Pattern)
}
function Pick-Key([string]$Name) {
    Click $browseLabel
    $dialog = Wait-Until 'owned SSH key picker' { Find-OwnedDialog $pickTitle }
    if ($Name) {
        Select-DialogItem $dialog $Name
        $id = 1
    } else { $id = 2 }
    $null = Wait-Until 'activate picker button' { [FixtureDialog]::ClickButton($dialog, $id) }
    $null = Wait-Until 'close SSH key picker' { !(Find-OwnedDialog $pickTitle) }
    Wait-Browse
}

$app = Start-Process -FilePath $Gui -ArgumentList @('--demo','--profiles',('"' + $profiles + '"')) -WindowStyle Hidden -PassThru -RedirectStandardError (Join-Path $State 'gui.log')
try {
    $window = Wait-InputWindow
    Click 'New tab'
    Click ('Quick connect' + [char]0x2026) $menu
    Select-NativeComboItem 'Authentication' 'Private key file' -Close
    Set-Field 'Private key file' $typed
    Pick-Key
    if ((Key-Field).Current.Value -cne $typed) { throw 'Cancelling the picker changed the manual path' }
    Pick-Key 'new key'
    if (![FixtureDialog]::SameFile($chosen, (Key-Field).Current.Value)) { throw 'Quick Connect did not use the selected path' }
    if ([IO.File]::ReadAllText($profiles) -cne $catalog) { throw 'Quick Connect browsing changed the catalog' }

    Click 'Tab menu'
    Click 'Settings' $menu
    Click 'Edit profile fixture'
    $null = Wait-Until 'profile key has an unavailable starting folder' {
        (Key-Field).Current.Value -like '*missing-key-folder*'
    }
    Pick-Key 'home key'
    if (![FixtureDialog]::SameFile($homeKey, (Key-Field).Current.Value)) { throw 'The profile editor did not use the selected path' }
    Click 'Save profile changes'
    $null = Wait-Until 'profile changes saved' { Find-Element 'Changes saved.' }
    $saved = (Read-SavedFixtureProfile)
    if ($saved.auth -cne 'identity' -or ![FixtureDialog]::SameFile($homeKey, $saved.identity)) {
        throw 'The profile did not save the selected identity path'
    }
    if ([IO.File]::ReadAllText($homeKey) -cne 'test placeholder' -or [IO.File]::ReadAllText($chosen) -cne 'test placeholder') {
        throw 'The key picker changed a selected file'
    }

    $bundleName = 'Fleet dotfiles.json'
    $bundle = Join-Path $State $bundleName
    [IO.File]::WriteAllText($bundle, '{"version":2,"bash":"export EDITOR=vi"}')
    Set-NativeExpansion 'SSH dotfiles' $true
    Assert-DotfileIssue 'Dotfiles host-key fingerprint' 'Use a connected SSH account or run Test connection to get the server key.'
    Click 'Browse for dotfiles bundle'
    $bundleTitle = 'Choose dotfiles bundle'
    $bundleDialog = Wait-Until 'owned dotfiles bundle picker' { Find-OwnedDialog $bundleTitle }
    $null = Wait-Until 'enter the full dotfiles manifest path' { [FixtureDialog]::SetFilename($bundleDialog, $bundle, '') }
    $null = Wait-Until 'select dotfiles bundle' { [FixtureDialog]::ClickButton($bundleDialog, 1) }
    $null = Wait-Until 'use selected dotfiles bundle' {
        $field = Find-Element 'Dotfiles bundle' $edit
        if ($field) { [FixtureDialog]::SameFile($bundle, $field.GetCurrentPattern($value).Current.Value) }
    }
    Set-Field 'Remote SFTP home' '/home/test'
    $null = Wait-Until 'a manual home offers verification of only the missing SSH key' {
        $lookup = Find-Element 'Verify SSH host key' $button
        $approve = Find-Element 'Approve dotfiles sync' $button
        $lookup -and $lookup.Current.IsEnabled -and $approve -and !$approve.Current.IsEnabled -and
            !(Find-Element 'Verify SSH account and home' $button)
    }
    Set-Field 'Remote SFTP home' ''
    $fingerprint = 'SHA256:' + ('A' * 43)
    Set-Field 'Dotfiles host-key fingerprint' $fingerprint
    Assert-DotfileIssue 'Remote SFTP home' 'Enter an absolute Linux home directory'
    Set-Field 'Remote SFTP home' '/home/test'
    Click 'Approve dotfiles sync'
    $null = Wait-Until 'unsupported bundle rejected' {
        Find-Element 'Checking the dotfiles bundle: Unsupported dotfiles bundle version'
    }
    [IO.File]::WriteAllText($bundle, '{"version":1,"bash":"export EDITOR=vi"}')
    Click 'Approve dotfiles sync'
    $approval = 'Approved for test@example.test:22 ' + [char]0x00b7 + ' /home/test'
    $null = Wait-Until 'approval for account and home' { Find-Element $approval }
    Click 'Save profile changes'
    $null = Wait-Until 'dotfiles approval saved' {
        $dotfiles = (Read-SavedFixtureProfile).dotfiles
        $dotfiles.shell -ceq 'bash' -and $dotfiles.host -ceq 'example.test' -and
            $dotfiles.user -ceq 'test' -and $dotfiles.port -eq 22 -and
            $dotfiles.home -ceq '/home/test' -and $dotfiles.fingerprint -ceq $fingerprint -and
            [FixtureDialog]::SameFile($bundle, $dotfiles.bundle)
    }
    Invoke-Button (Wait-ProfileControl 'Create dotfiles bundle' $button)
    $shared = "export EDITOR=vi`nexport PAGER=less"
    $bash = "PS1='fleet> '`nalias ll='ls -l'"
    $zsh = "PROMPT='fleet%# '`nsetopt autocd"
    Set-DotfileFragment 'Shared environment fragment' $shared
    Set-DotfileFragment 'Bash startup fragment' $bash
    Set-DotfileFragment 'Zsh startup fragment' $zsh
    $fish = 'function fish_prompt; printf "fleet> "; end'
    Set-DotfileFragment 'Fish startup fragment' $fish
    Add-ShellSetup 'Fish directory reporting only'
    $fishDirectory = Wait-Until 'the Fish draft includes directory reporting after the existing prompt' {
        $text = Dotfile-Fragment 'Fish startup fragment'
        if ($text.StartsWith("$fish`n# >>> w11term shell setup >>>") -and
            $text.Contains('__w11term_report_fish_directory') -and !$text.Contains('__w11term_fish_preexec')) { $text }
    }
    $created = Join-Path $State 'Authored dotfiles.json'
    Save-DotfilesBundle 'Save dotfiles bundle' $created
    $originalHash = File-Sha256 $created
    $initial = [IO.File]::ReadAllText($created) | ConvertFrom-Json
    if ($initial.version -ne 1 -or $initial.environment -cne $shared -or
        $initial.bash -cne $bash -or $initial.zsh -cne $zsh -or $initial.fish -cne $fishDirectory) {
        throw 'The authored dotfiles did not preserve the original fragments and added Fish setup'
    }
    Invoke-Button (Wait-ProfileControl 'Revise selected dotfiles bundle' $button)
    if ((Dotfile-Fragment 'Bash startup fragment') -cne $bash -or
        (Dotfile-Fragment 'Zsh startup fragment') -cne $zsh) {
        throw 'The revision editor did not load the complete multiline fragments'
    }
    $revisedBash = "PS1='revised> '`nalias ll='ls -lh'"
    Set-DotfileFragment 'Bash startup fragment' $revisedBash
    Import-ShellFragment 'Append to Zsh fragment'
    if ((Dotfile-Fragment 'Zsh startup fragment') -cne $zsh) {
        throw 'Cancelling the import changed the Zsh fragment'
    }
    $invalidFragment = Join-Path $State 'oversized shell fragment.sh'
    [IO.File]::WriteAllText($invalidFragment, ('x' * 16385))
    Import-ShellFragment 'Append to Bash fragment' $invalidFragment
    $null = Wait-Until 'the editor explains the fragment byte limit' {
        Find-Element 'Importing shell fragment: Dotfile fragments must be at most 16 KiB of UTF-8 without NUL or a BOM'
    }
    if ((Dotfile-Fragment 'Bash startup fragment') -cne $revisedBash) {
        throw 'An invalid import changed the draft'
    }
    $bashSource = Join-Path $State '.bashrc'
    $extraBash = "export VISUAL=nano`n# " + [char]0x96ea + "`n"
    [IO.File]::WriteAllText($bashSource, $extraBash.Replace("`n", "`r`n"), [Text.UTF8Encoding]::new($true))
    $importHash = File-Sha256 $bashSource
    Import-ShellFragment 'Append to Bash fragment' $bashSource
    $revisedBash += "`n$extraBash"
    $null = Wait-Until 'the Bash editor shows the appended UTF-8 text' {
        (Dotfile-Fragment 'Bash startup fragment') -ceq $revisedBash
    }
    Add-ShellSetup 'Fish directory and prompt integration'
    $fishIntegration = Wait-Until 'the full Fish integration replaces the directory-only block' {
        $text = Dotfile-Fragment 'Fish startup fragment'
        if ($text.StartsWith("$fish`n# >>> w11term shell setup >>>") -and
            $text.Contains('__w11term_report_fish_directory') -and $text.Contains('__w11term_fish_preexec') -and
            [regex]::Matches($text, '# >>> w11term shell setup >>>').Count -eq 1) { $text }
    }
    Add-ShellSetup 'Fish directory and prompt integration'
    $null = Wait-Until 'reselecting the same integration leaves the draft unchanged' {
        (Find-Element 'Fish startup fragment already includes this setup.') -and
            (Dotfile-Fragment 'Fish startup fragment') -ceq $fishIntegration
    }
    $revision = Join-Path $State 'Revised dotfiles.json'
    Save-DotfilesBundle 'Save dotfiles revision' $revision
    $updated = [IO.File]::ReadAllText($revision) | ConvertFrom-Json
    $approved = (Read-SavedFixtureProfile).dotfiles.bundle
    if ($updated.environment -cne $shared -or $updated.bash -cne $revisedBash -or
        $updated.zsh -cne $zsh -or $updated.fish -cne $fishIntegration -or (File-Sha256 $created) -cne $originalHash -or
        (File-Sha256 $bashSource) -cne $importHash -or
        ![FixtureDialog]::SameFile($bundle, $approved)) {
        throw 'Revising a bundle changed its source, another fragment, or the saved approval'
    }
    Invoke-Button (Wait-ProfileControl 'Approve dotfiles sync' $button)
    $null = Wait-Until 'the revision has been approved' { Find-Element $approval }
    Click 'Save profile changes'
    $null = Wait-Until 'the saved profile uses the approved revision' {
        $path = (Read-SavedFixtureProfile).dotfiles.bundle
        [FixtureDialog]::SameFile($revision, $path)
    }
    Click 'Disable dotfiles sync'
    $null = Wait-Until 'dotfiles sync disabled in the editor' { Find-Element 'Sync off' }
    Click 'Save profile changes'
    $null = Wait-Until 'dotfiles approval removed' {
        !((Read-SavedFixtureProfile).dotfiles)
    }

    Set-NativeExpansion 'SSH dotfiles' $false
    Set-NativeExpansion 'SSH tools' $true
    $toolName = 'Fleet tools.json'
    $toolBundle = Join-Path $State $toolName
    $archiveUrl = 'https://example.test/rg-arm64.tar.gz'
    $archiveMember = 'rg/bin/rg'
    $archivePin = 'c' * 64
    $localTool = Join-Path $State 'rg'
    [IO.File]::WriteAllText($localTool, 'test placeholder')
    $localToolPin = 'a' * 64
    $downloadedToolPin = 'b' * 64
    $manifest = @{
        version = 1
        name = 'portable'
        tools = @(@{ name = 'rg'; builds = @(
            @{ architecture = 'x86_64'; path = 'rg'; sha256 = $localToolPin },
            @{ architecture = 'aarch64'; sha256 = $downloadedToolPin; download = @{
                format = 'tar-gz'; url = $archiveUrl; member = $archiveMember; archive_sha256 = $archivePin
            } }
        ) })
    }
    [IO.File]::WriteAllText($toolBundle, ($manifest | ConvertTo-Json -Depth 10))
    Click 'Browse for tool bundle'
    $toolDialog = Wait-Until 'owned tool bundle picker' { Find-OwnedDialog 'Choose SSH tool bundle' }
    $null = Wait-Until 'enter the full tool manifest path' { [FixtureDialog]::SetFilename($toolDialog, $toolBundle, '') }
    $null = Wait-Until 'choose the tool manifest' { [FixtureDialog]::ClickButton($toolDialog, 1) }
    $null = Wait-Until 'tool manifest in draft' {
        $field = Find-Element 'Tool bundle manifest' $edit
        if ($field) { [FixtureDialog]::SameFile($toolBundle, $field.GetCurrentPattern($value).Current.Value) }
    }
    Assert-ToolBundleRows
    $example = Join-Path $PSScriptRoot '../examples/tool-bundles/essentials.json'
    $starterDigest = File-Sha256 $example
    $starterDirectory = Join-Path $env:W11TERM_DATA_DIR "tools/bundles/$starterDigest"
    $starterManifest = Join-Path $starterDirectory 'linux-essentials.json'
    $null = [IO.Directory]::CreateDirectory($starterDirectory)
    [IO.File]::WriteAllText($starterManifest, 'edited starter')
    Click 'Use Linux essentials'
    $null = Wait-Until 'edited starter reported without downloading' {
        Find-Element 'The saved Linux essentials manifest was modified. Browse for that manifest to use your copy, or move it aside and retry.'
    }
    $toolField = (Find-Element 'Tool bundle manifest' $edit).GetCurrentPattern($value).Current.Value
    if (![FixtureDialog]::SameFile($toolBundle, $toolField) -or
        [IO.File]::ReadAllText($starterManifest) -cne 'edited starter') {
        throw 'Preparing the starter overwrote an existing manifest or changed the draft on failure'
    }
    [IO.File]::Delete($starterManifest)
    Set-Field 'Tool bundle SFTP home' '/home/test'
    Set-Field 'Tool bundle host-key fingerprint' $fingerprint
    Select-NativeComboItem 'Tool bundle shell PATH' 'Manage Bash PATH' -Close
    Click 'Review tool bundle'
    $review = 'portable ' + [char]0x2192 + ' test@example.test:22 ' + [char]0x00b7 + ' /home/test/.local/bin'
    $manifestHash = File-Sha256 $toolBundle
    $null = Wait-Until 'tool bundle, launcher directory and manifest digest reviewed' {
        (Find-Element $review) -and (Find-Element "Reviewed manifest SHA-256 $manifestHash")
    }
    Wait-ToolBuildReview "rg${dot}ARM64, x86-64" @(
        @{ Architecture = 'x86-64'; File = $localTool; Digest = $localToolPin }
        @{ Architecture = 'ARM64'; Url = $archiveUrl; Digest = $downloadedToolPin
            Member = $archiveMember; ArchiveDigest = $archivePin }
    )
    Save-PinnedToolApproval 'portable' $manifestHash
    $null = Wait-Until 'tool approvals persisted' {
        $tools = (Read-SavedFixtureProfile).tool_bundle
        $tools.name -ceq 'portable' -and $tools.bin_directory -ceq '.local/bin' -and
            $tools.manifest_sha256 -ceq $manifestHash -and
            $tools.host -ceq 'example.test' -and $tools.home -ceq '/home/test' -and
            $tools.fingerprint -ceq $fingerprint -and $tools.add_to_path.shell -ceq 'bash' -and
            [FixtureDialog]::SameFile($toolBundle, $tools.bundle)
    }
    Select-NativeComboItem 'Tool bundle shell PATH' 'Manage Fish PATH' -Close
    Set-Field 'Tool PATH Fish configuration directory' 'xdg settings/fish'
    $null = Wait-Until 'changing the startup settings requires a fresh build review' {
        $approve = Find-Element 'Approve tool sync' $button
        $approve -and !$approve.Current.IsEnabled -and !(Get-NativeExpander $rgBuilds)
    }
    Click 'Review tool bundle'
    $null = Wait-Until 'the Fish PATH approval has the same tool destination' { Find-Element $review }
    Save-PinnedToolApproval 'portable' $manifestHash
    $null = Wait-Until 'Fish PATH approval persisted' {
        $tools = (Read-SavedFixtureProfile).tool_bundle
        $tools.add_to_path.shell -ceq 'fish' -and $tools.add_to_path.fish_config_dir -ceq 'xdg settings/fish' -and
            $tools.bin_directory -ceq '.local/bin'
    }
    Click 'Disable tool sync'
    $null = Wait-Until 'tool sync disabled' { Find-Element 'Tool sync off' }
    Click 'Save profile changes'
    $null = Wait-Until 'tool approvals removed' {
        !((Read-SavedFixtureProfile).tool_bundle)
    }

    Select-ToolPreset 'Linux admin tools'
    $null = Wait-Until 'admin preset selected without modifying the custom bundle' {
        (Find-Element 'Use Linux admin tools' $button) -and
            [FixtureDialog]::SameFile($toolBundle, (Find-Element 'Tool bundle manifest' $edit).GetCurrentPattern($value).Current.Value)
    }

    Select-ToolPreset 'Custom tools'
    $null = Wait-Until 'empty selection disables the download and preset options' {
        $use = Find-Element 'Use selected tools' $button
        $options = Find-Element 'Built-in tool options' $button
        $use -and !$use.Current.IsEnabled -and $options -and !$options.Current.IsEnabled
    }
    foreach ($tool in @('rg','jq','mdd')) {
        $check = Tool-Check $tool
        if ($check.Current.ToggleState -ne 'Off') { throw "Fresh custom selection preselected $tool" }
        $check.Toggle()
        $null = Wait-Until "tool '$tool' selected" { (Tool-Check $tool).Current.ToggleState -eq 'On' }
    }
    $null = Wait-Until 'three-tool selection enables the download and preset options' {
        (Find-Element 'Use selected tools' $button).Current.IsEnabled -and
            (Find-Element 'Built-in tool options' $button).Current.IsEnabled
    }
    if (![FixtureDialog]::SameFile($toolBundle, (Find-Element 'Tool bundle manifest' $edit).GetCurrentPattern($value).Current.Value)) {
        throw 'Toggling the catalog selection prematurely changed the manifest'
    }

    if ($env:W11TERM_VERIFY_STARTER_DOWNLOAD -eq '1') {
        Click 'Use selected tools'
        Click 'Cancel tool download'
        $null = Wait-Until 'starter download cancelled' { Find-Element 'Tool download cancelled' }
        $toolField = (Find-Element 'Tool bundle manifest' $edit).GetCurrentPattern($value).Current.Value
        if (![FixtureDialog]::SameFile($toolBundle, $toolField)) { throw 'Cancelling changed the selected manifest' }

        Click 'Use selected tools'
        $null = Wait-Until 'selected builds ready' {
            Find-Element 'Selected tools are ready. Review the bundle to approve sync.'
        }
        $selectedManifest = (Find-Element 'Tool bundle manifest' $edit).GetCurrentPattern($value).Current.Value
        $starter = [IO.File]::ReadAllText($selectedManifest) | ConvertFrom-Json
        if (($starter.tools.name -join ',') -cne 'rg,jq,mdd' -or @($starter.tools.builds).Count -ne 6) {
            throw 'The custom manifest did not contain just the six selected tool builds'
        }
        foreach ($build in $starter.tools.builds) {
            $cached = Join-Path $env:W11TERM_DATA_DIR "tools/cache/v1/$($build.sha256)"
            if ((File-Sha256 $cached) -cne $build.sha256) {
                throw "Starter cache did not contain the pinned $($build.architecture) build"
            }
        }
        if ((Read-SavedFixtureProfile).tool_bundle) {
            throw 'Selecting the starter authorized deployment before review'
        }
        $cacheDirectory = Join-Path $env:W11TERM_DATA_DIR 'tools/cache/v1'
        if ([IO.Directory]::GetFiles($cacheDirectory).Count -ne 6) { throw 'The picker cached an unselected build' }
        Click 'Review tool bundle'
        $review = 'linux-essentials ' + [char]0x2192 + ' test@example.test:22 ' + [char]0x00b7 + ' /home/test/.local/bin'
        $null = Wait-Until 'starter destination reviewed' { Find-Element $review }
        $selectedPin = File-Sha256 $selectedManifest
        Save-PinnedToolApproval 'linux-essentials' $selectedPin
        $null = Wait-Until 'starter approval saved' {
            $tools = (Read-SavedFixtureProfile).tool_bundle
            $tools.name -ceq 'linux-essentials' -and $tools.add_to_path.shell -ceq 'bash' -and
                $tools.manifest_sha256 -ceq $selectedPin -and
                [FixtureDialog]::SameFile($selectedManifest, $tools.bundle)
        }

        $null = $app.CloseMainWindow()
        if (!$app.WaitForExit(5000)) { throw 'w11term did not close after saving' }
        $app.Dispose()
        $app = Start-Process -FilePath $Gui -ArgumentList @('--demo','--profiles',('"' + $profiles + '"')) -WindowStyle Hidden -PassThru -RedirectStandardError (Join-Path $State 'gui.log')
        $window = Wait-InputWindow
        Click 'Tab menu'
        Click 'Settings' $menu
        Click 'Edit profile fixture'
        Set-NativeExpansion 'SSH tools' $true
        foreach ($tool in @('rg','jq','mdd')) {
            if ((Tool-Check $tool).Current.ToggleState -ne 'On') { throw "Reopened profile lost $tool" }
        }
        if ((Tool-Check 'netwatch').Current.ToggleState -ne 'Off') { throw 'Reopened profile selected an omitted tool' }
    } else {
        $select = Get-BundleMenuAction 'Built-in tool options' 'Select manifest only'
        $null = Wait-Until 'both architecture-specific downloads are offered' {
            (Find-Element 'Download Linux x86-64 only' $menu -Visible) -and
                (Find-Element 'Download Linux ARM64 only' $menu -Visible)
        }
        Invoke-Button $select
        $selectedManifest = Wait-Until 'custom manifest selected without approval' {
            $path = (Find-Element 'Tool bundle manifest' $edit).GetCurrentPattern($value).Current.Value
            $approve = Find-Element 'Approve tool sync' $button
            if ($approve -and !$approve.Current.IsEnabled -and [IO.File]::Exists($path) -and
                ![FixtureDialog]::SameFile($toolBundle, $path)) { $path }
        }
        $starter = [IO.File]::ReadAllText($selectedManifest) | ConvertFrom-Json
        if (($starter.tools.name -join ',') -cne 'rg,jq,mdd') {
            throw 'Manifest-only selection did not preserve the chosen commands'
        }
        foreach ($tool in $starter.tools) {
            if (($tool.builds.architecture -join ',') -cne 'x86_64,aarch64') {
                throw "Manifest-only selection omitted a build for $($tool.name)"
            }
        }
        $cacheDirectory = Join-Path $env:W11TERM_DATA_DIR 'tools/cache/v1'
        if ([IO.Directory]::Exists($cacheDirectory) -and [IO.Directory]::GetFiles($cacheDirectory).Count) {
            throw 'Manifest-only selection cached a Linux build'
        }
        if ((Read-SavedFixtureProfile).tool_bundle) {
            throw 'Manifest-only selection authorized tool sync'
        }

        # A whitespace-only change preserves valid JSON but breaks the exact-byte pin.
        $digest = File-Sha256 $selectedManifest
        $managed = Join-Path $env:W11TERM_DATA_DIR "tools/bundles/$digest/linux-tools-jq,mdd,rg.json"
        if (![FixtureDialog]::SameFile($managed, $selectedManifest)) {
            throw 'The selected manifest is not the expected digest-addressed custom bundle'
        }
        $original = [IO.File]::ReadAllBytes($managed)
        try {
            [IO.File]::AppendAllText($managed, ' ')
            Click 'Review tool bundle'
            $null = Wait-Until 'local review rejects a changed built-in manifest' {
                $approve = Find-Element 'Approve tool sync' $button
                $approve -and !$approve.Current.IsEnabled -and
                    (Find-Element 'The built-in manifest changed. Select the preset again.')
            }
        } finally {
            [IO.File]::WriteAllBytes($managed, $original)
        }
    }

    Click 'Create bundle from local tools'
    Set-Field 'New bundle name' 'team-tools'
    Set-Field 'Linux command name' 'operator'
    foreach ($build in @(@('operator-x64', 'x86-64'), @('operator-arm','ARM64'))) {
        Pick-LinuxExecutable 'Add Linux executable' $build[0]
        $null = Wait-Until "detected $($build[1]) executable" { Find-Element "operator${dot}$($build[1])" }
    }
    Click 'Save new tool bundle'
    $picker = Wait-Until 'owned bundle save dialog' { Find-OwnedDialog 'Save new SSH tool bundle' }
    $null = Wait-Until 'accept new bundle file' { [FixtureDialog]::ClickButton($picker, 1) }
    $created = Join-Path $State 'tools.json'
    $null = Wait-Until 'new manifest selected before review' {
        $field = Find-Element 'Tool bundle manifest' $edit
        $field -and [FixtureDialog]::SameFile($created, $field.GetCurrentPattern($value).Current.Value)
    }
    $createdBundle = [IO.File]::ReadAllText($created) | ConvertFrom-Json
    if ($createdBundle.name -cne 'team-tools' -or $createdBundle.tools.name -cne 'operator' -or
        ($createdBundle.tools.builds.architecture -join ',') -cne 'x86_64,aarch64') {
        throw 'Created manifest did not contain the named command and both architectures'
    }
    foreach ($build in $createdBundle.tools.builds) {
        $source = if ([IO.Path]::IsPathRooted($build.path)) { $build.path } else { Join-Path $State $build.path }
        if ((File-Sha256 $source) -cne $build.sha256) {
            throw 'The saved manifest pin did not match the selected executable'
        }
    }
    Click 'Review tool bundle'
    $review = 'team-tools ' + [char]0x2192 + " test@example.test:22${dot}/home/test/.local/bin"
    $null = Wait-Until 'new local bundle was reviewed' { Find-Element $review }
    $originalPin = File-Sha256 $created
    Save-PinnedToolApproval 'team-tools' $originalPin
    $null = Wait-Until 'local bundle approval saved to the profile' {
        $tools = (Read-SavedFixtureProfile).tool_bundle
        $tools.name -ceq 'team-tools' -and $tools.manifest_sha256 -ceq $originalPin -and
            [FixtureDialog]::SameFile($created, $tools.bundle)
    }
    Click 'Revise selected tool bundle'
    $null = Wait-Until 'both previous builds loaded' {
        (Find-Element "operator${dot}x86-64") -and (Find-Element "operator${dot}ARM64")
    }
    Pick-LinuxExecutable 'Replace operator x86-64' 'operator-x64-next'
    Click 'Save bundle revision'
    $picker = Wait-Until 'owned save revision dialog' { Find-OwnedDialog 'Save new SSH tool bundle' }
    $null = Wait-Until 'save the separate bundle revision' { [FixtureDialog]::ClickButton($picker, 1) }
    $revision = Join-Path $State 'tools-revision.json'
    $null = Wait-Until 'revision selected and awaiting review' {
        $field = Find-Element 'Tool bundle manifest' $edit
        $approve = Find-Element 'Approve tool sync' $button
        $field -and $approve -and !$approve.Current.IsEnabled -and
            [FixtureDialog]::SameFile($revision, $field.GetCurrentPattern($value).Current.Value)
    }
    $tools = (Read-SavedFixtureProfile).tool_bundle
    if (![FixtureDialog]::SameFile($created, $tools.bundle) -or (File-Sha256 $created) -cne $originalPin) {
        throw 'Saving a revision changed the previously approved manifest or profile'
    }
    $revisionBundle = [IO.File]::ReadAllText($revision) | ConvertFrom-Json
    if ($revisionBundle.tools.builds[0].sha256 -cne (File-Sha256 (Join-Path $State 'operator-x64-next')) -or
        $revisionBundle.tools.builds[1].sha256 -cne $createdBundle.tools.builds[1].sha256) {
        throw 'The revision did not replace only the chosen build'
    }
    Click 'Review tool bundle'
    $null = Wait-Until 'new revision reviewed' { Find-Element $review }
    $replacementPin = $revisionBundle.tools.builds[0].sha256
    $retainedPin = $createdBundle.tools.builds[1].sha256
    Wait-ToolBuildReview "operator${dot}ARM64, x86-64" @(
        @{ Architecture = 'x86-64'; File = (Join-Path $State 'operator-x64-next'); Digest = $replacementPin }
        @{ Architecture = 'ARM64'; File = (Join-Path $State 'operator-arm'); Digest = $retainedPin }
    )
    $revisionPin = File-Sha256 $revision
    Save-PinnedToolApproval 'team-tools' $revisionPin
    $null = Wait-Until 'revision approval saved' {
        $tools = (Read-SavedFixtureProfile).tool_bundle
        $tools.name -ceq 'team-tools' -and [FixtureDialog]::SameFile($revision, $tools.bundle) -and
            $tools.manifest_sha256 -ceq $revisionPin
    }
    $checked = [System.Windows.Automation.ToggleState]::On
    $unchecked = [System.Windows.Automation.ToggleState]::Off
    (Wait-CheckBox 'Follow changes to the tool manifest' $unchecked).Toggle()
    $null = Wait-CheckBox 'Follow changes to the tool manifest' $checked
    Click 'Review tool bundle'
    Click 'Approve tool sync'
    $null = Wait-Until 'the tool approval follows the manifest' {
        Find-Element 'Tool sync follows changes to the manifest file.'
    }
    Click 'Save profile changes'
    $null = Wait-Until 'follow-manifest approval is saved without a pin' {
        $tools = (Read-SavedFixtureProfile).tool_bundle
        [FixtureDialog]::SameFile($revision, $tools.bundle) -and !$tools.manifest_sha256
    }
} finally {
    Close-FixtureApp $app
}
