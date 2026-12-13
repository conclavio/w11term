param([Parameter(Mandatory)][string]$Gui, [Parameter(Mandatory)][string]$Cli,
      [Parameter(Mandatory)][string]$State)
. (Join-Path $PSScriptRoot 'support/mixed-tab-layout.ps1')
Add-Type -Path (Join-Path $PSScriptRoot 'support/save-dialog.cs')
Add-Type -Path (Join-Path $PSScriptRoot 'support/window-bounds.cs')
$original = [IO.File]::ReadAllText($profiles)
$ssh = ($original | ConvertFrom-Json).profiles.'palette-ssh'
$shell = New-Object -ComObject WScript.Shell
$dot = ' ' + [char]0xb7 + ' '
$command = 'Save Windows shortcut for profile' + [char]0x2026

$options = @('--demo','--profiles',('"' + $profiles + '"'),'--window-name','Operations',
    '--summon-key','Ctrl+Alt+Shift+F17','--drop-down=60','--drop-down-auto-hide','--focus-mode','--always-on-top')
$app = Start-Process -FilePath $Gui -ArgumentList $options -WindowStyle Hidden -PassThru -RedirectStandardError (Join-Path $State 'gui.log')
try {
    $window = Wait-InputWindow
    $null = Wait-Until 'control pipe' { Test-Path -LiteralPath (Get-ControlManifestPath $app.Id) }
    $initial = (Sessions).id
    foreach ($name in 'Palette PowerShell','palette-ssh') {
        if ($name -eq 'palette-ssh') {
            Run-PaletteAfterDialog $command
            $detail = "$($ssh.user)@$($ssh.host):$($ssh.port)"
            $query = "$($ssh.port)"
        } else {
            Run-Palette $command
            $detail = 'Local'
            $query = 'Palette PowerShell'
        }
        $field = Wait-PickerEditor 'Search profiles for a Windows shortcut' 'shortcut profile picker'
        $field.GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern).SetValue($query)
        $null = Wait-Until "picker row for $name" { Find-Element "$name$dot$detail" $button -Visible }
        Press-Key 13
        $path = Join-Path $State "$name.lnk"
        $dialog = Wait-OwnedDialog 'Save Windows shortcut'
        foreach ($label in 'Window name (Operations)','Summon key (Ctrl+Alt+Shift+F17)','Drop-down (60%, auto-hide)','Focus mode','Always on top') {
            $null = Wait-Until "'$label' starts unchecked" {
                [FixtureDialog]::CheckButtonState($dialog, $label) -eq 0
            }
            if ($name -eq 'palette-ssh') {
                $null = Wait-Until "include '$label'" { [FixtureDialog]::SetCheckButton($dialog, $label) }
            }
        }
        Save-ComparisonDialog 'Save Windows shortcut' $path
        $null = Wait-Until "shortcut for $name" { [IO.File]::Exists($path) }
        if (@(Sessions).Count -ne 1 -or (Sessions).id -ne $initial) { throw 'Saving a shortcut launched a session' }
    }
} finally {
    Close-FixtureApp $app
}

foreach ($name in 'Palette PowerShell','palette-ssh') {
    $path = Join-Path $State "$name.lnk"
    $link = $shell.CreateShortcut($path)
    if (![FixtureDialog]::SameFile($link.TargetPath, $Gui) -or $link.Arguments -match '127\.0\.0\.1|--identity|--auth|NoProfile') {
        throw 'The link did not point at this executable or exposed launch details'
    }
    $app = Start-Process -FilePath $path -WindowStyle Hidden -PassThru
    try {
        $window = Wait-InputWindow
        $null = Wait-Until 'shortcut control pipe' { Test-Path -LiteralPath (Get-ControlManifestPath $app.Id) }
        $pane = Wait-Until "profile $name" { Sessions | Where-Object label -eq $name }
        if ($name -eq 'palette-ssh') { Wait-Text $pane.id 'ready' } else { Wait-Text $pane.id 'PS ' }
        $owner = (Control @('list-windows')).windows | Where-Object window_id -eq $pane.window_id
        if ($name -eq 'palette-ssh') {
            if ($owner.name -cne 'Operations' -or $owner.summon_shortcut -cne 'Ctrl+Alt+Shift+F17' -or
                $owner.mode -cne 'drop_down' -or $owner.height_percent -ne 60 -or !$owner.auto_hide) {
                throw "The selected options did not reopen with SSH. $($link.Arguments)"
            }
            $null = Wait-Until 'shortcut restored both compact chrome and topmost state' {
                [WindowBounds]::IsTopmost($window) -and (Find-Element 'Exit focus mode' $button -Visible)
            }
        } elseif ($owner.name -or $owner.summon_shortcut -or $owner.mode -cne 'normal' -or
            [WindowBounds]::IsTopmost($window) -or (Find-Element 'Exit focus mode' $button -Visible)) {
            throw 'Unchecked window options affected the local shortcut'
        }
        if (@(Sessions).Count -ne 1) { throw 'Shortcut launched extra sessions' }
    } finally {
        Close-FixtureApp $app
    }
}
if ([IO.File]::ReadAllText($profiles) -cne $original) { throw 'Shortcut changed the catalog' }
