[CmdletBinding()]
param([Parameter(Mandatory)][string]$Gui, [Parameter(Mandatory)][string]$Cli,
      [Parameter(Mandatory)][string]$State)
$ErrorActionPreference = 'Stop'
. (Join-Path $PSScriptRoot 'support/native-ui.ps1')
$env:W11TERM_DATA_DIR = Join-Path $State 'data'
$env:W11TERM_SETTINGS_PATH = Join-Path $State 'appearance.json'
$profiles = Join-Path $State 'profiles.json'
$dot = [char]0xb7
$tabType = [System.Windows.Automation.ControlType]::TabItem
$button = [System.Windows.Automation.ControlType]::Button
$settings = Get-Content -Raw -LiteralPath $env:W11TERM_SETTINGS_PATH | ConvertFrom-Json
$settings.shortcuts | Add-Member -NotePropertyName find_pane_activity -NotePropertyValue 'F13'
$settings.shortcuts | Add-Member -NotePropertyName find_waiting_panes -NotePropertyValue 'F14'
$settings.shortcuts | Add-Member -NotePropertyName focus_next_waiting -NotePropertyValue 'F15'
$settings.shortcuts | Add-Member -NotePropertyName focus_previous_waiting -NotePropertyValue 'F16'
$settings.shortcuts | Add-Member -NotePropertyName find_tab_activity -NotePropertyValue 'F17'
$settings.shortcuts | Add-Member -NotePropertyName next_tab -NotePropertyValue 'F18'
$settings | Add-Member -NotePropertyName interaction -NotePropertyValue @{tabSidebar=$true; restoreWindowOnTabSwitch=$false}
[IO.File]::WriteAllText($env:W11TERM_SETTINGS_PATH, ($settings | ConvertTo-Json))

function Wait-Activity([int]$Pane, [string]$Status) {
    $name = "Sidebar pane $Pane $dot palette-ssh"
    $null = Wait-Until "activity '$Status' for $name" {
        $row = Find-Element $name $button -Visible
        $row -and $row.Current.ItemStatus -ceq $Status
    }
}

function Assert-ActivityReport([int]$Pane, [string]$ExpectedState, [int]$Percent = -1, [string]$Request = '') {
    $session = (Control @('list')).sessions | Where-Object id -eq $Pane
    if (!$session) { throw "Missing pane $Pane in list" }
    if (!$ExpectedState) {
        if ($session.PSObject.Properties.Name -contains 'activity') { throw "Stale activity for pane $Pane" }
        return
    }
    $report = $session.activity
    $fields = @('state')
    if ($Percent -ge 0) { $fields += 'percent' }
    if ($Request) { $fields += 'request' }
    if ($report.state -cne $ExpectedState -or ($Percent -ge 0 -and $report.percent -ne $Percent) -or
        ($Request -and $report.request -cne $Request) -or
        (($report.PSObject.Properties.Name | Sort-Object) -join ',') -cne (($fields | Sort-Object) -join ',')) {
        throw "Wrong activity report for pane $Pane ($ExpectedState)"
    }
}

function Wait-Header([string]$Label) {
    $null = Wait-Until "native tab header '$Label'" { Find-Element $Label $tabType }
}
function Set-SshReport([int]$Pane, [string]$Payload, [string]$Expected) {
    # OSC only. The background terminal has no printable output to trigger a repaint.
    $osc = [Text.Encoding]::ASCII.GetBytes("$([char]27)]$Payload$([char]7)")
    $null = Control @('send-text','--pane',"$Pane",'--no-paste','--base64',[Convert]::ToBase64String($osc))
    Wait-Header $Expected
    Wait-Focus $local
}
function Set-SshProgress([int]$Pane, [string]$Value, [string]$Expected) {
    Set-SshReport $Pane "9;4;$Value" $Expected
}
function Type-Line([string]$Command) {
    foreach ($c in $Command.ToCharArray()) { Post-Key 0x102 ([uint32]$c) }
    Press-Key 13
}
function Read-ShellPid([string]$Tag) {
    Type-Line ("'$Tag=' + " + '$PID')
    $pattern = "$Tag=([0-9]+)"
    $text = (Control @('wait-for-text','--pane',"$local",'--regex','--timeout','15',$pattern)).text
    return [int]([regex]::Match($text, $pattern).Groups[1].Value)
}

$app = Start-Process -FilePath $Gui -ArgumentList @('--profiles', ('"' + $profiles + '"'), '--profile', 'palette-ssh') -WindowStyle Hidden -PassThru -RedirectStandardError (Join-Path $State 'gui.log')
try {
    $window = Wait-InputWindow
    $manifest = Get-ControlManifestPath $app.Id
    $null = Wait-Until 'control pipe' { Test-Path -LiteralPath $manifest }
    $left = ((Control @('list')).sessions | Where-Object label -eq 'palette-ssh').id
    $null = Control @('wait-for-text','--pane',"$left",'--timeout','15','ready')
    $root = [System.Windows.Automation.AutomationElement]::FromHandle($window)
    $scale = [FixtureMessages]::GetDpiForWindow($window) / 96.0
    $root.GetCurrentPattern([System.Windows.Automation.TransformPattern]::Pattern).Resize(1130 * $scale, 520 * $scale)
    Run-Palette 'Split right with palette-ssh'
    $right = Wait-Until 'second SSH pane' { ((Control @('list')).sessions | Where-Object { $_.id -ne $left -and $_.label -eq 'palette-ssh' }).id }
    $null = Control @('wait-for-text','--pane',"$right",'--timeout','15','ready')
    $rightBefore = (Control @('events','--pane',"$right",'--since','0')).journal.next
    Run-Palette "New tab with Palette PowerShell $dot Local"
    $local = Wait-Until 'separate PowerShell tab' { ((Control @('list')).sessions | Where-Object label -eq 'Palette PowerShell').id }
    Wait-Focus $local
    $null = Control @('wait-for-text','--pane',"$local",'--timeout','15','PS ')
    $shellPid = Read-ShellPid 'before'
    Wait-Header 'palette-ssh'
    Invoke-Button (Wait-Until 'expand background SSH panes' { Find-Element 'Show 2 panes in tab 1' $button -Visible })
    Wait-Activity $left ''
    Wait-Activity $right 'Last focused'

    Set-SshProgress $left '1;42' "42% $dot palette-ssh"
    Set-SshProgress $right '4;68' "Paused 68% $dot palette-ssh"
    Wait-Activity $left '42%'
    Wait-Activity $right 'Last focused, Paused 68%'
    Assert-ActivityReport $left 'working' 42
    Assert-ActivityReport $right 'paused' 68
    Assert-ActivityReport $local ''
    Press-Key 0x7e # F15 skips ordinary paused progress.
    Wait-Focus $local
    $running = Control @('wait-for-activity','--pane',"$left",'--state','working','--timeout','3')
    $listed = (Control @('list')).sessions | Where-Object id -eq $left
    if ($running.pane -ne $left -or $running.activity.percent -ne 42 -or
        $running.activity_id -ne $listed.activity_id -or !$running.connection_generation) {
        throw 'Wait and list disagree about the running SSH pane'
    }
    Run-Palette 'Show pane activity    F13' -Enter
    $field = Wait-PickerEditor 'Find pane' 'show pane activity'
    $null = Wait-Until 'editable status filter lists both SSH splits but excludes idle PowerShell' {
        $rows = @(Get-PickerRows)
        $field.GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern).Current.Value.Trim() -ceq 'has:status' -and
            $rows.Count -eq 2 -and $rows[0].Contains('42%') -and $rows[1].Contains('Paused 68%')
    }
    Press-Key 27
    $null = Wait-Until 'activity search returns to PowerShell' { !(Find-Element 'Find pane' ([System.Windows.Automation.ControlType]::Edit)) }
    Wait-Focus $local
    Press-Key 0x80 # F17
    $tabSearch = Wait-PickerEditor 'Search tabs' 'show tab activity'
    $null = Wait-Until 'the shortcut starts with a filtered tab list and keeps both splits together' {
        $tabSearch.GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern).Current.Value.Trim() -ceq 'has:status' -and
            (Find-Element "palette-ssh    Tab 1 $dot Paused 68%" $button) -and
            !(Find-Element "Palette PowerShell    Tab 2 $dot Current" $button)
    }
    Press-Key 27
    $null = Wait-Until 'close activity search' { !(Find-Element 'Search tabs' ([System.Windows.Automation.ControlType]::Edit)) }
    Wait-Focus $local
    Set-SshProgress $left '2' "Error 42% $dot palette-ssh"
    Wait-Activity $left 'Error 42%'
    Assert-ActivityReport $left 'error' 42
    Wait-Activity $right 'Last focused, Paused 68%'
    Set-SshProgress $left '0' "Paused 68% $dot palette-ssh"
    # Both changes happened before the client began waiting.
    $failure = Control @('wait-for-activity','--pane',"$left",'--state','error','--timeout','3',
        '--after-activity',"$($running.activity_id)",'--connection-generation',"$($running.connection_generation)")
    $clear = Control @('wait-for-activity','--pane',"$left",'--after-activity',"$($failure.activity_id)",'--timeout','3')
    if ($failure.activity.state -cne 'error' -or $failure.activity.percent -ne 42 -or
        $null -ne $clear.activity -or $clear.activity_id -le $failure.activity_id) {
        throw 'Missed an error or its clear on a background SSH pane'
    }
    Set-SshProgress $right '3' "In progress $dot palette-ssh"
    Assert-ActivityReport $right 'working'
    Set-SshProgress $right '0' 'palette-ssh'

    Set-SshProgress $right '1;31' "31% $dot palette-ssh"
    Wait-Activity $right 'Last focused, 31%'
    $original = Control @('wait-for-activity','--pane',"$right",'--state','working','--timeout','3')
    $null = Control @('send-text','--pane',"$right",'--no-paste','--base64','BA==')
    $null = Wait-Until 'replacement SSH transport for the same pane' {
        $journal = (Control @('events','--pane',"$right",'--since',"$rightBefore",'--timeout','0')).journal
        $journal.events | Where-Object { $_.kind -eq 'connected' -and $_.data.generation -gt 1 }
    }
    Wait-Header 'palette-ssh'
    Wait-Activity $right 'Last focused'
    Assert-ActivityReport $right ''
    Set-SshProgress $right '1;77' "77% $dot palette-ssh"
    $stale = & $Cli --pid $app.Id wait-for-activity --pane $right --state working --timeout 3 --after-activity $original.activity_id | ConvertFrom-Json
    if ($LASTEXITCODE -eq 0 -or $stale.error -notmatch 'earlier connection') {
        throw 'A wait crossed an SSH reconnect'
    }
    Set-SshProgress $right '0' 'palette-ssh'
    Set-SshReport $left '7501;state=working:progress=24' "24% $dot palette-ssh"
    Open-PickerQuery 'is:waiting'
    $null = Wait-Until 'working panes are absent from the waiting list' {
        @(Get-PickerRows).Count -eq 0 -and (Find-Element 'No matching panes')
    }
    Set-SshReport $right '7501;state=blocked:kind=permission:msg=Q29udGludWU/' "Needs approval $dot palette-ssh"
    $null = Wait-Until 'new approval appears in the open picker without the remote message' {
        $rows = @(Get-PickerRows)
        $rows.Count -eq 1 -and $rows[0].Contains('Needs approval') -and
            $rows[0].Contains('Tab 1 / pane 2') -and !$rows[0].Contains('Continue?')
    }
    Wait-Activity $left '24%'
    Wait-Activity $right 'Last focused, Needs approval'
    Assert-ActivityReport $right 'waiting' -Request 'permission'
    $approval = Control @('wait-for-activity','--pane',"$right",'--state','waiting','--request','permission','--timeout','3')
    if ($approval.activity.request -cne 'permission' -or $approval.connection_generation -le $original.connection_generation) {
        throw 'Wrong approval request or connection generation'
    }
    Press-Key 27
    $null = Wait-Until 'close the typed search' { !(Find-Element 'Find pane' ([System.Windows.Automation.ControlType]::Edit)) }
    Post-Key 0x100 0x81 # Hold F18 to inspect the switcher without activating the SSH tab.
    $null = Wait-Until 'the switcher shows the approval and the destination without the remote message' {
        $row = Find-Element "Tab 1 $dot palette-ssh" $button -Visible
        $row -and $row.Current.ItemStatus -ceq 'Selected' -and
            $row.Current.HelpText.Contains('Needs approval') -and $row.Current.HelpText.Contains('127.0.0.1') -and
            !$row.Current.HelpText.Contains('Continue?')
    }
    Press-Key 27
    Post-Key 0x101 0x81
    $null = Wait-Until 'cancel the tab switcher' { !(Find-Element 'Switch tab' ([System.Windows.Automation.ControlType]::Text)) }
    Wait-Focus $local
    # Inspect the visible TextBlock separately from the full accessible name.
    $target = @('rename-tab','--window',"$($listed.window_id)",'--tab',"$($listed.tab_id)")
    foreach ($ending in @('.io','.dev',':6792')) {
        $title = "admin@west.conclav$ending"
        $null = Control ($target + @('--name',$title))
        $null = Wait-Until "approval tab keeps the visible ending $ending and its accessible status" {
            $caption = Get-VisibleCaption "Needs approval $dot $title"
            $caption -and $caption.StartsWith('? ') -and $caption.EndsWith($ending)
        }
    }
    $null = Control ($target + @('--reset'))
    Wait-Header "Needs approval $dot palette-ssh"
    Wait-Focus $local
    Press-Key 0x7d # F14 opens a fresh search for waiting panes.
    $field = Wait-PickerEditor 'Find pane' 'waiting shortcut'
    $null = Wait-Until 'shortcut selects only the blocked split' {
        $rows = @(Get-PickerRows)
        $field.GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern).Current.Value.Trim() -ceq 'is:waiting' -and
            $rows.Count -eq 1 -and $rows[0].Contains('Needs approval')
    }
    Press-Key 13
    Wait-Focus $right
    $null = Control @('focus-pane','--pane',"$local")
    Wait-Focus $local
    # Both splits need input. Move in strip order, wrap past local PowerShell,
    # and reverse direction without responding to either remote application.
    Set-SshReport $left '7501;state=blocked:kind=permission' "Needs approval $dot palette-ssh"
    Wait-Activity $left 'Needs approval'
    Run-Palette 'Focus next waiting pane    F15' -Enter
    Wait-Focus $left
    Press-Key 0x7e
    Wait-Focus $right
    Press-Key 0x7e
    Wait-Focus $left
    Press-Key 0x7f # F16
    Wait-Focus $right
    $null = Control @('focus-pane','--pane',"$local")
    Wait-Focus $local
    Set-SshReport $left '7501;state=working:progress=24' "Needs approval $dot palette-ssh"
    Wait-Activity $left '24%'
    Press-Key 0x7d
    $null = Wait-PickerEditor 'Find pane' 'reopen the waiting search'
    $null = Wait-Until 'one waiting result before the prompt' { @(Get-PickerRows).Count -eq 1 }
    Set-SshReport $left '7501;state=done' "Needs approval $dot palette-ssh"
    Wait-Activity $left 'Done'
    Assert-ActivityReport $left 'done'
    Set-SshReport $right '133;A' "Done $dot palette-ssh"
    Wait-Activity $right 'Last focused'
    Assert-ActivityReport $right ''
    $null = Wait-Until 'the prompt removes the waiting result without closing the picker' {
        @(Get-PickerRows).Count -eq 0 -and (Find-Element 'No matching panes')
    }
    $edit = Wait-PickerEditor 'Find pane' 'status cleared'
    $edit.GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern).SetValue('is:done Tab 1')
    $null = Wait-Until 'the other pane reports completion' {
        $rows = @(Get-PickerRows)
        $rows.Count -eq 1 -and $rows[0].Contains('Done') -and $rows[0].Contains('Tab 1 / pane 1')
    }
    Press-Key 27
    $null = Wait-Until 'picker closed' { !(Find-Element 'Find pane' ([System.Windows.Automation.ControlType]::Edit)) }
    Wait-Focus $local
    Set-SshProgress $left '1;99' "Done $dot palette-ssh"
    Set-SshReport $left '7501;state=clear' 'palette-ssh'
    Wait-Activity $left ''
    Assert-ActivityReport $left ''
    Wait-Focus $local
    Wait-Header 'Palette PowerShell'
    if ((Read-ShellPid 'after') -ne $shellPid) { throw 'Background SSH progress interrupted PowerShell' }

    # A local process can report progress through ConPTY too. Its exit clears
    # the header even though the command never sends an OSC reset.
    Type-Line "[Console]::Write([char]27 + ']9;4;1;63' + [char]7)"
    Wait-Header "63% $dot Palette PowerShell"
    Assert-ActivityReport $local 'working' 63
    $shell = Control @('wait-for-activity','--pane',"$local",'--state','working','--timeout','3')
    if ($shell.activity.percent -ne 63) { throw 'Missing local PowerShell progress' }
    Type-Line 'exit 23'
    $null = Wait-Until 'local PowerShell exit status' {
        (Control @('get-text','--pane',"$local")).status -eq 'Local process exited with code 23'
    }
    Wait-Header 'Palette PowerShell'
    Assert-ActivityReport $local ''

    Press-Key 0x77 # F8 selects tab 1 and restores its last active split.
    Wait-Focus $right
    foreach ($c in 'ssh-alive'.ToCharArray()) { Post-Key 0x102 ([uint32]$c) }
    $null = Control @('wait-for-text','--pane',"$right",'--timeout','10','ssh-alive')
} finally {
    Close-FixtureApp $app
}
