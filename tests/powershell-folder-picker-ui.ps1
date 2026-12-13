param([Parameter(Mandatory)][string]$Gui, [Parameter(Mandatory)][string]$Cli,
      [Parameter(Mandatory)][string]$State)
. (Join-Path $PSScriptRoot 'support/mixed-tab-layout.ps1')
Add-Type -Path (Join-Path $PSScriptRoot 'support/save-dialog.cs')
$env:W11TERM_SFTP_PICKER_SMOKE_DIR = Join-Path $State 'picker'
$name = "Pilot's 100% [work] ; " + [char]0x96ea
$project = Join-Path $env:W11TERM_SFTP_PICKER_SMOKE_DIR $name
$null = [IO.Directory]::CreateDirectory($project)
[IO.File]::WriteAllText((Join-Path $project 'expected.txt'), 'chosen-project')
$null = [IO.Directory]::CreateDirectory((Join-Path $project 'nested project'))
$catalog = [IO.File]::ReadAllText($profiles) | ConvertFrom-Json
$catalog.profiles | Add-Member NoteProperty 'Windows PowerShell' $catalog.profiles.'palette-ssh'
$original = $catalog | ConvertTo-Json -Depth 12
[IO.File]::WriteAllText($profiles, $original)
$command = 'Open folder in Windows PowerShell' + [char]0x2026
$title = 'Choose a folder for Windows PowerShell'

$app = Start-Process -FilePath $Gui -ArgumentList @('--profiles',('"' + $profiles + '"'),'--profile','palette-ssh') -WindowStyle Hidden -PassThru -RedirectStandardError (Join-Path $State 'gui.log')
try {
    $window = Wait-InputWindow
    $null = Wait-Until 'control pipe' { Test-Path -LiteralPath (Get-ControlManifestPath $app.Id) }
    $source = Sessions | Where-Object label -eq 'palette-ssh'
    Wait-Text $source.id 'ready'
    Run-Palette $command
    $dialog = Wait-OwnedDialog $title
    $null = Wait-Until 'cancel folder picker' { [FixtureDialog]::ClickButton($dialog, 2) }
    $null = Wait-Until 'folder picker closed' { !(Find-OwnedDialog $title) }
    if (@(Sessions).Count -ne 1 -or !(Sessions).active) { throw 'Cancel changed the selected tab' }

    Run-PaletteAfterDialog $command
    $dialog = Wait-OwnedDialog $title
    Select-DialogItem $dialog $name
    $null = Wait-Until 'choose the project folder' { [FixtureDialog]::ClickButton($dialog, 1) }
    $local = Wait-Until 'selected project in its own tab' {
        $all = @(Sessions)
        $child = $all | Where-Object label -eq $name
        if ($all.Count -eq 2 -and $child.active -and $child.tab_id -ne $source.tab_id) { $child }
    }
    Wait-Text $local.id 'PS '
    $cmd = '[IO.File]::ReadAllText([IO.Path]::Combine($PWD.ProviderPath,"expected.txt"))' + [char]13
    $wire = [Convert]::ToBase64String([Text.Encoding]::UTF8.GetBytes($cmd))
    $null = Control @('send-text','--pane',"$($local.id)",'--no-paste','--base64',$wire)
    Wait-Text $local.id 'chosen-project'
    # Report this tab's folder only in this disposable shell. The second
    # picker should show the nested folder instead of the test's seed folder.
    $promptSetup = @'
function global:prompt { [string][char]27 + ']9;9;"' + $PWD.Path + '"' + [char]7 + 'seeded-' + $PWD.Provider.Name + '> ' }
'@
    $wire = [Convert]::ToBase64String([Text.Encoding]::UTF8.GetBytes($promptSetup + [char]13))
    $null = Control @('send-text','--pane',"$($local.id)",'--no-paste','--base64',$wire)
    Wait-Text $local.id 'seeded-FileSystem>'
    Run-Palette $command
    $dialog = Wait-OwnedDialog $title
    Select-DialogItem $dialog 'nested project'
    $null = Wait-Until 'cancel the seeded picker' { [FixtureDialog]::ClickButton($dialog, 2) }
    $null = Wait-Until 'seeded picker closed' { !(Find-OwnedDialog $title) }
    Wait-Focus $local.id
    $null = Control @('close-pane','--pane',"$($local.id)")
    Wait-Focus $source.id
    if ((Sessions).connection_generation -ne $source.connection_generation) { throw 'Replaced original SSH login' }
    $null = Control @('send-text','--pane',"$($source.id)",'--no-paste','still-live')
    Wait-Text $source.id 'still-live'
    if ([IO.File]::ReadAllText($profiles) -cne $original) { throw 'Picker modified a saved profile' }
} finally {
    Close-FixtureApp $app
}
