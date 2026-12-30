[CmdletBinding()]
param([Parameter(Mandatory)][string]$Gui, [Parameter(Mandatory)][string]$Cli,
      [Parameter(Mandatory)][string]$State)
. (Join-Path $PSScriptRoot 'support/mixed-tab-layout.ps1')
. (Join-Path $PSScriptRoot 'support/ssh-log-follow.ps1')
. (Join-Path $PSScriptRoot 'support/log-snapshot.ps1')
Add-Type -Path (Join-Path $PSScriptRoot 'support/save-dialog.cs')
$env:W11TERM_EXPORT_SMOKE_DIR = $State

$fixture = [IO.File]::ReadAllText((Join-Path $State 'fixture-root'))
$services = Join-Path $fixture 'services-trace'
$mode = Join-Path $fixture 'system-journal-mode'
$bootMode = Join-Path $fixture 'journal-boots-mode'
$previousBootId = '9bad41f738254cc5b7e928eba53a1615'
$followTrace = Join-Path $fixture 'live-log-trace'
$warningOutput = Join-Path $fixture 'live-log-warning-output'
$errorOutput = Join-Path $fixture 'live-log-error-output'
$valuePattern = [System.Windows.Automation.ValuePattern]::Pattern
$dot = ' ' + [char]0xb7 + ' '
$recentOutput = Join-Path $fixture 'system-journal-output'
$oversized = '2026-07-01T00:04:59+0000 kernel: oversized old entry ' + ('x' * (256 * 1024))
[IO.File]::WriteAllText($recentOutput, $oversized + "`n" + [IO.File]::ReadAllText($recentOutput))

function Click-Journal([string]$Name) {
    $scroll = @{ scroll = $null }
    Invoke-Button (Wait-Until "enabled '$Name'" {
        $item = Find-Element $Name $button
        if (!$item -or !$item.Current.IsEnabled) { return }
        if ($item.Current.IsOffscreen) { Move-NativeControlIntoView $item $scroll }
        else { $item }
    })
}

function Set-Field([string]$Name, [string]$Text) {
    $item = Wait-Until "'$Name' text field" { Find-Element $Name }
    $item.GetCurrentPattern($valuePattern).SetValue($Text)
}

function Wait-Journal([string]$Text, [string]$Without) {
    $null = Wait-Until "journal shows '$Text'" {
        $shown = Read-DisplayedHealthLog $window
        $shown -and $shown.Contains($Text) -and (!$Without -or !$shown.Contains($Without))
    }
}

function Wait-KernelReader([string]$ControlName, [string]$Text, [string]$Without) {
    Wait-Until "detached reader shows '$ControlName' and '$Text'" {
        try {
            $item = Find-ReaderItem $ControlName
            if (!$item -or !$item.Current.IsEnabled) { return }
            $shown = Read-DisplayedHealthLog $readerWindow
            if (!$shown -or !$shown.Contains($Text)) { return }
            if ($Without -and $shown.Contains($Without)) { throw "Reader unexpectedly included '$Without'" }
            $item
        } catch {
            if (!(Test-RetiredNativeProvider $_)) { throw }
        }
    }
}

function Save-Journal([string]$Path) {
    Click-Journal ('Save log snapshot' + [char]0x2026)
    $dialog = Wait-OwnedDialog 'Save SSH log snapshot'
    $null = Wait-Until 'choose snapshot path' {
        [FixtureDialog]::SetCommonDialogFilename($dialog, $Path) -or
            [FixtureDialog]::SetTimestampedFilename($dialog, $Path, 'ssh-log-snapshot.txt')
    }
    $null = Wait-Until 'save the journal' { [FixtureDialog]::ClickButton($dialog, 1) }
}

function Local-BootTime([string]$Timestamp) {
    $invariant = [Globalization.CultureInfo]::InvariantCulture
    [DateTimeOffset]::Parse($Timestamp, $invariant).ToLocalTime().ToString('yyyy-MM-dd HH:mm zzz', $invariant)
}

function Confirm-Shell([int]$Pane, [string]$Marker) {
    $bytes = [Convert]::ToBase64String([Text.Encoding]::UTF8.GetBytes("`r`n$Marker"))
    $null = Control @('send-text','--pane',"$Pane",'--no-paste','--base64',$bytes)
    Wait-Text $Pane $Marker
}

$app = Start-Process -FilePath $Gui -ArgumentList @('--profiles',('"' + $profiles + '"'),'--profile','palette-ssh') -WindowStyle Hidden -PassThru -RedirectStandardError (Join-Path $State 'gui.log')
try {
    $window = Wait-InputWindow
    $null = Wait-Until 'control pipe' { Test-Path -LiteralPath (Get-ControlManifestPath $app.Id) }
    $remote = (Control @('list')).sessions[0].id
    $login = Control @('wait-ssh-connected','--pane',"$remote",'--timeout','15')
    Invoke-NativeMenuAction 'Tab menu' 'SSH Health'
    Click-Journal 'Systemd services'
    $null = Wait-Until 'the services request is in flight' {
        (Read-LiveLogTrace $services) -like 'services *'
    }
    Click-Journal 'System journal'
    Wait-Journal 'kernel: recent system event' 'oversized old entry'
    Wait-Journal 'sshd[22]: recent system login'
    $null = Wait-Until 'the recent journal identifies its omitted prefix' {
        Find-Element '1 earlier log line omitted from this snapshot'
    }
    Set-Field 'Find in system journal' 'recent system login'
    Submit-LogField 'Find in system journal'
    $null = Wait-Until 'whole-journal search includes the SSH daemon entry' {
        Find-Element "Match 1 of 1${dot}line 3"
    }
    Click-Journal 'Show matches'
    $null = Wait-Until 'the live journal lists only the matching entry' {
        (Find-Element 'Open matching line 3' $button) -and !(Find-Element 'Open matching line 2' $button)
    }
    Click-Journal 'Open matching line 3'
    Wait-Journal 'kernel: recent system event'
    Wait-Journal 'sshd[22]: recent system login'
    $invariant = [Globalization.CultureInfo]::InvariantCulture
    $firstTime = [DateTimeOffset]::Parse('2026-07-01T00:05:01Z', $invariant).ToLocalTime().ToString('yyyy-MM-dd HH:mm:ss', $invariant)
    Set-Field 'Log timestamp' $firstTime
    Click-Journal 'Go to time'
    $null = Wait-Until 'the in-memory journal opens the entry at the Windows-local time' {
        (Find-Element 'Showing line 2') -and (Read-DisplayedHealthLog $window) -like '*2  *kernel: recent system event*'
    }
    $null = Wait-Until 'the highlighted entry can be copied from the live journal' {
        $copy = Find-Element 'Copy log entry' $button
        $copy -and $copy.Current.IsEnabled
    }
    Send-NavigationButton Back
    $null = Wait-Until 'restore the earlier journal match on the same retained page' {
        (Find-Element "Match 1 of 1${dot}line 3") -and !(Find-Element 'Showing line 2')
    }
    Send-NavigationButton Forward
    $null = Wait-Until 'return to the timestamp with original numbering' { Find-Element 'Showing line 2' }

    [IO.File]::WriteAllText($mode, 'denied')
    Select-NativeComboItem 'Journal severity' 'Warnings and above' -Close
    $null = Wait-Until 'permission denial retains the previous journal' {
        (Find-Element "Match 1 of 1${dot}line 3") -and
            (Find-Element "Displayed result${dot}All severities") -and
            (Get-NativeTextLabels | Where-Object { $_ -like '*Failed to open system journals: Permission denied*' })
    }
    [IO.File]::WriteAllText($mode, 'ok')
    Click-Journal 'Refresh system journal'
    Wait-Journal 'recent system warning' 'recent system login'
    if (Find-Element 'Back in log' $button) { throw 'A refreshed journal kept its old history' }

    # Mouse history stops at the current snapshot. Neither button may close
    # Health or return to the previous service list after a refresh.
    Send-NavigationButton Back
    Send-NavigationButton Forward
    Click-Journal 'Follow log'
    $warning = Wait-LiveLogChannel $followTrace 1
    Wait-Journal 'initial warning on follow'
    Confirm-Shell $remote '/system-journal-shell-active/'
    [IO.File]::AppendAllText($warningOutput, "new warning on follow`n")
    Wait-Journal 'new warning on follow'
    Set-Field 'Find in system journal' 'NEW WARNING'
    Click-Journal 'Show only matching live lines'
    Wait-Journal 'new warning on follow' 'initial warning on follow'
    [IO.File]::AppendAllText($warningOutput, "unrelated log entry`nnew warning with filter`n")
    $null = Wait-Until 'live filter preserves the two source line numbers across a gap' {
        $shown = Read-DisplayedHealthLog $window
        $shown -like '*2  new warning on follow*4  new warning with filter*' -and
            !$shown.Contains('unrelated log entry') -and (Find-Element '2 matching live lines')
    }
    Confirm-Shell $remote '/filtered-journal-shell-active/'
    (Wait-CheckBox 'Hide matches' 'Off').Toggle()
    Wait-Journal 'unrelated log entry' 'new warning with filter'
    [IO.File]::AppendAllText($warningOutput, "new warning during exclusion`nrare failure`n")
    $null = Wait-Until 'exclude mode shows new nonmatches with their source numbers' {
        $shown = Read-DisplayedHealthLog $window
        $shown -like '*1  *initial warning on follow*3  unrelated log entry*6  rare failure*' -and
            !$shown.Contains('new warning')
    }
    (Wait-CheckBox 'Hide matches' 'On').Toggle()
    Wait-Journal 'new warning during exclusion' 'rare failure'
    Click-Journal 'Show all live lines'
    Wait-Journal 'unrelated log entry'
    Click-Journal 'Show only matching live lines'
    Wait-Journal 'new warning with filter' 'unrelated log entry'
    Set-Field 'Find in system journal' 'error'
    Wait-Journal 'initial warning on follow'

    Select-NativeComboItem 'Journal severity' 'Errors and above' -Close
    Wait-LiveLogClose $followTrace $warning
    $errorChannel = Wait-LiveLogChannel $followTrace 2
    Wait-Journal 'initial error on follow' 'new warning on follow'
    [IO.File]::AppendAllText($errorOutput, "new error on follow`n")
    Wait-Journal 'new error on follow'
    Confirm-Shell $remote '/severity-filter-shell-active/'

    Set-NativeExpansion 'Journal boots' $true
    $null = Wait-Until 'boot-list denial leaves live follow running' {
        (Get-NativeTextLabels | Where-Object { $_ -like '*Permission denied reading the boot list*' }) -and
            (Find-Element 'Pause follow' $button)
    }
    [IO.File]::AppendAllText($errorOutput, "continued error on follow`n")
    Wait-Journal 'continued error on follow'
    [IO.File]::WriteAllText($bootMode, 'ok')
    Click-Journal 'Refresh journal boots'
    $bootTime = Local-BootTime '2026-07-01T00:05:00Z'
    Select-NativeComboItem 'Journal boot' "Boot -1${dot}$bootTime" -Close
    Wait-LiveLogClose $followTrace $errorChannel
    Wait-Journal 'recent previous boot error' 'continued error on follow'
    $followButton = Find-Element 'Follow log' $button
    if (!$followButton -or $followButton.Current.IsEnabled) { throw 'A selected boot can still be followed' }

    [IO.File]::WriteAllText($bootMode, 'rotated')
    Click-Journal 'Refresh journal boots'
    $last = Local-BootTime '2026-07-01T00:11:00Z'
    $null = Wait-Until 'the chosen ID survives a change in its boot index' {
        Find-Element "Last entry${dot}$last"
    }
    Confirm-Shell $remote '/boot-filter-shell-active/'

    Click-Journal ('Time range' + [char]0x2026)
    Set-Field 'Log range from' '2026-07-01T00:05:00Z'
    Set-Field 'Log range before' '2026-07-01T00:10:00Z'
    Click-Journal 'Load range'
    Wait-Journal 'historical previous boot error' 'historical system login'
    $null = Wait-Until 'historical capture keeps its scope' {
        Find-Element "System journal${dot}historical range"
    }
    $path = Join-Path $State 'system-journal.txt'
    Save-Journal $path
    $null = Wait-Until 'the saved snapshot names its boot and severity' {
        if (![IO.File]::Exists($path)) { return }
        $header = [IO.File]::ReadAllText($path)
        $header -match '(?m)^System journal$' -and $header.Contains("Journal severity${dot}Errors and above") -and
            $header.Contains("Journal boot${dot}$previousBootId") -and
            $header.Contains('historical previous boot error') -and !$header.Contains('historical system login')
    }

    Select-NativeComboItem 'Journal boot' 'All boots' -Close
    Wait-Journal 'historical system event' 'historical previous boot error'
    Select-NativeComboItem 'Journal severity' 'All severities' -Close
    Wait-Journal 'historical system login'

    [IO.File]::WriteAllText((Join-Path $fixture 'services-mode'), 'reject')
    Click-Journal 'Back to services'
    $null = Wait-Until 'return reloads the interrupted list and retains access to system logs' {
        (Find-Element 'The server rejected the SSH exec request for SSH systemd services') -and
            (Find-Element 'System journal' $button)
    }
    Click-Journal 'Kernel journal'
    Wait-Journal 'kernel: nvme controller reset' 'recent system login'
    Set-Field 'Find in kernel journal' 'nvme'
    Click-Journal 'Find'
    $null = Wait-Until 'kernel-only search finds the device record' {
        Find-Element ('Match 1 of 1' + $dot + 'line 1')
    }
    Select-NativeComboItem 'Journal severity' 'Errors and above' -Close
    Wait-Journal 'recent out-of-memory error' 'nvme controller reset'
    Click-Journal 'Follow log'
    $kernelChannel = Wait-LiveLogChannel $followTrace 3
    Wait-Journal 'initial kernel follow error'
    Click-Journal 'Pop out log snapshot'
    $reader = Wait-LogSnapshot 'Kernel journal' 'initial kernel follow error'
    $readerWindow = [IntPtr]$reader.Current.NativeWindowHandle
    $kernelOutput = Join-Path $fixture 'live-log-kernel-output'
    [IO.File]::AppendAllText($kernelOutput,
        '2026-07-01T00:05:06+0000 kernel: live driver error' + [Environment]::NewLine)
    Wait-Journal 'live driver error'
    # Opening the reader always freezes the initial page, even on a live tail.
    Invoke-Button (Wait-KernelReader 'Follow sidebar' 'initial kernel follow error' 'live driver error')
    $null = Wait-KernelReader 'Pause reader' 'live driver error'
    Confirm-Shell $remote '/kernel-follow-shell-active/'

    # Match only future entries, even when the current tail already matches.
    Set-Field 'Find in kernel journal' 'LIVE DRIVER ERROR'
    Click-Journal 'Pause on next match'
    $null = Wait-Until 'armed log pause' { Find-Element 'Following until the next match' }
    Click-Journal 'Cancel pause on match'
    [IO.File]::AppendAllText($kernelOutput, "kernel: live driver error after cancellation`n")
    Wait-Journal 'live driver error after cancellation'
    Invoke-Button (Wait-KernelReader 'Pause reader' 'live driver error after cancellation')
    $null = Wait-KernelReader 'Follow sidebar' 'live driver error after cancellation'
    [IO.File]::AppendAllText($kernelOutput, "kernel: received while reader paused`n")
    Wait-Journal 'received while reader paused'
    Invoke-Button (Wait-KernelReader 'Follow sidebar' 'live driver error after cancellation' 'received while reader paused')
    $null = Wait-KernelReader 'Pause reader' 'received while reader paused'
    if ((Wait-LiveLogChannel $followTrace 3) -ne $kernelChannel) {
        throw 'Pausing or resuming the reader replaced the kernel journal channel'
    }
    Click-Journal 'Pause on next match'
    $null = Wait-Until 'rearmed log pause' { Find-Element 'Cancel pause on match' $button }
    Set-Field 'Find in kernel journal' 'driver error'
    $null = Wait-Until 'editing disarms the old rule' { Find-Element 'Pause on next match' $button }
    Click-Journal 'Pause on next match'
    $null = Wait-Until 'new search armed' { Find-Element 'Following until the next match' }
    [IO.File]::AppendAllText($kernelOutput, "kernel: DRIVER ERROR from new event`nkernel: later noise`n")
    Wait-LiveLogClose $followTrace $kernelChannel
    Wait-Journal 'DRIVER ERROR from new event' 'later noise'
    $null = Wait-KernelReader 'Sidebar follow ended' 'DRIVER ERROR from new event' 'later noise'
    $reader.GetCurrentPattern([System.Windows.Automation.WindowPattern]::Pattern).Close()
    $null = Wait-Until 'first newly matched row is highlighted and copyable' {
        $copy = Find-Element 'Copy log entry' $button
        (Find-Element ("Paused on match" + $dot + 'line 5')) -and (Find-Element 'Showing line 5') -and
            $copy -and $copy.Current.IsEnabled -and (Find-Element 'Follow log' $button)
    }
    Confirm-Shell $remote '/paused-journal-shell-active/'
    $matchJournal = Control @('events','--pane',"$remote",'--kind','ssh-log-match','--timeout','0')
    $matchesFound = @($matchJournal.journal.events)
    if ($matchesFound.Count -ne 1 -or $matchesFound[0].data.line -ne 5 -or
        $matchesFound[0].data.source -cne 'health' -or
        $matchesFound[0].data.connection -ne $login.connection_generation -or
        (($matchesFound[0].data.PSObject.Properties.Name | Sort-Object) -join ',') -cne 'connection,line,source') {
        throw 'Expected one SSH Health log alert for line 5, excluding cancelled and edited rules'
    }

    Set-NativeExpansion 'Journal boots' $true
    Select-NativeComboItem 'Journal boot' ('Boot -2' + $dot + $bootTime) -Close
    Wait-Journal 'previous boot out-of-memory error' 'live driver error'
    Click-Journal ('Time range' + [char]0x2026)
    Set-Field 'Log range from' '2026-07-01T00:05:00Z'
    Set-Field 'Log range before' '2026-07-01T00:10:00Z'
    Click-Journal 'Load range'
    Wait-Journal 'historical out-of-memory error' 'historical system login'
    $null = Wait-Until 'the kernel journal identifies its historical scope' {
        Find-Element ('Kernel journal' + $dot + 'historical range')
    }
    $kernelGui = Join-Path $State 'kernel-journal.txt'
    Save-Journal $kernelGui
    $null = Wait-Until 'the exported kernel snapshot records the selected source, severity, and boot' {
        if (![IO.File]::Exists($kernelGui)) { return }
        $saved = [IO.File]::ReadAllText($kernelGui)
        $saved -match '(?m)^Kernel journal$' -and $saved.Contains('Journal severity' + $dot + 'Errors and above') -and
            $saved.Contains('Journal boot' + $dot + $previousBootId) -and $saved.Contains('historical out-of-memory error')
    }

    $kernelCli = Join-Path $State 'kernel-cli.txt'
    $reply = Control @('ssh-health-log','--pane',"$remote",'--connection-generation',"$($login.connection_generation)",
        '--kernel','--severity','error','--boot',$previousBootId,'--from','2026-07-01T00:05:00Z',
        '--before','2026-07-01T00:10:00Z','--output-file',$kernelCli)
    if ($reply.source -cne 'Kernel journal' -or $reply.snapshot_path -cne $kernelCli) {
        throw 'Unexpected kernel journal capture receipt'
    }
    $windowId = ((Control @('list-windows')).windows | Select-Object -First 1).window_id
    $null = Control @('open-diagnostic','--window',"$windowId",'--kind','health-log','--file',$kernelCli)
    $null = Wait-Until 'the offline viewer recognizes the CLI kernel snapshot and its filters' {
        (Find-Element 'Saved SSH log snapshot') -and (Find-Element 'Kernel journal') -and
            (Find-Element ('Journal severity' + $dot + 'Errors and above')) -and
            (Find-Element ('Journal boot' + $dot + $previousBootId))
    }
    Wait-Journal 'historical out-of-memory error' 'historical system login'
    $null = Control @('open-diagnostic','--window',"$windowId",'--kind','health-log','--file',$path)
    $null = Wait-Until 'the saved system snapshot is recognized by the offline viewer' {
        (Find-Element 'Saved SSH log snapshot') -and (Find-Element 'System journal') -and
            (Find-Element "Journal severity${dot}Errors and above") -and
            (Find-Element "Journal boot${dot}$previousBootId")
    }
    Wait-Journal 'historical previous boot error' 'historical system login'
    if ((Control @('wait-ssh-connected','--pane',"$remote",'--timeout','3')).connection_generation -ne $login.connection_generation) {
        throw 'System journal browsing changed the original SSH connection'
    }
} catch {
    throw "$($_.Exception.Message)$([char]10)$($_.ScriptStackTrace)"
} finally {
    Close-FixtureApp $app
}
