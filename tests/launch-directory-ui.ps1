param([Parameter(Mandatory)][string]$Gui, [Parameter(Mandatory)][string]$Cli,
      [Parameter(Mandatory)][string]$State)
. (Join-Path $PSScriptRoot 'support/mixed-tab-layout.ps1')

$folder = "Team's # [work] ; " + [char]0x96ea
$project = Join-Path $State $folder
$null = [IO.Directory]::CreateDirectory($project)
[IO.File]::WriteAllText((Join-Path $project 'expected.txt'), 'one-off-folder')
[IO.File]::WriteAllText((Join-Path $State 'expected.txt'), 'saved-folder')
$catalog = [IO.File]::ReadAllText($profiles) | ConvertFrom-Json
$catalog.profiles.'Palette PowerShell' | Add-Member NoteProperty cwd $State
$catalog.profiles.'palette-ssh' | Add-Member NoteProperty remote_starting_directory '/original'
$original = $catalog | ConvertTo-Json -Depth 12
[IO.File]::WriteAllText($profiles, $original)

function Confirm-LocalFolder([int]$Pane, [string]$Expected) {
    Wait-Text $Pane 'PS '
    # Windows PowerShell can insert backticks into a relative provider path
    # under [brackets]. Read the sentinel at the actual prompt location.
    $cmd = '[IO.File]::ReadAllText([IO.Path]::Combine($PWD.ProviderPath,"expected.txt"))' + [char]13
    $wire = [Convert]::ToBase64String([Text.Encoding]::UTF8.GetBytes($cmd))
    $null = Control @('send-text','--pane',"$Pane",'--no-paste','--base64',$wire)
    try { Wait-Text $Pane $Expected } catch {
        throw "$_ Expected $Expected. PowerShell showed: $((Control @('get-text','--pane',"$Pane")).text)"
    }
}

foreach ($target in @('local','ssh')) {
    $launch = @('--profiles',('"' + $profiles + '"'),'--cols','144','--rows','32')
    if ($target -eq 'local') {
        $launch += @('--profile','"Palette PowerShell"','--directory',('".\' + $folder + '"'))
    } else {
        $launch += @('--profile','palette-ssh','--directory','"/srv/Team''s Work;#"','--tab','"Palette PowerShell"')
    }
    $app = Start-Process -FilePath $Gui -ArgumentList $launch -WorkingDirectory $State -WindowStyle Hidden -PassThru -RedirectStandardError (Join-Path $State 'gui.log')
    try {
        $window = Wait-InputWindow
        $null = Wait-Until 'control pipe' { Test-Path -LiteralPath (Get-ControlManifestPath $app.Id) }
        $local = Wait-Until 'PowerShell tab' { Sessions | Where-Object label -eq 'Palette PowerShell' }
        if ($target -eq 'local') {
            Confirm-LocalFolder $local.id 'one-off-folder'
        } else {
            $ssh = Wait-Until 'SSH tab' { Sessions | Where-Object label -eq 'palette-ssh' }
            Wait-Text $ssh.id 'workspace-command-started'
            Confirm-LocalFolder $local.id 'saved-folder'
        }
    } finally {
        Close-FixtureApp $app
    }
    if ([IO.File]::ReadAllText($profiles) -cne $original) { throw 'A launch edited the saved catalog' }
}
