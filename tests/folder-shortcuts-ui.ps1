param([Parameter(Mandatory)][string]$Gui, [Parameter(Mandatory)][string]$Cli,
      [Parameter(Mandatory)][string]$State)
. (Join-Path $PSScriptRoot 'support/mixed-tab-layout.ps1')
Add-Type -Path (Join-Path $PSScriptRoot 'support/save-dialog.cs')
$command = 'Save Windows shortcut for current folder' + [char]0x2026
$catalog = [IO.File]::ReadAllText($profiles) | ConvertFrom-Json
$catalog.profiles.'Palette PowerShell' | Add-Member NoteProperty powershell_integration $true
$catalog.profiles.'Palette PowerShell' | Add-Member NoteProperty cwd $State
$original = $catalog | ConvertTo-Json -Depth 12
[IO.File]::WriteAllText($profiles, $original)
$env:W11TERM_TEST_PROJECT = Join-Path $State ("Pilot's 100% [work] ; " + [char]0x96ea)
$null = [IO.Directory]::CreateDirectory($env:W11TERM_TEST_PROJECT)
[IO.File]::WriteAllText((Join-Path $env:W11TERM_TEST_PROJECT 'expected.txt'), 'right-project')
$shell = New-Object -ComObject WScript.Shell

function Send-Line([string]$Line) {
    $wire = [Convert]::ToBase64String([Text.Encoding]::UTF8.GetBytes($Line + [char]13))
    $null = Control @('send-text','--pane',"$pane",'--no-paste','--base64',$wire)
}
function Confirm-Project {
    Send-Line '[IO.File]::ReadAllText([IO.Path]::Combine($PWD.ProviderPath,"expected.txt"))'
    Wait-Text $pane 'right-project'
}
function Check-ForeignHost {
    $null = Control @('send-text','--pane',"$pane",'--no-paste','report-foreign')
    Wait-Text $pane 'foreign-reported'
    $field = Open-Palette $command
    $field.GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern).SetValue($command)
    $row = Wait-Until 'folder shortcut command with an unrelated host' { Find-Element $command $button -Visible }
    if ($row.Current.IsEnabled) { throw 'Offered a shortcut for another host' }
    Press-Key 27
    $null = Wait-Until 'command palette closed' { !(Find-Element 'Search commands') }
}

foreach ($name in 'palette-ssh','Palette PowerShell') {
    $path = Join-Path $State "$name folder.lnk"
    $arguments = @('--profiles',('"' + $profiles + '"'),'--profile',('"' + $name + '"'))
    foreach ($reopen in $false,$true) {
        if ($reopen) {
            $link = $shell.CreateShortcut($path)
            if (![FixtureDialog]::SameFile($link.TargetPath, $Gui)) { throw 'Wrong shortcut executable' }
            # Let the Windows shell launch the actual shortcut. WScript.Shell
            # converts non-ANSI characters to '?' when it reads Arguments.
            $app = Start-Process -FilePath $path -WindowStyle Hidden -PassThru
        } else {
            $app = Start-Process -FilePath $Gui -ArgumentList $arguments -WindowStyle Hidden -PassThru -RedirectStandardError (Join-Path $State 'gui.log')
        }
        try {
            $window = Wait-InputWindow
            $null = Wait-Until 'control pipe' { Test-Path -LiteralPath (Get-ControlManifestPath $app.Id) }
            $pane = (Wait-Until "profile $name" { Sessions | Where-Object label -eq $name }).id
            if ($name -eq 'palette-ssh') {
                if ($reopen) {
                    Wait-Text $pane 'workspace-command-started'
                } else {
                    Wait-Text $pane 'ready'
                    Check-ForeignHost
                    $null = Control @('send-text','--pane',"$pane",'--no-paste','report-current')
                    Wait-Text $pane 'current-reported'
                }
            } else {
                Wait-Text $pane 'PS '
                if (!$reopen) { Send-Line 'Set-Location -LiteralPath $env:W11TERM_TEST_PROJECT' }
                Confirm-Project
            }
            if (!$reopen) {
                Run-Palette $command
                Save-ComparisonDialog 'Save Windows shortcut' $path
                $null = Wait-Until 'folder shortcut on disk' { [IO.File]::Exists($path) }
            }
            if (@(Sessions).Count -ne 1) { throw 'Unexpected additional session' }
        } finally {
            Close-FixtureApp $app
        }
    }
}
if ([IO.File]::ReadAllText($profiles) -cne $original) { throw 'Changed a profile default' }
