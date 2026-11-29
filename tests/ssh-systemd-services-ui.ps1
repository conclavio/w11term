[CmdletBinding()]
param([Parameter(Mandatory)][string]$Gui, [Parameter(Mandatory)][string]$Cli,
      [Parameter(Mandatory)][string]$State)
. (Join-Path $PSScriptRoot 'support/mixed-tab-layout.ps1')
. (Join-Path $PSScriptRoot 'support/ssh-log-follow.ps1')

$fixture = [IO.File]::ReadAllText((Join-Path $State 'fixture-root'))
$trace = Join-Path $fixture 'services-trace'
$mode = Join-Path $fixture 'services-mode'
$release = Join-Path $fixture 'services-release'
$followTrace = Join-Path $fixture 'live-log-trace'
$followOutput = Join-Path $fixture 'live-log-output'

function Click-Service([string]$Name) {
    Invoke-Button (Wait-Until "enabled '$Name'" {
        $item = Find-Element $Name $button -Visible
        if ($item -and $item.Current.IsEnabled) { $item }
    })
}

function Assert-LiveShell([string]$Marker) {
    $bytes = [Text.Encoding]::ASCII.GetBytes("`r`n$Marker`r`n")
    $null = Control @('send-text','--pane',"$remote",'--no-paste','--base64',[Convert]::ToBase64String($bytes))
    $null = Control @('wait-for-text','--pane',"$remote",'--timeout','3',$Marker)
}

function Has-JournalText([string]$Marker) {
    $result = Find-Element 'Service journal'
    $result -and $result.GetCurrentPattern([System.Windows.Automation.TextPattern]::Pattern).DocumentRange.GetText(-1).Contains($Marker)
}

$app = Start-Process -FilePath $Gui -ArgumentList @('--profiles',('"' + $profiles + '"'),'--profile','palette-ssh') -WindowStyle Hidden -PassThru -RedirectStandardError (Join-Path $State 'gui.log')
try {
    $window = Wait-InputWindow
    $null = Wait-Until 'control pipe' { Test-Path -LiteralPath (Get-ControlManifestPath $app.Id) }
    $remote = (Control @('list')).sessions[0].id
    $null = Control @('wait-ssh-connected','--pane',"$remote",'--timeout','15')
    Invoke-Button (Get-NativeMenuAction 'Tab menu' 'SSH Health')
    Click-Service 'Systemd services'
    $null = Wait-Until 'service inventory request reaches the peer' {
        Get-Content -LiteralPath $trace | Where-Object { $_ -like 'services *' } | Select-Object -First 1
    }
    Assert-LiveShell 'shell-before-service-list/'
    [IO.File]::WriteAllText($mode, 'ok')
    [IO.File]::WriteAllText($release, '')
    $null = Wait-Until 'four combined installed and loaded services' { Find-Element '4 of 4 services' }
    $null = Wait-Until 'installed service that is not loaded' { Find-Element 'Journal for unused.service' $button }
    if (Find-Element 'Journal for worker@.service' $button) { throw 'A service template exposed a journal action' }
    $field = Wait-Until 'service filter' { Find-Element 'Filter systemd services' }
    $field.SetFocus()
    $focused = Wait-Until 'focused service filter HWND' {
        $edit = Find-Element 'Filter systemd services'
        if (!$edit -or !$edit.Current.HasKeyboardFocus) { return }
        $hwnd = [FixtureMessages]::FocusedWindow($window, $app.Id)
        if ($hwnd -ne [IntPtr]::Zero) { $hwnd }
    }
    foreach ($c in 'worker failed'.ToCharArray()) {
        if (![FixtureMessages]::PostKey($focused, 0x102, [uint32]$c)) {
            throw 'Could not type into the focused service filter'
        }
    }
    $null = Wait-Until 'one filtered service' { Find-Element '1 of 4 services' }
    if (Find-Element 'Journal for sshd.service' $button) { throw 'The service filter retained unrelated units' }
    Click-Service 'Journal for worker@demo.service'
    $null = Wait-Until 'journal for the exact unit is rendered' {
        Has-JournalText 'exact service marker'
    }
    $localStamp = Local-LogTimestamp '2026-11-29T04:14:12-08:00'
    $null = Wait-Until 'journal timestamps use Windows time by default' {
        Has-JournalText "$localStamp worker[42]: exact service marker"
    }
    $clockName = 'Windows local timestamps'
    $checkBoxType = [System.Windows.Automation.ControlType]::CheckBox
    $toggle = [System.Windows.Automation.TogglePattern]::Pattern
    (Find-Element $clockName $checkBoxType).GetCurrentPattern($toggle).Toggle()
    $rawLine = '2026-11-29T04:14:12-0800 worker[42]: exact service marker'
    $null = Wait-Until 'the original colonless journal offset is restored' { Has-JournalText $rawLine }
    Click-Service 'Refresh service journal'
    $null = Wait-Until 'refresh preserves the selected time zone' {
        $refresh = Find-Element 'Refresh service journal' $button
        $clock = Find-Element $clockName $checkBoxType
        $refresh -and $refresh.Current.IsEnabled -and $clock -and
            $clock.GetCurrentPattern($toggle).Current.ToggleState -eq 'Off' -and
            (Has-JournalText $rawLine) -and
            @([IO.File]::ReadAllLines($trace) | Where-Object { $_ -like 'journal *' }).Count -eq 2
    }
    (Find-Element $clockName $checkBoxType).GetCurrentPattern($toggle).Toggle()
    $field = Wait-Until 'journal search field' { Find-Element 'Find in service journal' }
    $field.GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern).SetValue('worker [ready]')
    Click-Service 'Find'
    $dot = ' ' + [char]0xb7 + ' '
    $firstMatch = "Match 1 of 2${dot}line 1"
    $lastMatch = "Match 2 of 2${dot}line 66"
    $null = Wait-Until 'literal search goes to the earlier page' {
        (Find-Element $firstMatch) -and (Has-JournalText 'Worker [ready] first')
    }
    Click-Service 'Next match'
    $null = Wait-Until 'next match goes to the end of the snapshot' {
        $range = 'Lines 63' + [char]0x2013 + '67 of 67'
        (Find-Element $lastMatch) -and (Find-Element $range) -and (Has-JournalText 'WORKER [READY] last')
    }
    Click-Service 'Previous match'
    $null = Wait-Until 'previous match restores the earlier line' { Find-Element $firstMatch }
    [IO.File]::WriteAllText($mode, 'reject')
    Click-Service 'Refresh service journal'
    $null = Wait-Until 'journal denial is reported without clearing the saved output' {
        $result = Find-Element 'Service journal'
        $result -and (Find-Element $firstMatch) -and (([IO.File]::ReadAllLines($trace) | Where-Object { $_ -like 'journal *' }).Count -ge 3) -and
            (Find-Element 'Refresh service journal' $button).Current.IsEnabled -and
            (Find-Element ('Previous result ' + [char]0xb7 + ' The server rejected the SSH exec request for SSH service journal'))
    }
    Assert-LiveShell 'shell-after-journal-denial/'
    Click-Service 'Follow log'
    $firstChannel = Wait-LiveLogChannel $followTrace 1
    $null = Wait-Until 'follow starts with the current tail' {
        (Find-Element 'Following live output') -and (Has-JournalText 'initial journal follow line')
    }
    Assert-LiveShell 'shell-during-journal-follow/'
    [IO.File]::AppendAllText($followOutput, "appended journal entry`n")
    $null = Wait-Until 'a later journal batch is visible' { Has-JournalText 'appended journal entry' }
    Click-Service 'Pause follow'
    Wait-LiveLogClose $followTrace $firstChannel
    [IO.File]::AppendAllText($followOutput, "new entry while paused`n")
    $null = Wait-Until 'the paused document is retained' { Find-Element 'Live follow paused' }
    if (Has-JournalText 'new entry while paused') { throw 'A paused document accepted live output' }
    $field = Wait-Until 'paused journal search field' { Find-Element 'Find in service journal' }
    $field.GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern).SetValue('appended journal entry')
    Click-Service 'Find'
    $null = Wait-Until 'retained journal lines are searchable' { Find-Element "Match 1 of 1${dot}line 2" }
    Click-Service 'Follow log'
    $secondChannel = Wait-LiveLogChannel $followTrace 2
    $null = Wait-Until 'resume shows output received during pause without duplicates' {
        $log = Find-Element 'Service journal'
        if ($log) {
            $text = $log.GetCurrentPattern([System.Windows.Automation.TextPattern]::Pattern).DocumentRange.GetText(-1)
            $text.Contains('new entry while paused') -and [regex]::Matches($text, 'appended journal entry').Count -eq 1
        }
    }
    Click-Service 'Back to services'
    Wait-LiveLogClose $followTrace $secondChannel
    $null = Wait-Until 'return to the same service filter' { Find-Element '1 of 4 services' }
    Click-Service 'Close SSH Health'
} catch {
    throw "$($_.Exception.Message)$([char]10)$($_.ScriptStackTrace)"
} finally {
    Close-FixtureApp $app
}
