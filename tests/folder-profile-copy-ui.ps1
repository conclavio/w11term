param([Parameter(Mandatory)][string]$Gui, [Parameter(Mandatory)][string]$Cli,
      [Parameter(Mandatory)][string]$State)
. (Join-Path $PSScriptRoot 'support/mixed-tab-layout.ps1')
Add-Type -Path (Join-Path $PSScriptRoot 'support/save-dialog.cs')
$command = 'Duplicate profile in current folder' + [char]0x2026
$edit = [System.Windows.Automation.ControlType]::Edit
$catalog = [IO.File]::ReadAllText($profiles) | ConvertFrom-Json
$catalog.profiles.'Palette PowerShell' | Add-Member NoteProperty powershell_integration $true
$catalog.profiles.'Palette PowerShell' | Add-Member NoteProperty cwd $State
[IO.File]::WriteAllText($profiles, ($catalog | ConvertTo-Json -Depth 12))
$env:W11TERM_TEST_PROJECT = Join-Path $State ("Pilot's 100% [work] " + [char]0x96ea)
$null = [IO.Directory]::CreateDirectory($env:W11TERM_TEST_PROJECT)
[IO.File]::WriteAllText((Join-Path $env:W11TERM_TEST_PROJECT 'expected.txt'), 'right-project')

function Wait-Field([string]$Name, [string]$Expected) {
    $null = Wait-Until "field $Name is '$Expected'" {
        $field = Find-Element $Name $edit
        $field -and $field.GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern).Current.Value -ceq $Expected
    }
}
function Send-Line([int]$Id, [string]$Line) {
    $wire = [Convert]::ToBase64String([Text.Encoding]::UTF8.GetBytes($Line + [char]13))
    $null = Control @('send-text','--pane',"$Id",'--no-paste','--base64',$wire)
}
function Confirm-Project([int]$Id) {
    Send-Line $Id '[IO.File]::ReadAllText([IO.Path]::Combine($PWD.ProviderPath,"expected.txt"))'
    Wait-Text $Id 'right-project'
}
foreach ($name in 'palette-ssh','Palette PowerShell') {
    $copy = "$name copy"
    $ssh = $name -eq 'palette-ssh'
    $original = [IO.File]::ReadAllText($profiles)
    $launch = @('--profiles',('"' + $profiles + '"'),'--profile',('"' + $name + '"'))
    $app = Start-Process -FilePath $Gui -ArgumentList $launch -WindowStyle Hidden -PassThru -RedirectStandardError (Join-Path $State 'gui.log')
    try {
        $window = Wait-InputWindow
        $null = Wait-Until 'control pipe' { Test-Path -LiteralPath (Get-ControlManifestPath $app.Id) }
        $pane = (Wait-Until "original $name" { Sessions | Where-Object label -eq $name }).id
        if ($ssh) {
            Wait-Text $pane 'ready'
            $null = Control @('send-text','--pane',"$pane",'--no-paste','report-foreign')
            Wait-Text $pane 'foreign-reported'
            $field = Open-Palette $command
            $field.GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern).SetValue($command)
            $row = Wait-Until 'disabled copy for an unrelated host' { Find-Element $command $button -Visible }
            if ($row.Current.IsEnabled) { throw 'Offered a profile for a foreign host' }
            Press-Key 27
            $null = Wait-Until 'closed palette' { !(Find-Element 'Search commands') }
            $null = Control @('send-text','--pane',"$pane",'--no-paste','report-current')
            Wait-Text $pane 'current-reported'
        } else {
            Wait-Text $pane 'PS '
            Send-Line $pane 'Set-Location -LiteralPath $env:W11TERM_TEST_PROJECT'
            Confirm-Project $pane
        }
        Run-Palette $command
        Wait-Field 'Profile name' $copy
        if ([IO.File]::ReadAllText($profiles) -cne $original) { throw 'Draft already saved' }
        if ($ssh) {
            Wait-Field 'Remote starting directory' "/srv/Pilot's Work"
            Invoke-Button (Find-Element 'Save profile changes' $button)
            $null = Wait-Until 'SSH copy saved' { Find-Element 'Changes saved.' -Visible }
        } else {
            # The runner's TEMP may contain an 8.3 alias that PowerShell expands
            # when reporting its current directory. Compare the actual folders.
            $expected = [FixtureDialog]::DirectoryPath($env:W11TERM_TEST_PROJECT)
            $null = Wait-Until 'the copied profile to start in the current project' {
                $field = Find-Element 'Starting directory' $edit
                if (!$field) { return }
                $path = $field.GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern).Current.Value
                [IO.Path]::IsPathRooted($path) -and [IO.Directory]::Exists($path) -and
                    [FixtureDialog]::DirectoryPath($path) -ieq $expected
            }
            Invoke-Button (Find-Element 'Save copy' $button)
            $null = Wait-Until 'local copy saved' { Find-Element "Edit local profile $copy" $button }
        }
        $saved = ([IO.File]::ReadAllText($profiles) | ConvertFrom-Json).profiles
        $before = $catalog.profiles.$name
        $after = $saved.$name
        # Saving the catalog can reorder JSON properties.
        if (Compare-Object $before.PSObject.Properties.Name $after.PSObject.Properties.Name -CaseSensitive) {
            throw "Saving changed the fields on $name"
        }
        foreach ($key in $before.PSObject.Properties.Name) {
            if (($after.$key | ConvertTo-Json -Depth 12) -cne ($before.$key | ConvertTo-Json -Depth 12)) {
                throw "Saving changed $key on $name"
            }
        }
        if (@(Sessions).Count -ne 1) { throw 'Saving launched an extra shell' }
        $new = (Control @('open','--profile',$copy,'--activate')).pane
        Wait-Focus $new
        if ($ssh) {
            Wait-Text $new 'workspace-command-started'
        } else {
            Wait-Text $new 'PS '
            Confirm-Project $new
        }
        if (!(Sessions | Where-Object { $_.id -eq $pane -and $_.label -eq $name })) { throw 'Lost the source pane' }
    } finally {
        Close-FixtureApp $app
    }
}
