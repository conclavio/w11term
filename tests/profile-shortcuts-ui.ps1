param([Parameter(Mandatory)][string]$Gui, [Parameter(Mandatory)][string]$Cli,
      [Parameter(Mandatory)][string]$State)
. (Join-Path $PSScriptRoot 'support/mixed-tab-layout.ps1')
Add-Type -Path (Join-Path $PSScriptRoot 'support/save-dialog.cs')
$original = [IO.File]::ReadAllText($profiles)
$ssh = ($original | ConvertFrom-Json).profiles.'palette-ssh'
$shell = New-Object -ComObject WScript.Shell
$dot = ' ' + [char]0xb7 + ' '
$command = 'Save Windows shortcut for profile' + [char]0x2026

$app = Start-Process -FilePath $Gui -ArgumentList @('--demo','--profiles',('"' + $profiles + '"')) -WindowStyle Hidden -PassThru -RedirectStandardError (Join-Path $State 'gui.log')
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
        Save-ComparisonDialog 'Save Windows shortcut' $path
        $null = Wait-Until "shortcut for $name" { [IO.File]::Exists($path) }
        if (@(Sessions).Count -ne 1 -or (Sessions).id -ne $initial) { throw 'Saving a shortcut launched a session' }
    }
} finally {
    Close-FixtureApp $app
}

foreach ($name in 'Palette PowerShell','palette-ssh') {
    $link = $shell.CreateShortcut((Join-Path $State "$name.lnk"))
    if (![FixtureDialog]::SameFile($link.TargetPath, $Gui) -or $link.Arguments -match '127\.0\.0\.1|--identity|--auth|NoProfile') {
        throw 'The link did not point at this executable or exposed launch details'
    }
    $app = Start-Process -FilePath $link.TargetPath -ArgumentList $link.Arguments -WorkingDirectory $link.WorkingDirectory -WindowStyle Hidden -PassThru -RedirectStandardError (Join-Path $State 'launch.log')
    try {
        $window = Wait-InputWindow
        $null = Wait-Until 'shortcut control pipe' { Test-Path -LiteralPath (Get-ControlManifestPath $app.Id) }
        $pane = Wait-Until "profile $name" { Sessions | Where-Object label -eq $name }
        if ($name -eq 'palette-ssh') { Wait-Text $pane.id 'ready' } else { Wait-Text $pane.id 'PS ' }
        if (@(Sessions).Count -ne 1) { throw 'Shortcut launched extra sessions' }
    } finally {
        Close-FixtureApp $app
    }
}
if ([IO.File]::ReadAllText($profiles) -cne $original) { throw 'Shortcut changed the catalog' }
