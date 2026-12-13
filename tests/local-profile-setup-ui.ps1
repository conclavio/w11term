param([Parameter(Mandatory)][string]$Gui, [Parameter(Mandatory)][string]$Cli,
      [Parameter(Mandatory)][string]$State)
. (Join-Path $PSScriptRoot 'support/mixed-tab-layout.ps1')
Add-Type -Path (Join-Path $PSScriptRoot 'support/save-dialog.cs')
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
function Read-Field([string]$Name) {
    $item = Find-Element $Name $edit
    if ($item) { $item.GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern).Current.Value }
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

    $leaf = "Dev's [work] 100% " + [char]0x96ea
    $folder = Join-Path (Join-Path $State 'projects') $leaf
    $null = [IO.Directory]::CreateDirectory($folder)
    $exe = Join-Path $PSHOME 'powershell.exe'
    Click $new
    Set-Field 'Profile name' 'Project'
    Set-Field 'Executable' 'original.exe'
    Set-Field 'Starting directory' 'projects'
    foreach ($pair in @(@('Executable','Browse for executable'),@('Starting directory','Browse for starting directory'))) {
        $null = Wait-Until "compact browse control beside $($pair[0])" {
            $field = Find-Element $pair[0] $edit -Visible
            $browse = Find-Element $pair[1] $button -Visible
            $field -and $browse -and $browse.Current.BoundingRectangle.Left -ge $field.Current.BoundingRectangle.Right -and
                $browse.Current.BoundingRectangle.Top -lt $field.Current.BoundingRectangle.Bottom
        }
    }
    Click 'Browse for executable'
    $dialog = Wait-OwnedDialog 'Choose a local executable'
    $null = Wait-Until 'cancel executable selection' { [FixtureDialog]::ClickButton($dialog, 2) }
    $null = Wait-Until 'cancel keeps the original executable' {
        !(Find-OwnedDialog 'Choose a local executable') -and (Read-Field 'Executable') -ceq 'original.exe'
    }
    Click 'Browse for executable'
    $dialog = Wait-OwnedDialog 'Choose a local executable'
    Enter-OpenDialogPath $dialog $exe
    $null = Wait-Until 'choose PowerShell' { [FixtureDialog]::ClickButton($dialog, 1) }
    $null = Wait-Until 'absolute executable path in the draft' {
        (Read-Field 'Executable') -ieq $exe -and (Read-Field 'Starting directory') -ceq 'projects'
    }
    Click 'Browse for starting directory'
    $dialog = Wait-OwnedDialog 'Choose a starting directory'
    Select-DialogItem $dialog $leaf
    $null = Wait-Until 'choose working directory' { [FixtureDialog]::ClickButton($dialog, 1) }
    $null = Wait-Until 'project path in the draft' {
        [IO.Path]::GetFileName((Read-Field 'Starting directory')) -ceq $leaf
    }
    if ([IO.File]::ReadAllText($profiles) -cne $original -or @(Sessions).Count -ne 1) {
        throw 'Browsing changed the catalog or opened a shell'
    }
    Click 'Save profile'
    $null = Wait-Until 'return to settings after save' { Find-Element $new $button }
    $saved = ([IO.File]::ReadAllText($profiles) | ConvertFrom-Json).profiles.Project
    if ($saved.executable -ine $exe -or [FixtureDialog]::DirectoryPath($saved.cwd) -ine [FixtureDialog]::DirectoryPath($folder)) {
        throw "Unexpected saved executable or project folder $($saved.executable) / $($saved.cwd)"
    }
} finally {
    Close-FixtureApp $app
}
