param([Parameter(Mandatory)][string]$Gui, [Parameter(Mandatory)][string]$Cli,
      [Parameter(Mandatory)][string]$State)
. (Join-Path $PSScriptRoot 'support/mixed-tab-layout.ps1')
$edit = [System.Windows.Automation.ControlType]::Edit
$section = 'Terminal and appearance'
$new = 'New local shell profile' + [char]0x2026
$original = [IO.File]::ReadAllText($profiles)
function Click([string]$Name) {
    Invoke-Button (Wait-Until "enabled $Name" {
        $item = Find-Element $Name $button
        if ($item -and $item.Current.IsEnabled) { $item }
    })
}
function Set-Field([string]$Name, [string]$Text) {
    $null = Wait-Until "value for $Name" {
        $item = Find-Element $Name $edit
        if (!$item) { return }
        $provider = $item.GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern)
        if ($provider.Current.Value -ceq $Text) { return $true }
        $provider.SetValue($Text)
    }
}
function Check-Footer([bool]$Enabled, [string]$Hint) {
    $null = Wait-Until "visible save bar, enabled=$Enabled, hint=$Hint" {
        $save = Find-Element 'Save profile' $button -Visible
        $cancel = Find-Element 'Cancel' $button -Visible
        $save -and $cancel -and $save.Current.IsEnabled -eq $Enabled -and
            $save.Current.BoundingRectangle.Right -le $cancel.Current.BoundingRectangle.Left -and
            (!$Hint -or (Find-Element $Hint -Visible))
    }
}
$app = Start-Process -FilePath $Gui -ArgumentList @('--demo','--profiles',('"' + $profiles + '"'),'--cols','80','--rows','24') -WindowStyle Hidden -PassThru -RedirectStandardError (Join-Path $State 'gui.log')
try {
    $window = Wait-InputWindow
    Run-Palette 'Settings'
    Set-Field 'Search settings' 'New local shell profile'
    Click $new
    Check-Footer $false 'Enter a profile name.'
    foreach ($name in 'Profile name','Executable','Starting directory') {
        $null = Wait-Until "$name visible before scrolling" { Find-Element $name $edit -Visible }
    }
    $null = Wait-Until 'terminal settings start collapsed' {
        (Get-NativeExpander $section).Current.ExpandCollapseState -eq 'Collapsed'
    }
    Set-Field 'Profile name' 'Project'
    Check-Footer $false 'Enter the executable for this profile.'
    Set-Field 'Executable' 'powershell.exe'
    Check-Footer $true
    Click 'Add argument'
    Set-Field 'Argument 1' '-NoLogo'
    Set-NativeExpansion $section $true
    Set-Field 'Terminal text size' 'bad'
    Set-NativeExpansion $section $false
    Click 'Save profile'
    $null = Wait-Until 'save reveals the invalid collapsed section' {
        (Get-NativeExpander $section).Current.ExpandCollapseState -eq 'Expanded' -and
            ((Get-NativeTextLabels) -like 'Terminal and appearance *Enter a whole text size*')
    }
    Check-Footer $true
    Click 'Cancel'
    $null = Wait-Until 'return to settings after cancel' { Find-Element $new $button }
    if ([IO.File]::ReadAllText($profiles) -cne $original) { throw 'Edited the profile catalog on cancel' }
} finally {
    Close-FixtureApp $app
}
