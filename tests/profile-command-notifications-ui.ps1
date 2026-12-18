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

function Threshold-Field {
    Find-Element 'Minimum duration (seconds)' ([System.Windows.Automation.ControlType]::Edit)
}

function Set-Threshold([string]$Seconds) {
    $field = Wait-Until 'editable minimum duration' { Threshold-Field }
    $value = $field.GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern)
    if ($value.Current.Value -cne '10') { throw 'Expected a ten-second default' }
    $field.SetFocus()
    $null = Wait-Until 'threshold field focused' { $field.Current.HasKeyboardFocus }
    $value.SetValue($Seconds)
    $null = Wait-Until "threshold changed to $Seconds" {
        $field = Threshold-Field
        $field -and $field.GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern).Current.Value -ceq $Seconds
    }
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
    if (Threshold-Field) { throw 'Off should hide the duration field' }
    Select-NativeComboItem 'Command notifications' 'Failed or long commands' -Close
    Set-Threshold '1'
    Click 'Save profile'
    Click 'Edit profile palette-ssh'
    Set-NativeExpansion 'Terminal and appearance' $true
    Select-NativeComboItem 'Command notifications' 'Long commands' -Close
    Set-Threshold '75'
    Select-NativeComboItem 'Command notifications' 'Failed commands' -Close
    $null = Wait-Until 'failures alone hide the threshold' { !(Threshold-Field) }
    Click 'Save profile changes'
    $null = Wait-Until 'SSH profile changes saved' { Find-Element 'Changes saved.' }
    $saved = ([IO.File]::ReadAllText($profiles) | ConvertFrom-Json).profiles
    if ($saved.'palette-ssh'.command_notifications -cne 'failed' -or
        $saved.'palette-ssh'.long_command_seconds -ne 75 -or
        $saved.'Palette PowerShell'.long_command_seconds -ne 1 -or
        $saved.'Palette PowerShell'.command_notifications -cne 'failed_or_long') {
        throw 'The editors failed to save independent command notification choices'
    }

    $remote = (Control @('open','--profile','palette-ssh','--activate')).pane
    Wait-Focus $remote
    Wait-Text $remote 'ready'
    Send-SshFailure $original 'first-build'
    Send-SshFailure $remote 'second-build'
    $null = Wait-Until 'the new SSH pane reports the failed command' { (Failures $remote).exit_code -eq 17 }
    Run-Palette 'Notify on SSH disconnect: Off'
    Run-Palette 'Notify for long commands: Off'
    Open-PickerQuery 'notify:disconnect notify:failed notify:long'
    $null = Wait-Until 'only the updated SSH pane matches all three live notification rules' {
        $rows = @(Get-PickerRows)
        $rows.Count -eq 1 -and $rows[0].Contains('palette-ssh') -and
            $rows[0].Contains('Failed commands') -and $rows[0].Contains('SSH disconnects') -and
            $rows[0].Contains('Long commands') -and $rows[0].Contains('75s')
    }
    Press-Key 27
    Wait-Focus $remote
    Run-Palette 'Notify for failed commands: On'
    Send-SshFailure $remote 'third-build'

    $local = (Control @('open','--profile','Palette PowerShell','--activate')).pane
    Wait-Focus $local
    Wait-Text $local 'PS '
    Send-Bytes $local ('cmd.exe /d /c exit 17' + [char]13)
    $null = Wait-Until 'PowerShell reports the failure through shell integration' { (Failures $local).exit_code -eq 17 }
    $after = (Failures $local).arrival_id
    Send-Bytes $local ('Start-Sleep -Milliseconds 1300; cmd.exe /d /c exit 0' + [char]13)
    $completed = (Control @('list-alerts','--window',"$owner",'--pane',"$local",'--filter','exit:0',
        '--after-arrival',"$after",'--timeout','15')).alerts
    if ($completed.Count -ne 1 -or $null -eq $completed[0].command_id) {
        throw 'A successful PowerShell command should alert after the profile cutoff'
    }
    Run-Palette 'Notify for long commands: On'
    Open-PickerQuery 'notify:failed'
    $null = Wait-Until 'failed-command search follows pane overrides on both profiles' {
        $rows = @(Get-PickerRows)
        $rows.Count -eq 1 -and $rows[0].Contains('Palette PowerShell') -and
            $rows[0].Contains('Failed commands') -and !$rows[0].Contains('Long commands')
    }
    $editor = Find-Element 'Find pane' ([System.Windows.Automation.ControlType]::Edit)
    $query = $editor.GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern)
    $query.SetValue('is:watched')
    $null = Wait-Until 'automatic rules do not appear as one-shot watches' {
        @(Get-PickerRows).Count -eq 0 -and (Find-Element 'No matching panes')
    }
    $query.SetValue('notify:any')
    $null = Wait-Until 'automatic rule search includes the two configured panes' {
        @(Get-PickerRows).Count -eq 2
    }
    $panes = @(Sessions)
    $listed = $panes | Where-Object id -eq $remote
    $inspected = Control @('inspect','--pane',"$remote")
    foreach ($report in @($listed, $inspected)) {
        $rules = $report.notifications.automatic
        if ($rules.long_command_seconds -ne 75 -or $rules.failed_commands -or
            $rules.ssh_disconnects -ne $true -or $report.notifications.one_shot) {
            throw 'SSH notification reports should reflect the live rules and custom cutoff'
        }
    }
    $localRules = ($panes | Where-Object id -eq $local).notifications.automatic
    if ($localRules.failed_commands -ne $true -or $localRules.long_command_seconds -or
        ($panes | Where-Object id -eq $original).PSObject.Properties['notifications']) {
        throw 'Unconfigured panes and disabled rules must not advertise notifications'
    }
    Press-Key 27
    Wait-Focus $local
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
