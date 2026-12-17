param([Parameter(Mandatory)][string]$Gui, [Parameter(Mandatory)][string]$Cli,
      [Parameter(Mandatory)][string]$State)
. (Join-Path $PSScriptRoot 'support/mixed-tab-layout.ps1')
. (Join-Path $PSScriptRoot 'support/profile-scheme-editor.ps1')

$catalog = Get-Content -LiteralPath $profiles -Raw | ConvertFrom-Json
$catalog.profiles.'Palette PowerShell' | Add-Member -Force NoteProperty powershell_integration $true
[IO.File]::WriteAllText($profiles, ($catalog | ConvertTo-Json -Depth 12))

function Send-Bytes([int]$Pane, [string]$Line) {
    $wire = [Convert]::ToBase64String([Text.Encoding]::UTF8.GetBytes($Line))
    $null = Control @('send-text','--pane',"$Pane",'--no-paste','--base64',$wire)
}

function Send-SshFailure([int]$Pane, [string]$Witness) {
    $osc = [char]27 + ']133;'
    $end = [char]7
    $newline = [string][char]13 + [char]10
    Send-Bytes $Pane ($osc + 'A' + $end + '$ ' + $osc + 'B' + $end + 'build' + $newline +
        $osc + 'C' + $end + $osc + 'D;17' + $end + $Witness + $newline)
    Wait-Text $Pane $Witness
}

function Failures([int]$Pane) {
    (Control @('list-alerts','--window',"$owner",'--pane',"$Pane",'--filter','exit:failed')).alerts
}

$app = Start-Process -FilePath $Gui -ArgumentList @('--profiles',('"' + $profiles + '"'),'--profile','palette-ssh','--cols','132','--rows','36') -WindowStyle Hidden -PassThru -RedirectStandardError (Join-Path $State 'gui.log')
try {
    $window = Wait-InputWindow
    $null = Wait-Until 'fixture control pipe' { Test-Path -LiteralPath (Get-ControlManifestPath $app.Id) }
    $original = @(Sessions)[0].id
    Wait-Text $original 'ready'
    $owner = (Control @('list-windows')).windows[0].window_id
    Run-Palette 'Settings'
    Click 'Edit local profile Palette PowerShell'
    Set-NativeExpansion 'Terminal and appearance' $true
    Select-NativeComboItem 'Command notifications' 'Failed or long commands' -Close
    Click 'Save profile'
    Click 'Edit profile palette-ssh'
    Set-NativeExpansion 'Terminal and appearance' $true
    Select-NativeComboItem 'Command notifications' 'Failed commands' -Close
    Click 'Save profile changes'
    $null = Wait-Until 'SSH profile changes saved' { Find-Element 'Changes saved.' }
    $saved = ([IO.File]::ReadAllText($profiles) | ConvertFrom-Json).profiles
    if ($saved.'palette-ssh'.command_notifications -cne 'failed' -or
        $saved.'Palette PowerShell'.command_notifications -cne 'failed_or_long') {
        throw 'The editors failed to save independent command notification choices'
    }

    $remote = (Control @('open','--profile','palette-ssh','--activate')).pane
    Wait-Focus $remote
    Wait-Text $remote 'ready'
    Send-SshFailure $original 'first-build'
    Send-SshFailure $remote 'second-build'
    $null = Wait-Until 'the new SSH pane reports the failed command' { (Failures $remote).exit_code -eq 17 }
    Run-Palette 'Notify for failed commands: On'
    Send-SshFailure $remote 'third-build'

    $local = (Control @('open','--profile','Palette PowerShell','--activate')).pane
    Wait-Focus $local
    Wait-Text $local 'PS '
    Send-Bytes $local ('cmd.exe /d /c exit 17' + [char]13)
    $null = Wait-Until 'PowerShell reports the failure through shell integration' { (Failures $local).exit_code -eq 17 }
    Run-Palette 'Notify for long commands: On'
    if (@(Failures $original).Count -ne 0 -or @(Failures $remote).Count -ne 1 -or @(Failures $local).Count -ne 1) {
        throw 'An existing shell inherited a new setting or a live override was lost'
    }
    $updated = ([IO.File]::ReadAllText($profiles) | ConvertFrom-Json).profiles
    if ($updated.'palette-ssh'.command_notifications -cne 'failed' -or
        $updated.'Palette PowerShell'.command_notifications -cne 'failed_or_long') {
        throw 'A live pane override changed the saved defaults'
    }
} finally {
    Close-FixtureApp $app
}
