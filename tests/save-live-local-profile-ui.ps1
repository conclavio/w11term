param([Parameter(Mandatory)][string]$Gui, [Parameter(Mandatory)][string]$Cli,
      [Parameter(Mandatory)][string]$State)
. (Join-Path $PSScriptRoot 'support/mixed-tab-layout.ps1')
Add-Type -Path (Join-Path $PSScriptRoot 'support/save-dialog.cs')
$menu = [System.Windows.Automation.ControlType]::MenuItem
$edit = [System.Windows.Automation.ControlType]::Edit
$save = 'Save local shell as profile' + [char]0x2026
$original = [IO.File]::ReadAllText($profiles)
$name = 'Project console'
$project = Join-Path $State ("Team's work # " + [char]0x96ea)
$env:W11TERM_LATER = Join-Path $State 'Later'
$null = [IO.Directory]::CreateDirectory($project)
$null = [IO.Directory]::CreateDirectory($env:W11TERM_LATER)
[IO.File]::WriteAllText((Join-Path $project 'expected.txt'), 'original-project')
[IO.File]::WriteAllText((Join-Path $env:W11TERM_LATER 'expected.txt'), 'later-project')
function Name-Field {
    $field = Wait-Until 'profile name entry' { Find-Element 'Profile name' $edit }
    $field.GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern)
}
function Click([string]$Name) {
    Invoke-Button (Wait-Until "enabled $Name" {
        $item = Find-Element $Name $button
        if ($item -and $item.Current.IsEnabled) { $item }
    })
}
function Shell-Command([int]$Pane, [string]$Line) {
    $wire = [Convert]::ToBase64String([Text.Encoding]::UTF8.GetBytes($Line + [char]13))
    $null = Control @('send-text','--pane',"$Pane",'--no-paste','--base64',$wire)
}
function Read-Process([int]$Pane, [string]$Stage, [string]$Folder) {
    Shell-Command $Pane ('"' + $Stage + '-" + $PID + "-" + [IO.File]::ReadAllText([IO.Path]::Combine($PWD.ProviderPath,"expected.txt"))')
    $pattern = "$Stage-([0-9]+)-$Folder"
    $reply = Control @('wait-for-text','--pane',"$Pane",'--timeout','15','--regex',$pattern)
    [regex]::Match($reply.text, $pattern).Groups[1].Value
}
$app = Start-Process -FilePath $Gui -ArgumentList @('--profiles',('"' + $profiles + '"'),'--directory',('"' + $project + '"')) -WindowStyle Hidden -PassThru -RedirectStandardError (Join-Path $State 'gui.log')
try {
    $window = Wait-InputWindow
    $null = Wait-Until 'control pipe' { Test-Path -LiteralPath (Get-ControlManifestPath $app.Id) }
    $first = Sessions | Where-Object active
    Wait-Text $first.id 'PS '
    $originalProcess = Read-Process $first.id 'first' 'original-project'
    Shell-Command $first.id 'Set-Location -LiteralPath $env:W11TERM_LATER'
    Wait-Text $first.id 'Later>'
    Invoke-NativeMenuAction 'Tab menu' $save -Submenu 'SSH & profiles'
    (Name-Field).SetValue('Discarded')
    Click 'Cancel'
    $null = Wait-Until 'dialog closes' { !(Find-Element 'Profile name' $edit) }
    if ([IO.File]::ReadAllText($profiles) -cne $original) { throw 'Cancel wrote a profile' }
    Run-PaletteAfterDialog $save
    (Name-Field).SetValue('Windows PowerShell')
    Click 'Save profile'
    $null = Wait-Until 'built-in profile name conflict' { Find-Element 'Profile Windows PowerShell already exists' }
    if ([IO.File]::ReadAllText($profiles) -cne $original) { throw 'Name conflict changed the catalog' }
    (Name-Field).SetValue($name)
    Click 'Save profile'
    $null = Wait-Until 'same shell associated with the profile' {
        $session = Sessions | Where-Object id -eq $first.id
        $session.active -and $session.label -ceq $name -and $session.tab_id -eq $first.tab_id
    }
    if ((Read-Process $first.id 'after' 'later-project') -ne $originalProcess) { throw 'Shell was replaced' }
    $saved = ([IO.File]::ReadAllText($profiles) | ConvertFrom-Json).profiles.$name
    if ($saved.backend -ne 'local' -or $saved.executable -ine (Join-Path $PSHOME 'powershell.exe') -or
        [FixtureDialog]::DirectoryPath($saved.cwd) -ine [FixtureDialog]::DirectoryPath($project)) {
        throw 'The profile lost the launch folder or system shell'
    }
    $disabled = Get-NativeMenuAction 'Tab menu' $save -Submenu 'SSH & profiles' -AllowDisabled
    if ($disabled.Current.IsEnabled) { throw 'Already named shell offered to save again' }
    Press-Key 27
    $child = (Control @('open','--profile',$name,'--activate')).pane
    Wait-Text $child 'PS '
    if ((Read-Process $child 'reopen' 'original-project') -eq $originalProcess) { throw 'Expected a new shell' }
} finally {
    Close-FixtureApp $app
}
