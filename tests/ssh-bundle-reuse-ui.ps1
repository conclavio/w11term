param([Parameter(Mandatory)][string]$Gui, [Parameter(Mandatory)][string]$Cli,
      [Parameter(Mandatory)][string]$State)
. (Join-Path $PSScriptRoot 'support/mixed-tab-layout.ps1')
. (Join-Path $PSScriptRoot 'support/profile-controls.ps1')
. (Join-Path $PSScriptRoot 'support/analysis.ps1')
Add-Type -Path (Join-Path $PSScriptRoot 'support/save-dialog.cs')

$edit = [System.Windows.Automation.ControlType]::Edit
$value = [System.Windows.Automation.ValuePattern]::Pattern
$dot = ' ' + [char]0xb7 + ' '
$promptFile = Join-Path $State 'prompt.json'
$manifest = Join-Path $State 'tools.json'
$original = [IO.File]::ReadAllText($profiles)
$east = ($original | ConvertFrom-Json).profiles.East
$promptPin = $east.dotfiles.bundle_sha256
$toolPin = $east.tool_bundle.manifest_sha256

function Assert-Unapproved([string]$Disable) {
    $control = Find-Element $Disable $button
    if (!$control -or $control.Current.IsEnabled) { throw "Selection unexpectedly enabled '$Disable'" }
    if ([IO.File]::ReadAllText($profiles) -cne $original) { throw 'Reuse changed the saved catalog' }
}

function Select-SavedBundle([string]$Trigger, [string]$Item, [string]$Field, [string]$Path,
                            [string]$HomeField, [string]$KeyField, [string]$Disable) {
    Set-Field $HomeField '/srv/west'
    $keyBefore = Read-AnalysisField $KeyField
    $null = Wait-ProfileControl $Trigger $button
    Invoke-NativeFlyoutAction $Trigger $Item $Item -VisibleItem
    $null = Wait-Until "'$Field' points at the selected local bundle" {
        $inputField = Find-Element $Field $edit
        $inputField -and [FixtureDialog]::SameFile($Path, $inputField.GetCurrentPattern($value).Current.Value)
    }
    if ((Read-AnalysisField $HomeField) -cne '/srv/west' -or
        (Read-AnalysisField $KeyField) -cne $keyBefore) { throw "Reuse replaced West's SSH account settings" }
    Assert-Unapproved $Disable
}

$app = Start-Process -FilePath $Gui -ArgumentList @('--demo','--profiles',('"' + $profiles + '"')) -WindowStyle Hidden -PassThru -RedirectStandardError (Join-Path $State 'gui.log')
try {
    $window = Wait-InputWindow
    Invoke-TabMenuAction 'Settings'
    Click 'Edit profile West'
    $null = Wait-Until 'the receiving SSH profile editor is ready' { Find-Element 'SSH dotfiles' }
    Set-NativeExpansion 'SSH dotfiles' $true
    Select-SavedBundle 'Reuse saved dotfiles bundle' ("East" + $dot + "Bash" + $dot + "prompt.json") 'Dotfiles bundle' $promptFile 'Remote SFTP home' 'Dotfiles host-key fingerprint' 'Disable dotfiles sync'

    $promptText = [IO.File]::ReadAllText($promptFile)
    [IO.File]::WriteAllText($promptFile, $promptText.Replace('PS1=original', 'PS1=changed'))
    Click 'Approve dotfiles sync'
    $null = Wait-Until 'approval rejects changes to the selected Bash prompt' {
        Get-NativeTextLabels | Where-Object { $_.Contains("does not reproduce version $promptPin") }
    }
    Assert-Unapproved 'Disable dotfiles sync'
    [IO.File]::WriteAllText($promptFile, $promptText)
    Click 'Approve dotfiles sync'
    $null = Wait-Until 'only the restored pinned prompt is approved for West' {
        (Find-Element "Approved for admin@west.example.test:2222$dot/srv/west") -and
            (Find-Element "Pinned dotfile version $promptPin")
    }
    Set-NativeExpansion 'SSH dotfiles' $false
    Set-NativeExpansion 'SSH tools' $true
    Select-SavedBundle 'Reuse saved tool bundle' ("East" + $dot + "portable" + $dot + "tools.json") 'Tool bundle manifest' $manifest 'Tool bundle SFTP home' 'Tool bundle host-key fingerprint' 'Disable tool sync'

    # Keep the parsed builds identical. The tool pin covers every manifest byte.
    $bytes = [IO.File]::ReadAllBytes($manifest)
    [IO.File]::AppendAllText($manifest, ' ')
    Click 'Review tool bundle'
    $null = Wait-Until 'local review rejects changed bytes under a saved manifest pin' {
        Get-NativeTextLabels | Where-Object { $_ -clike '*tool manifest differs from the saved profile*SHA-256 pin*' }
    }
    Assert-Unapproved 'Disable tool sync'
    if ((Find-Element 'Approve tool sync' $button).Current.IsEnabled) { throw 'Changed manifest allowed approval' }
    [IO.File]::WriteAllBytes($manifest, $bytes)
    Click 'Review tool bundle'
    $null = Wait-Until 'the reviewed manifest matches East' { Find-Element "Reviewed manifest SHA-256 $toolPin" }
    Assert-Unapproved 'Disable tool sync'
    Click 'Approve tool sync'
    $null = Wait-Until 'West has a pinned draft tool approval' { Find-Element "Pinned manifest SHA-256 $toolPin" }
    if ([IO.File]::ReadAllText($profiles) -cne $original) { throw 'Approval persisted before explicit save' }
    # Invoke returns before the editor handles Save. Let it finish replacing
    # the catalog before opening the file, then check each saved value once.
    $null = Wait-ProfileControl 'Save profile changes' $button -Invoke
    $null = Wait-Until 'West confirms saving both bundle approvals' { Find-Element 'Changes saved.' }
    $west = Wait-Until 'the saved West profile is readable' {
        (Read-AtomicFixtureJson $profiles).profiles.West
    }
    if ($west.dotfiles.bundle_sha256 -cne $promptPin) { throw 'The saved Bash content pin changed' }
    if ($west.tool_bundle.manifest_sha256 -cne $toolPin) { throw 'The saved tool manifest pin changed' }
    if (![FixtureDialog]::SameFile($promptFile, $west.dotfiles.bundle)) { throw 'The saved dotfiles path changed' }
    if (![FixtureDialog]::SameFile($manifest, $west.tool_bundle.bundle)) { throw 'The saved tool manifest path changed' }
} finally {
    Close-FixtureApp $app
}
