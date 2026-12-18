param([Parameter(Mandatory)][string]$Gui, [Parameter(Mandatory)][string]$Cli,
      [Parameter(Mandatory)][string]$State)
. (Join-Path $PSScriptRoot 'support/mixed-tab-layout.ps1')
Add-Type -Path (Join-Path $PSScriptRoot 'support/save-dialog.cs')

$tab = [System.Windows.Automation.ControlType]::TabItem
$edit = [System.Windows.Automation.ControlType]::Edit
$value = [System.Windows.Automation.ValuePattern]::Pattern
$selection = [System.Windows.Automation.SelectionItemPattern]::Pattern
$on = [System.Windows.Automation.ToggleState]::On
$off = [System.Windows.Automation.ToggleState]::Off
$westScrollback = 16543
$dot = ' ' + [char]0xb7 + ' '
$candidate = Join-Path $State 'revision.json'
$previous = Join-Path $State 'previous.json'
$receipt = Join-Path $State 'Approved rollout.json'
$oldCatalog = [IO.File]::ReadAllText($profiles)
$oldCandidate = [IO.File]::ReadAllText($candidate)
$oldBundle = [IO.File]::ReadAllText($previous)
$digest = ((& $Cli inspect-dotfiles-bundle $candidate --shell bash | ConvertFrom-Json).result.shells[0]).bundle_sha256
$oldPin = ((& $Cli inspect-dotfiles-bundle $previous --shell bash | ConvertFrom-Json).result.shells[0]).bundle_sha256

function Wait-Control([string]$Name, $Type = $button) {
    $search = @{ scroll = $null }
    Wait-Until "enabled visible '$Name'" {
        $control = Find-Element $Name $Type
        if ($control -and $control.Current.IsEnabled) {
            if (!$control.Current.IsOffscreen) { return $control }
            Move-NativeControlIntoView $control $search
        }
    }
}
function Click([string]$Name, $Type = $button) { Invoke-Button (Wait-Control $Name $Type) }
function Save-ProfileDraft {
    Invoke-Button (Wait-Until 'the profile save action is enabled' {
        $save = Find-Element 'Save profile changes' $button
        if ($save -and $save.Current.IsEnabled) { $save }
    })
}
function Select-Tab([string]$Name) {
    # Tab creation and selection can straddle a layout pass during shell startup.
    # Reacquire the tab while it settles without invoking a menu command twice.
    $null = Wait-Until "selected '$Name' tab" {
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
function Wait-WestDraft([string]$ExpectedBundle) {
    $null = Wait-Until "the West draft keeps its scrollback edit and approval for '$ExpectedBundle'" {
        $name = Find-Element 'Profile name' $edit
        $bundle = Find-Element 'Dotfiles bundle' $edit
        $scrollback = Find-Element 'Scrollback lines' $edit
        $name -and $bundle -and $scrollback -and
            $name.GetCurrentPattern($value).Current.Value -ceq 'West' -and
            $bundle.GetCurrentPattern($value).Current.Value -ceq $ExpectedBundle -and
            $scrollback.GetCurrentPattern($value).Current.Value -ceq [string]$westScrollback -and
            (Find-Element "Approved for operator@west.example.test:22${dot}/home/operator")
    }
}
function Open-RolloutReceipt([string]$Path) {
    Click 'Review rollout receipt'
    $dialog = Wait-OwnedDialog 'Open dotfile rollout receipt'
    $null = Wait-Until 'enter the rollout receipt filename' { [FixtureDialog]::SetFilename($dialog, $Path, '') }
    $null = Wait-Until 'open the rollout receipt' { [FixtureDialog]::ClickButton($dialog, 1) }
}
function Confirm-PromptFragment([string]$Label, [string]$Expected) {
    Set-NativeExpansion $Label $true
    $null = Wait-Until "'$Label' shows the complete prompt" {
        Get-NativeTextLabels | Where-Object { $_.TrimEnd([char[]]@(13, 10)) -ceq $Expected }
    }
    Set-NativeExpansion $Label $false
}
function Confirm-RestoredPrompt {
    Confirm-PromptFragment 'East restored prompt fragment' 'PS1=before'
    if (Find-Element 'West restored prompt fragment') {
        throw 'The missing Fish bundle was shown as a restorable fragment'
    }
}

$app = Start-Process -FilePath $Gui -ArgumentList @('--profiles',('"' + $profiles + '"'),'--profile','"Fixture local"') -WindowStyle Hidden -PassThru -RedirectStandardError (Join-Path $State 'gui.log')
try {
    $window = Wait-InputWindow
    Invoke-TabMenuAction 'Settings'
    Select-Tab 'Settings'
    Click 'Edit profile West'
    Set-NativeExpansion 'Terminal and appearance' $true
    $scrollback = Wait-Control 'Scrollback lines' $edit
    $scrollback.SetFocus()
    $null = Wait-Until 'the West scrollback field is focused' {
        $field = Find-Element 'Scrollback lines' $edit
        $field -and $field.Current.HasKeyboardFocus
    }
    (Find-Element 'Scrollback lines' $edit).GetCurrentPattern($value).SetValue([string]$westScrollback)
    Set-NativeExpansion 'SSH dotfiles' $true
    Wait-WestDraft $previous

    Select-Tab 'Settings'
    Click 'Edit profile East'
    Set-NativeExpansion 'SSH dotfiles' $true
    $bundle = Wait-Control 'Dotfiles bundle' $edit
    $bundle.GetCurrentPattern($value).SetValue($candidate)
    $null = Wait-Until 'the revision is selected in the editor' {
        (Find-Element 'Dotfiles bundle' $edit).GetCurrentPattern($value).Current.Value -ceq $candidate
    }

    $null = Wait-Control 'Roll out to saved profiles'
    $null = Wait-Until 'five named dotfile bundle controls fit in one non-overlapping row' {
        try {
            $previousBox = $null
            foreach ($name in 'Browse for dotfiles bundle', 'Create dotfiles bundle',
                     'Revise selected dotfiles bundle', 'Roll out to saved profiles', 'Review rollout receipt') {
                $control = Find-Element $name $button -Visible
                if (!$control -or !$control.Current.IsEnabled) { return }
                $box = $control.Current.BoundingRectangle
                if ($box.Width -le 0 -or $box.Height -le 0) { return }
                if ($previousBox -and ($box.Left -lt $previousBox.Right -or
                    $box.Top -ge $previousBox.Bottom -or $box.Bottom -le $previousBox.Top)) { return }
                $previousBox = $box
            }
            return $true
        } catch {
            if (!(Test-RetiredNativeProvider $_)) { throw }
        }
    }
    Click 'Roll out to saved profiles'
    $null = Wait-CheckBox 'Rollout profile Other' $off
    (Wait-CheckBox 'Rollout profile East' $off).Toggle()
    $null = Wait-CheckBox 'Rollout profile East' $on
    (Wait-CheckBox 'Rollout profile West' $off).Toggle()
    $null = Wait-CheckBox 'Rollout profile West' $on
    Click 'Review selected rollout profiles'
    $null = Wait-Until 'the Bash digest appears in the review' { Find-Element "Proposed digest $digest" }
    $null = Wait-Until 'the review identifies the pin and the unavailable Fish baseline' {
        (Find-Element 'Compared with the approved pinned version.') -and
            (Find-Element 'The approved bundle could not be verified. Showing proposed fragments.')
    }
    Confirm-PromptFragment 'East proposed prompt fragment' 'PS1=reviewed'
    Set-NativeExpansion 'East prompt changes' $true
    $null = Wait-Until 'the reviewed Bash lines show the old and new prompts' {
        Get-NativeTextLabels | Where-Object { $_.Contains('Removed line 1') -and $_.Contains('PS1=before') -and
            $_.Contains('Added line 1') -and $_.Contains('PS1=reviewed') }
    }
    Set-NativeExpansion 'West prompt changes' $true
    $null = Wait-Until 'a missing baseline shows only the proposed Fish prompt' {
        Get-NativeTextLabels | Where-Object { $_.Contains('Proposed line 1') -and $_.Contains('set -g fish_greeting reviewed') }
    }
    if ([IO.File]::ReadAllText($profiles) -cne $oldCatalog) { throw 'Preview changed the catalog' }

    [IO.File]::WriteAllText($candidate, $oldCandidate.Replace('PS1=reviewed', 'PS1=edited'))
    Click 'Apply reviewed rollout'
    $null = Wait-Until 'the rollout rejected the changed revision' {
        Find-Element 'The candidate, baseline, or profile approvals changed. Preview the rollout again.'
    }
    if ([IO.File]::ReadAllText($profiles) -cne $oldCatalog) { throw 'Stale rollout changed the catalog' }
    [IO.File]::WriteAllText($candidate, $oldCandidate)
    Click 'Review selected rollout profiles'
    Click 'Apply reviewed rollout'
    $null = Wait-Until 'the reviewed profiles were saved together' { Find-Element 'Updated dotfiles in 2 saved SSH profiles.' }
    $null = Wait-Until 'the reviewed catalog updates are on disk' {
        $saved = ([IO.File]::ReadAllText($profiles) | ConvertFrom-Json).profiles
        $saved.East.dotfiles.bundle -ceq $candidate -and $saved.East.dotfiles.bundle_sha256 -ceq $digest -and
            $saved.West.dotfiles.bundle -ceq $candidate -and !$saved.West.dotfiles.bundle_sha256 -and
            $saved.Other.dotfiles.bundle -ceq 'previous.json'
    }
    $rolledOut = [IO.File]::ReadAllText($profiles)

    Select-Tab 'Edit West'
    Wait-WestDraft $candidate
    Select-Tab 'Edit East'
    Click 'Save rollout receipt'
    $dialog = Wait-OwnedDialog 'Save dotfile rollout receipt'
    $suggested = Get-ExportSuggestion $dialog 'dotfile-rollout.json'
    $null = Wait-Until 'cancel the receipt picker' { [FixtureDialog]::ClickButton($dialog, 2) }
    $null = Wait-Control 'Save rollout receipt'
    if ([IO.File]::Exists((Join-Path $State $suggested))) { throw 'Canceled picker wrote a receipt' }

    Click 'Save rollout receipt'
    $dialog = Wait-OwnedDialog 'Save dotfile rollout receipt'
    $null = Wait-Until 'enter a draft receipt filename' { [FixtureDialog]::SetCommonDialogFilename($dialog, "$receipt.draft") }
    $null = Wait-Until 'choose the receipt filename' { [FixtureDialog]::SetCommonDialogFilename($dialog, $receipt) }
    $null = Wait-Until 'save the receipt' { [FixtureDialog]::ClickButton($dialog, 1) }
    $null = Wait-Until 'receipt is published and its destination is shown' {
        if ([IO.File]::Exists($receipt)) {
            $prefix = 'Saved rollout receipt ' + [char]0xb7 + ' '
            Get-NativeTextLabels | Where-Object {
                $_.StartsWith($prefix) -and [FixtureDialog]::SameFile($receipt, $_.Substring($prefix.Length))
            }
        }
    }
    $preview = & $Cli rollback-dotfiles-profiles $receipt | ConvertFrom-Json
    $east = $preview.result.profiles | Where-Object profile -eq 'East'
    $west = $preview.result.profiles | Where-Object profile -eq 'West'
    if (!$preview.ok -or $preview.result.applied -or $preview.result.changed_profiles -ne 2 -or
        $east.restore.bundle_sha256 -cne $oldPin -or $east.restore_status -cne 'matches-pin' -or
        $west.restore_status -cne 'bundle-unavailable') {
        throw 'The exported receipt did not produce the expected CLI rollback review'
    }
    if ([IO.File]::ReadAllText($profiles) -cne $rolledOut) { throw 'Receipt export or preview changed the catalog' }

    Click 'Review rollback'
    $null = Wait-Until 'the rollback preview shows the old pin and unavailable Fish bundle' {
        (Find-Element "Restore pin $oldPin") -and
            (Find-Element 'The previous bundle matches its pin.') -and
            (Find-Element 'The previous bundle is unavailable for this shell.')
    }
    Confirm-RestoredPrompt
    if ([IO.File]::ReadAllText($profiles) -cne $rolledOut) { throw 'Rollback preview changed the catalog' }
    [IO.File]::WriteAllText($previous, $oldBundle.Replace('PS1=before', 'PS1=changed'))
    Click 'Apply reviewed rollback'
    $null = Wait-Until 'rollback rejects a changed previous bundle' {
        Find-Element 'The rollback files or approvals changed. Preview the rollback again.'
    }
    if ([IO.File]::ReadAllText($profiles) -cne $rolledOut) { throw 'Stale rollback changed the catalog' }
    [IO.File]::WriteAllText($previous, $oldBundle)
    Click 'Close dotfile rollout'

    Click 'Review rollout receipt'
    $dialog = Wait-OwnedDialog 'Open dotfile rollout receipt'
    $null = Wait-Until 'cancel the open receipt picker' { [FixtureDialog]::ClickButton($dialog, 2) }
    $null = Wait-Control 'Review rollout receipt'

    $otherCatalog = Join-Path $State 'other-profiles.json'
    $otherReceipt = Join-Path $State 'Other rollout.json'
    [IO.File]::WriteAllText($otherCatalog, $rolledOut)
    $savedReceipt = [IO.File]::ReadAllText($receipt)
    $otherReply = $savedReceipt | ConvertFrom-Json
    $otherReply.result.profiles_path = $otherCatalog
    [IO.File]::WriteAllText($otherReceipt, ($otherReply | ConvertTo-Json -Depth 25))
    Open-RolloutReceipt $otherReceipt
    $null = Wait-Until 'the window rejects an edited receipt catalog' {
        Get-NativeTextLabels | Where-Object { $_ -like '*Rollout receipt authentication failed.*' }
    }
    if ([IO.File]::ReadAllText($profiles) -cne $rolledOut -or
        [IO.File]::ReadAllText($otherCatalog) -cne $rolledOut) {
        throw 'Reviewing a receipt with an edited catalog path changed a catalog'
    }
    Click 'Close rollout receipt'

    Open-RolloutReceipt $receipt
    $null = Wait-Until 'the reopened receipt shows the previous pin and missing Fish bundle' {
        (Find-Element "Restore pin $oldPin") -and
            (Find-Element 'The previous bundle matches its pin.') -and
            (Find-Element 'The previous bundle is unavailable for this shell.')
    }
    Confirm-RestoredPrompt
    if ([IO.File]::ReadAllText($profiles) -cne $rolledOut) { throw 'Reviewing the reopened receipt changed the catalog' }

    $alternateBundle = Join-Path $State 'Alternate baseline.json'
    [IO.File]::WriteAllText($alternateBundle, $oldBundle)
    $editedReceipt = $savedReceipt | ConvertFrom-Json
    ($editedReceipt.result.profiles | Where-Object profile -eq 'East').previous.bundle = $alternateBundle
    [IO.File]::WriteAllText($receipt, ($editedReceipt | ConvertTo-Json -Depth 25))
    Click 'Apply reviewed rollback'
    $null = Wait-Until 'apply rejects a receipt changed after review' {
        Get-NativeTextLabels | Where-Object { $_ -like '*Rollout receipt authentication failed.*' }
    }
    if ([IO.File]::ReadAllText($profiles) -cne $rolledOut) { throw 'An edited receipt changed the catalog' }
    [IO.File]::WriteAllText($receipt, $savedReceipt)
    Click 'Review receipt again'
    Click 'Apply reviewed rollback'
    $null = Wait-Until 'the previous approvals were restored together' { Find-Element 'Restored dotfiles in 2 saved SSH profiles.' }
    $saved = ([IO.File]::ReadAllText($profiles) | ConvertFrom-Json).profiles
    if ($saved.East.dotfiles.bundle -cne $previous -or $saved.East.dotfiles.bundle_sha256 -cne $oldPin -or
        $saved.West.dotfiles.bundle -cne $previous -or $saved.West.dotfiles.bundle_sha256 -or
        $saved.Other.dotfiles.bundle -cne 'previous.json') {
        throw 'The rollback did not restore the selected approvals while preserving the unchecked profile'
    }
    Click 'Close rollout receipt'
    $null = Wait-Until 'the initiating draft shows its restored pin' { Find-Element "Pinned dotfile version $oldPin" }
    Save-ProfileDraft
    $null = Wait-Until 'the initiating draft can still be saved' { Find-Element 'Changes saved.' }

    Select-Tab 'Edit West'
    Wait-WestDraft $previous
    Save-ProfileDraft
    $saved = Wait-Until 'the existing West draft saves its scrollback edit after rollback' {
        if (Find-Element 'Changes saved.') {
            $catalog = ([IO.File]::ReadAllText($profiles) | ConvertFrom-Json).profiles
            if ($catalog.West.scrollback_lines -eq $westScrollback) { $catalog }
        }
    }
    if ($saved.West.dotfiles.bundle -cne $previous -or $saved.West.dotfiles.bundle_sha256 -or
        $saved.East.dotfiles.bundle -cne $previous -or $saved.East.dotfiles.bundle_sha256 -cne $oldPin -or
        $saved.Other.dotfiles.bundle -cne 'previous.json') {
        throw 'Saving the West draft lost its edit or altered a restored dotfiles approval'
    }
} finally {
    if ($app) { Close-FixtureApp $app }
}
