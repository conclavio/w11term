[CmdletBinding()]
param([Parameter(Mandatory)][string]$Gui, [Parameter(Mandatory)][string]$Cli,
      [Parameter(Mandatory)][string]$State)
. (Join-Path $PSScriptRoot 'support/mixed-tab-layout.ps1')
. (Join-Path $PSScriptRoot 'support/ssh-log-follow.ps1')
Add-Type -Path (Join-Path $PSScriptRoot 'support/save-dialog.cs')
$env:W11TERM_EXPORT_SMOKE_DIR = $State

$fixture = [IO.File]::ReadAllText((Join-Path $State 'fixture-root'))
$trace = Join-Path $fixture 'services-trace'
$mode = Join-Path $fixture 'services-mode'
$release = Join-Path $fixture 'services-release'
$followTrace = Join-Path $fixture 'live-log-trace'
$followOutput = Join-Path $fixture 'live-log-output'

function Click-Service([string]$Name) {
    $scroll = @{ scroll = $null }
    Invoke-Button (Wait-Until "enabled '$Name'" {
        $item = Find-Element $Name $button
        if (!$item -or !$item.Current.IsEnabled) { return }
        if ($item.Current.IsOffscreen) { Move-NativeControlIntoView $item $scroll -HalfPage }
        else { $item }
    })
}

function Assert-LiveShell([string]$Marker) {
    $bytes = [Text.Encoding]::ASCII.GetBytes("`r`n$Marker`r`n")
    $null = Control @('send-text','--pane',"$remote",'--no-paste','--base64',[Convert]::ToBase64String($bytes))
    $null = Control @('wait-for-text','--pane',"$remote",'--timeout','3',$Marker)
}

function Has-JournalText([string]$Marker, [string]$Scope = 'Service journal') {
    $root = [System.Windows.Automation.AutomationElement]::FromHandle($window)
    $condition = [System.Windows.Automation.PropertyCondition]::new(
        [System.Windows.Automation.AutomationElement]::AutomationIdProperty, 'ssh-inventory-log')
    $result = $root.FindFirst([System.Windows.Automation.TreeScope]::Descendants, $condition)
    $result -and $result.Current.Name -ceq $Scope -and
        $result.GetCurrentPattern([System.Windows.Automation.TextPattern]::Pattern).DocumentRange.GetText(-1).Contains($Marker)
}

function Get-ServiceDetails([string]$Section, [string]$Scope = 'systemd') {
    $root = [System.Windows.Automation.AutomationElement]::FromHandle($window)
    $id = [System.Windows.Automation.PropertyCondition]::new(
        [System.Windows.Automation.AutomationElement]::AutomationIdProperty, "$Scope-details-$Section")
    $element = $root.FindFirst([System.Windows.Automation.TreeScope]::Descendants, $id)
    if ($element) { $element.Current.Name }
}

function Close-ServiceFiles {
    Click-Service 'Close files'
    $null = Wait-Until 'Files returns to the inspected worker service' {
        $runtime = Get-ServiceDetails 'runtime'
        !(Find-Element 'Close files' $button) -and
            (Find-Element "Canonical unit${dot}worker@canonical.service") -and
            $runtime -and $runtime.Contains("Main PID${dot}42")
    }
}

function Close-TimerFiles {
    Click-Service 'Close files'
    $null = Wait-Until 'Files returns to the inspected cache refresh schedule' {
        $schedule = Get-ServiceDetails 'schedule' 'timer'
        !(Find-Element 'Close files' $button) -and
            (Find-Element 'Refresh cache from the timer') -and
            $schedule -and $schedule.Contains("OnBootSec${dot}5min")
    }
}

function Get-JournalSelection([string]$Name) {
    $combo = [System.Windows.Automation.ControlType]::ComboBox
    $selection = [System.Windows.Automation.SelectionPattern]::Pattern
    if ($field = Find-Element $Name $combo) {
        $field.GetCurrentPattern($selection).Current.GetSelection() | ForEach-Object { $_.Current.Name }
    }
}

function Load-FixtureJournalRange {
    Click-Service ('Time range' + [char]0x2026)
    $rangeValue = [System.Windows.Automation.ValuePattern]::Pattern
    (Wait-Until 'the journal range start' { Find-Element 'Log range from' }).GetCurrentPattern($rangeValue).SetValue('2026-07-01T00:05:00Z')
    (Wait-Until 'the journal range end' { Find-Element 'Log range before' }).GetCurrentPattern($rangeValue).SetValue('2026-07-01T00:10:00Z')
    Click-Service 'Load range'
}

function Save-FixtureJournal([string]$Path) {
    Click-Service ('Save log snapshot' + [char]0x2026)
    $dialog = Wait-OwnedDialog 'Save SSH log snapshot'
    $null = Wait-Until 'choose the filtered journal snapshot path' {
        [FixtureDialog]::SetCommonDialogFilename($dialog, $Path) -or
            [FixtureDialog]::SetTimestampedFilename($dialog, $Path, 'ssh-log-snapshot.txt')
    }
    $null = Wait-Until 'save the filtered snapshot' { [FixtureDialog]::ClickButton($dialog, 1) }
    $null = Wait-Until 'the filtered snapshot was written' { [IO.File]::Exists($Path) }
}

function Assert-TimerCli([string]$Generation) {
    $local = (Control @('open','--profile','Palette PowerShell','--activate')).pane
    $source = (Get-Content -Raw -LiteralPath $profiles | ConvertFrom-Json).profiles.'palette-ssh'
    $endpoint = "$($source.user)@$($source.host):$($source.port)"
    $connection = @('--pane',"$remote",'--connection-generation',$Generation)
    $inventory = Control (@('ssh-health-timers') + $connection)
    $installed = $inventory.timers | Where-Object unit -CEQ 'backup-inactive.timer'
    $alias = $inventory.timers | Where-Object unit -CEQ 'cache-alias.timer'
    $loaded = $inventory.timers | Where-Object unit -CEQ 'cache-refresh.timer'
    if ($inventory.pane -ne $remote -or $inventory.connection_generation -ne $Generation -or
        $inventory.endpoint -cne $endpoint -or !$inventory.installed_complete -or $inventory.timers.Count -ne 5 -or
        $installed.unit_file_state -cne 'disabled' -or $installed.listed_in_schedule -or $null -ne $installed.next -or
        !$alias -or $alias.inspectable -or !$loaded.listed_in_schedule -or $loaded.activates[0] -cne 'cache.service') {
        throw 'The CLI inventory lost the schedule, installed state, activation, or SSH connection identity'
    }
    $running = Control (@('ssh-health-timers','--loaded-only') + $connection)
    if ($null -ne $running.installed_complete -or $running.timers.Count -ne 2 -or
        ($running.timers | Where-Object { !$_.listed_in_schedule })) {
        throw 'The loaded-only CLI inventory included installed-file metadata'
    }
    $listMode = Join-Path $fixture 'systemd-timers-mode'
    try {
        [IO.File]::WriteAllText($listMode, 'installed-denied')
        $partial = Control (@('ssh-health-timers') + $connection)
        if ($null -eq $partial.installed_complete -or $partial.installed_complete -or $partial.timers.Count -ne 2) {
            throw 'The CLI inventory did not report partial installed-file coverage'
        }
    } finally {
        [IO.File]::WriteAllText($listMode, 'ok')
    }

    $details = Control (@('ssh-health-timer','--timer','cache-refresh.timer','--calendar-rule','2') + $connection)
    $calendar = [DateTimeOffset]::Parse($details.calendar_preview.occurrences[0])
    $expected = [DateTimeOffset]::Parse('2026-03-07T04:00:00Z').ToLocalTime()
    if ($details.pane -ne $remote -or $details.connection_generation -ne $Generation -or
        $details.endpoint -cne $endpoint -or $details.timer.unit -cne 'cache-refresh.timer' -or
        $details.runtime.substate -cne 'waiting' -or $details.timer.unit_file_state -cne 'enabled' -or
        $details.settings.randomized_delay -cne '5min' -or $details.rules.Count -ne 3 -or
        $details.calendar_rules.Count -ne 2 -or $details.calendar_preview.rule -ne 2 -or
        $details.calendar_preview.expression -cne 'Sat *-*-* 04:00:00' -or
        $details.calendar_preview.occurrences.Count -ne 1 -or $calendar -ne $expected -or $calendar.Offset -ne $expected.Offset) {
        throw 'The CLI inspection selected the wrong calendar rule or lost schedule metadata'
    }
    $inactive = Control (@('ssh-health-timer','--timer','backup-inactive.timer') + $connection)
    if ($inactive.timer.listed_in_schedule -or $inactive.runtime.active_state -cne 'inactive' -or
        $inactive.timer.unit_file_state -cne 'disabled' -or $null -ne $inactive.calendar_preview) {
        throw 'The CLI inspection expected the disabled timer to have a loaded schedule'
    }
    $missing = & $Cli --pid $app.Id ssh-health-timer --timer backup-inactive.timer --calendar-rule 2 @connection | ConvertFrom-Json
    if ($LASTEXITCODE -ne 1 -or $missing.ok -or $missing.error -notlike '*no calendar rule with that number*') {
        throw 'The CLI accepted an out-of-range calendar rule'
    }
    $stale = & $Cli --pid $app.Id ssh-health-timers --pane $remote --connection-generation ([long]$Generation + 1) | ConvertFrom-Json
    if ($LASTEXITCODE -ne 1 -or $stale.ok -or $stale.error -notlike '*no longer has that authenticated SSH connection*') {
        throw 'The timer CLI accepted a stale connection generation'
    }
    if (!(Sessions | Where-Object { $_.id -eq $local -and $_.active }) -or (Find-Element 'SSH Health panel')) {
        throw 'Timer inspection changed focus or opened the sidebar'
    }
    Assert-LiveShell 'shell-after-cli-timer-queries/'
    $null = Control @('focus-pane','--pane',"$remote")
}

$app = Start-Process -FilePath $Gui -ArgumentList @('--profiles',('"' + $profiles + '"'),'--profile','palette-ssh') -WindowStyle Hidden -PassThru -RedirectStandardError (Join-Path $State 'gui.log')
try {
    $window = Wait-InputWindow
    $null = Wait-Until 'control pipe' { Test-Path -LiteralPath (Get-ControlManifestPath $app.Id) }
    $remote = (Control @('list')).sessions[0].id
    $generation = (Control @('wait-ssh-connected','--pane',"$remote",'--timeout','15')).connection_generation
    Assert-TimerCli "$generation"
    Invoke-Button (Get-NativeMenuAction 'Tab menu' 'SSH Health')
    Click-Service 'Systemd services'
    $null = Wait-Until 'service inventory request reaches the peer' {
        Read-LiveLogTrace $trace | Where-Object { $_ -like 'services *' } | Select-Object -First 1
    }
    Assert-LiveShell 'shell-before-service-list/'
    [IO.File]::WriteAllText($mode, 'ok')
    [IO.File]::WriteAllText($release, '')
    $null = Wait-Until 'four combined installed and loaded services' { Find-Element '4 of 4 services' }
    $null = Wait-Until 'installed service that is not loaded' { Find-Element 'Journal for unused.service' $button }
    if (Find-Element 'Journal for worker@.service' $button) { throw 'A service template exposed a journal action' }
    if (Find-Element 'Inspect service worker@.service' $button) { throw 'A service template exposed inspection' }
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
    $dot = ' ' + [char]0xb7 + ' '
    $started = [DateTimeOffset]::Parse('2026-01-01T00:05:00Z').ToLocalTime().ToString(
        'yyyy-MM-dd HH:mm:ss zzz', [Globalization.CultureInfo]::InvariantCulture)
    $finished = [DateTimeOffset]::Parse('2026-07-01T00:05:00Z').ToLocalTime().ToString(
        'yyyy-MM-dd HH:mm:ss zzz', [Globalization.CultureInfo]::InvariantCulture)
    Click-Service 'Timers'
    $timerFilter = Wait-Until 'loaded and installed timers show their available metadata' {
        if ((Find-Element '5 of 5 timers') -and (Find-Element "Next scheduled${dot}$finished") -and
            (Find-Element "Last triggered${dot}$started") -and (Find-Element 'No next trigger reported') -and
            (Find-Element 'Activates maintenance.target') -and (Find-Element 'cache-alias.timer') -and
            (Find-Element "Unit file state${dot}enabled") -and !(Find-Element 'Inspect timer cache-alias.timer' $button)) {
            Find-Element 'Filter systemd timers'
        }
    }
    $timerFilter.GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern).SetValue('disabled')
    $null = Wait-Until 'the state filter finds the disabled timer and template' {
        (Find-Element '2 of 5 timers') -and (Find-Element 'backup-inactive.timer') -and
            (Find-Element 'recovery@.timer') -and (Find-Element 'No loaded schedule') -and
            !(Find-Element 'Inspect timer recovery@.timer' $button)
    }
    Click-Service 'Inspect timer backup-inactive.timer'
    $null = Wait-Until 'inactive timer details report configuration without a loaded schedule' {
        $runtime = Get-ServiceDetails 'runtime' 'timer'
        $schedule = Get-ServiceDetails 'schedule' 'timer'
        (Find-Element 'Fixture inactive backup') -and (Find-Element 'No loaded schedule') -and
            (Find-Element 'Journal for timer service backup-inactive.service' $button) -and
            $runtime -and $runtime.Contains("Active state${dot}inactive") -and
            $runtime.Contains("Unit file state${dot}disabled") -and
            $schedule -and $schedule.Contains("OnCalendar${dot}Mon *-*-* 04:00:00 UTC")
    }
    Assert-LiveShell 'shell-during-inactive-timer-inspection/'
    Click-Service 'Back to timers'
    $timerFilter = Wait-Until 'Back restores the disabled timer file filter' {
        if (Find-Element '2 of 5 timers') { Find-Element 'Filter systemd timers' }
    }
    $timerFilter.GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern).SetValue('cache.service')
    $null = Wait-Until 'filter by activated service finds its timer' {
        (Find-Element '1 of 5 timers') -and (Find-Element 'cache-refresh.timer') -and
            !(Find-Element 'maintenance.timer')
    }
    Assert-LiveShell 'shell-during-timer-list/'
    Click-Service 'Inspect timer cache-refresh.timer'
    $null = Wait-Until 'timer details show effective rules, options, local dates and configuration files' {
        $runtime = Get-ServiceDetails 'runtime' 'timer'
        $schedule = Get-ServiceDetails 'schedule' 'timer'
        $configuration = Get-ServiceDetails 'configuration' 'timer'
        (Find-Element 'Refresh cache from the timer') -and
            (Find-Element "Next scheduled${dot}$finished") -and (Find-Element "Last triggered${dot}$started") -and
            $runtime -and $runtime.Contains("Substate${dot}waiting") -and $runtime.Contains("Timer result${dot}success") -and
            $schedule -and $schedule.Contains("OnCalendar${dot}Mon *-*-* 02:00:00 America/Los_Angeles") -and
            $schedule.Contains("OnCalendar${dot}Sat *-*-* 04:00:00") -and $schedule.Contains("OnBootSec${dot}5min") -and
            $schedule.Contains("Persistent${dot}Yes") -and $schedule.Contains("Randomized delay${dot}5min") -and
            $configuration -and $configuration.Contains("/etc/systemd/system/cache-refresh.timer.d/10 schedule.conf")
    }
    Assert-LiveShell 'shell-during-timer-details/'
    function Get-CalendarLocalTime([string]$Utc) {
        [DateTimeOffset]::Parse($Utc).ToLocalTime().ToString(
            'yyyy-MM-dd HH:mm:ss zzz', [Globalization.CultureInfo]::InvariantCulture)
    }
    $firstCalendar = Get-CalendarLocalTime '2026-03-02T10:00:00Z'
    $secondCalendar = Get-CalendarLocalTime '2026-03-09T09:00:00Z'
    $otherCalendar = Get-CalendarLocalTime '2026-03-07T04:00:00Z'
    Click-Service 'Preview calendar'
    $null = Wait-Until 'the inspected calendar rule shows its occurrences in Windows local time' {
        (Get-JournalSelection 'Calendar rule') -ceq 'Mon *-*-* 02:00:00 America/Los_Angeles' -and
            (Find-Element $firstCalendar) -and (Find-Element $secondCalendar)
    }
    Assert-LiveShell 'shell-during-calendar-preview/'
    Select-NativeComboItem 'Calendar rule' 'Sat *-*-* 04:00:00' -Close
    $null = Wait-Until 'choosing another rule replaces the occurrences' {
        (Find-Element $otherCalendar) -and !(Find-Element $firstCalendar) -and !(Find-Element $secondCalendar)
    }
    [IO.File]::WriteAllText((Join-Path $fixture 'timer-calendar-mode'), 'reject')
    Click-Service 'Refresh calendar preview'
    $null = Wait-Until 'refresh refusal leaves the previous result labelled' {
        (Find-Element $otherCalendar) -and
            (Find-Element "Previous preview${dot}The server rejected the SSH exec request for SSH systemd calendar preview")
    }
    Click-Service 'Back to timer details'
    $null = Wait-Until 'Back restores the inspected schedule' { Get-ServiceDetails 'schedule' 'timer' }
    Click-Service 'Timer journal'
    $null = Wait-Until 'the timer journal opens without switching the terminal feed' {
        (Find-Element 'Find in timer journal') -and
            (Has-JournalText 'Cache refresh timer waiting' 'Timer journal')
    }
    Assert-LiveShell 'shell-during-timer-unit-journal/'
    Select-NativeComboItem 'Journal severity' 'Warnings and above' -Close
    $null = Wait-Until 'timer journal uses its own unit and severity filter' {
        (Has-JournalText 'Cache refresh timer warning' 'Timer journal') -and
            !(Has-JournalText 'Cache refresh timer waiting' 'Timer journal')
    }
    Load-FixtureJournalRange
    $null = Wait-Until 'custom range stays on the same timer at the same severity' {
        Has-JournalText 'Cache refresh timer historical warning' 'Timer journal'
    }
    Save-FixtureJournal (Join-Path $State 'filtered timer journal.txt')
    Click-Service 'Back to timer details'
    $null = Wait-Until 'Back restores the inspected schedule after reading the timer journal' {
        Get-ServiceDetails 'schedule' 'timer'
    }
    $timerTrigger = [DateTimeOffset]::Parse('2026-01-01T00:05:00Z')
    $triggerFrom = $timerTrigger.AddSeconds(-150).ToLocalTime().ToString(
        'yyyy-MM-dd HH:mm:ss zzz', [Globalization.CultureInfo]::InvariantCulture)
    $triggerBefore = $timerTrigger.AddSeconds(150).ToLocalTime().ToString(
        'yyyy-MM-dd HH:mm:ss zzz', [Globalization.CultureInfo]::InvariantCulture)
    $triggerBounds = "From $triggerFrom${dot}Before $triggerBefore"
    Click-Service 'Journal around last trigger for cache.service'
    $null = Wait-Until 'the timer action opens its service journal at the exact Windows-local range' {
        (Find-Element $triggerBounds) -and (Has-JournalText 'cache: around scheduled trigger')
    }
    Assert-LiveShell 'shell-during-timer-trigger-journal/'
    Click-Service 'Back to timer details'
    $null = Wait-Until 'return to the timer after reading its last trigger journal' {
        Get-ServiceDetails 'schedule' 'timer'
    }
    [IO.File]::WriteAllText((Join-Path $fixture 'systemd-timer-details-mode'), 'reject')
    Click-Service 'Refresh timer details'
    $null = Wait-Until 'the inspector retains its timer details after refresh denial' {
        (Find-Element "Previous result${dot}The server rejected the SSH exec request for SSH systemd timer details") -and
            (Get-ServiceDetails 'schedule' 'timer') -and !(Find-Element 'Open unit file in Files' $button) -and
            !(Find-Element 'Timer journal' $button) -and
            !(Find-Element 'Journal around last trigger for cache.service' $button)
    }
    Click-Service 'Journal for timer service cache.service'
    $null = Wait-Until 'timer opens its service journal' { Has-JournalText 'timer service fixture' }
    Click-Service 'Inspect service cache.service'
    $null = Wait-Until 'the activated service has a normal service inspector' { Find-Element 'Fixture cache service' }
    Click-Service 'Activating timers'
    $null = Wait-Until 'only timers for the selected service are shown' {
        (Find-Element 'Timers activating cache.service') -and (Find-Element '1 of 1 timers') -and
            (Find-Element 'Inspect timer cache-refresh.timer' $button) -and !(Find-Element 'maintenance.timer')
    }
    [IO.File]::WriteAllText((Join-Path $fixture 'systemd-timer-details-mode'), 'ok')
    Click-Service 'Inspect timer cache-refresh.timer'
    $null = Wait-Until 'the service timer opens the schedule inspector' { Get-ServiceDetails 'schedule' 'timer' }
    Click-Service 'Journal around last trigger for cache.service'
    $null = Wait-Until 'the service-scoped timer links to the same bounded journal' {
        (Find-Element $triggerBounds) -and (Has-JournalText 'cache: around scheduled trigger')
    }
    Click-Service 'Back to timer details'
    $null = Wait-Until 'Back restores the scoped timer inspector after the trigger journal' {
        Get-ServiceDetails 'schedule' 'timer'
    }
    $timerDetailsPath = Join-Path $fixture 'systemd-timer-details-output'
    $originalTimerDetails = [IO.File]::ReadAllText($timerDetailsPath)
    try {
        [IO.File]::WriteAllText($timerDetailsPath, $originalTimerDetails.Replace('"cache.service"', '"other.service"'))
        Click-Service 'Refresh timer details'
        $null = Wait-Until 'a retargeted timer reports that it no longer activates the service' {
            (Find-Element "Previous result${dot}This timer no longer activates cache.service. Refresh the timer list.") -and
                !(Find-Element 'Open unit file in Files' $button) -and
                !(Find-Element 'Journal around last trigger for cache.service' $button)
        }
    } finally {
        [IO.File]::WriteAllText($timerDetailsPath, $originalTimerDetails)
    }
    Click-Service 'Back to timers'
    $null = Wait-Until 'Back restores the scoped timer list' { Find-Element 'Timers activating cache.service' }
    Click-Service 'Back to service details'
    $null = Wait-Until 'Back restores the original service inspection' { Find-Element 'Fixture cache service' }
    Click-Service 'Back to service journal'
    $null = Wait-Until 'Back restores the timer service journal' { Has-JournalText 'timer service fixture' }
    Click-Service 'Back to timer details'
    $null = Wait-Until 'Back restores the timer details' { Get-ServiceDetails 'schedule' 'timer' }
    Click-Service 'Back to timers'
    $null = Wait-Until 'Back restores the timer filter' { Find-Element '1 of 5 timers' }
    [IO.File]::WriteAllText((Join-Path $fixture 'systemd-timers-mode'), 'installed-denied')
    Click-Service 'Refresh systemd timers'
    $null = Wait-Until 'file-list failure shows the loaded timers and a coverage notice' {
        (Find-Element '1 of 2 timers') -and
            (Find-Element "Installed timer files unavailable${dot}Showing loaded timers") -and
            (Find-Element 'cache-refresh.timer')
    }
    [IO.File]::WriteAllText((Join-Path $fixture 'systemd-timers-mode'), 'ok')
    Click-Service 'Refresh systemd timers'
    $null = Wait-Until 'refresh restores installed file coverage without clearing the filter' {
        (Find-Element '1 of 5 timers') -and !(Find-Element "Installed timer files unavailable${dot}Showing loaded timers")
    }
    [IO.File]::WriteAllText((Join-Path $fixture 'systemd-timers-mode'), 'reject')
    Click-Service 'Refresh systemd timers'
    $null = Wait-Until 'timer refresh denial preserves the filtered list' {
        (Find-Element '1 of 5 timers') -and
            (Find-Element "Previous result${dot}The server rejected the SSH exec request for SSH systemd timers")
    }
    Click-Service 'Back to services'
    $null = Wait-Until 'Back restores the original service filter' { Find-Element '1 of 4 services' }
    Click-Service 'Inspect service worker@demo.service'
    $null = Wait-Until 'service alias, failure details, seasonal local times and resources' {
        $runtime = Get-ServiceDetails 'runtime'
        $resources = Get-ServiceDetails 'resources'
        $configuration = Get-ServiceDetails 'configuration'
        (Find-Element "Canonical unit${dot}worker@canonical.service") -and
            $runtime -and $runtime.Contains("Last started${dot}$started") -and
            $runtime.Contains("Last exited${dot}$finished") -and
            $runtime.Contains("Main process exit code${dot}17") -and
            $runtime.Contains("Automatic restarts${dot}3") -and
            $resources -and $resources.Contains("CPU time${dot}1.250 s") -and
            $resources.Contains("Memory${dot}32.0 MiB") -and $resources.Contains("Tasks${dot}4") -and
            $configuration -and $configuration.Contains("/etc/systemd/service units/worker's unit.service") -and
            $configuration.Contains("Restart policy${dot}on-failure")
    }
    $timerListPath = Join-Path $fixture 'systemd-timers-output'
    $timerRows = @(([IO.File]::ReadAllText($timerListPath) | ConvertFrom-Json))
    $timerRows += @(
        @{ unit = 'worker-run.timer'; activates = 'worker@canonical.service' },
        @{ unit = 'worker-other.timer'; activates = 'worker@canonical-extra.service' }
    )
    [IO.File]::WriteAllText($timerListPath, ($timerRows | ConvertTo-Json -Compress -Depth 4))
    [IO.File]::WriteAllText((Join-Path $fixture 'systemd-timers-mode'), 'ok')
    Click-Service 'Activating timers'
    $null = Wait-Until 'an aliased service lists timers activating its canonical unit' {
        (Find-Element 'Timers activating worker@canonical.service') -and
            (Find-Element '1 of 1 timers') -and (Find-Element 'worker-run.timer') -and
            !(Find-Element 'worker-other.timer')
    }
    Click-Service 'Refresh systemd timers'
    $null = Wait-Until 'refresh keeps the exact canonical service scope' {
        $action = Find-Element 'Inspect timer worker-run.timer' $button
        $action -and $action.Current.IsEnabled -and
            (Find-Element '1 of 1 timers') -and !(Find-Element 'worker-other.timer')
    }
    Click-Service 'Back to service details'
    $null = Wait-Until 'Back restores the aliased service details' {
        Find-Element "Canonical unit${dot}worker@canonical.service"
    }
    Assert-LiveShell 'shell-during-service-inspection/'
    Click-Service 'Inspect main process'
    $null = Wait-Until 'a changed service invocation exposes no process details' {
        (Get-NativeTextLabels | Where-Object { $_.Contains('The service main process changed') }) -and
            !(Find-Element 'Profile this process' $button) -and
            !(Find-Element 'Open working directory in Files' $button)
    }
    [IO.File]::WriteAllText((Join-Path $fixture 'service-main-process-mode'), 'ok')
    Click-Service 'Refresh main process'
    $null = Wait-Until 'the verified main PID opens the existing process fields' {
        (Find-Element "Main PID${dot}42") -and
            (Find-Element '/usr/bin/service-worker') -and
            (Find-Element 'Profile this process' $button) -and
            !(Find-Element 'Open process service journal' $button) -and
            (Find-Element 'service-worker') -and (Find-Element '--label') -and
            (Find-Element 'two words') -and (Find-Element 'Copy argument 2' $button) -and
            (Find-Element 'Open working directory in Files' $button)
    }
    $null = Assert-ProcessToolRow
    Assert-LiveShell 'shell-during-main-process-inspection/'
    [IO.File]::WriteAllText((Join-Path $fixture 'process-memory-mode'), 'full')
    Click-Service 'Inspect process memory'
    $null = Wait-Until 'systemd main process opens the same memory breakdown' {
        (Find-Element 'Resident (RSS)') -and (Find-Element '4.0 MiB') -and
            (Find-Element 'Proportional resident (PSS)') -and (Find-Element '1.5 MiB')
    }
    Click-Service 'Back to process details'
    [IO.File]::WriteAllText((Join-Path $fixture 'process-threads-mode'), 'sample')
    Click-Service 'Inspect process threads'
    $null = Wait-Until 'systemd main process opens the same thread ranking' {
        (Find-Element "hot worker${dot}TID 43") -and (Find-Element "CPU 60.0%${dot}Running${dot}Last CPU 2")
    }
    Click-Service 'Back to process details'
    [IO.File]::WriteAllText((Join-Path $fixture 'process-io-mode'), 'full')
    Click-Service 'Inspect process I/O'
    $null = Wait-Until 'systemd main process opens the same I/O counters' {
        (Find-Element 'Storage reads') -and (Find-Element "4.0 KiB/s${dot}8.0 KiB total") -and
            (Find-Element "2.0 calls/s${dot}12 calls total")
    }
    Click-Service 'Back to process details'
    Click-Service 'Open files and handles'
    $null = Wait-Until 'systemd main process opens its captured PID and start time' {
        (Find-Element '4 of 4 handles') -and (Find-Element 'socket:[90]') -and
            (Find-Element "Local 127.0.0.1:8080${dot}Peer 192.0.2.1:49153") -and
            (Find-Element '/var/log/worker.log (deleted)')
    }
    Assert-LiveShell 'shell-during-main-process-handles/'
    Click-Service 'Back to process details'
    Click-Service 'Back to service details'
    $null = Wait-Until 'back from the main process restores the selected service' {
        (Find-Element "Canonical unit${dot}worker@canonical.service") -and
            (Get-ServiceDetails 'runtime').Contains("Main PID${dot}42")
    }
    $detailMode = Join-Path $fixture 'service-details-mode'
    [IO.File]::WriteAllText($detailMode, 'different')
    Click-Service 'Refresh service details'
    $null = Wait-Until 'a different service cannot replace the last verified details' {
        (Find-Element "Previous result${dot}Systemd no longer reports the selected service") -and
            (Get-ServiceDetails 'runtime').Contains("Main process exit code${dot}17") -and
            !(Find-Element 'Open unit file in Files' $button)
    }
    [IO.File]::WriteAllText($detailMode, 'ok')
    Click-Service 'Back to services'
    $null = Wait-Until 'back from inspection preserves the service filter' { Find-Element '1 of 4 services' }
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
            @(Read-LiveLogTrace $trace | Where-Object { $_ -like 'journal *' }).Count -eq 2
    }
    (Find-Element $clockName $checkBoxType).GetCurrentPattern($toggle).Toggle()
    $field = Wait-Until 'journal search field' { Find-Element 'Find in service journal' }
    $field.GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern).SetValue('worker [ready]')
    Click-Service 'Find'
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
    Click-Service 'Inspect service worker@demo.service'
    $null = Wait-Until 'details can also open from the selected service journal' { Get-ServiceDetails 'runtime' }
    Click-Service 'Journal for this invocation'
    $null = Wait-Until 'the pinned ID and only its journal entries are displayed' {
        (Find-Element 'Invocation ID 0123456789abcdef0123456789abcdef') -and
            (Has-JournalText 'pinned invocation ready' 'Invocation journal') -and
            !(Has-JournalText 'exact service marker' 'Invocation journal')
    }
    Click-Service 'Refresh invocation journal'
    $null = Wait-Until 'refresh uses the identical invocation filter' {
        @(Read-LiveLogTrace $trace | Where-Object { $_ -like 'invocation-journal *' }).Count -eq 2 -and
            (Has-JournalText 'pinned invocation ready' 'Invocation journal')
    }
    Click-Service 'Follow log'
    $invocationChannel = Wait-LiveLogChannel $followTrace 1
    $null = Wait-Until 'the invocation follow stream is visible' {
        Has-JournalText 'pinned invocation follow' 'Invocation journal'
    }
    Assert-LiveShell 'shell-during-invocation-follow/'
    Select-NativeComboItem 'Journal severity' 'Warnings and above' -Close
    Wait-LiveLogClose $followTrace $invocationChannel
    $invocationWarning = Wait-LiveLogChannel $followTrace 2
    $null = Wait-Until 'the same invocation follows only warnings' {
        (Find-Element 'Invocation ID 0123456789abcdef0123456789abcdef') -and
            (Has-JournalText 'pinned invocation warning follow' 'Invocation journal') -and
            !(Has-JournalText 'pinned invocation follow' 'Invocation journal')
    }
    Load-FixtureJournalRange
    Wait-LiveLogClose $followTrace $invocationWarning
    $null = Wait-Until 'the historical invocation range uses the warning cutoff' {
        (Has-JournalText 'pinned invocation historical warning' 'Invocation journal') -and
            !(Has-JournalText 'pinned invocation warning follow' 'Invocation journal')
    }
    Save-FixtureJournal (Join-Path $State 'filtered invocation journal.txt')
    Click-Service 'Back to service details'
    $null = Wait-Until 'Back restores the service inspector' { Get-ServiceDetails 'runtime' }
    Click-Service 'Recent service runs'
    $older = 'ffffffffffffffffffffffffffffffff'
    $null = Wait-Until 'recent runs show the scan scope and Windows-local journal times' {
        (Find-Element 'Times observed in the latest 2 journal records') -and
            (Find-Element $started) -and (Find-Element $finished) -and
            (Find-Element "Journal for invocation $older" $button)
    }
    Click-Service "Journal for invocation $older"
    $null = Wait-Until 'choosing an older run opens only its journal' {
        (Find-Element "Invocation ID $older") -and
            (Has-JournalText 'older service run fixture' 'Invocation journal') -and
            !(Has-JournalText 'pinned invocation ready' 'Invocation journal')
    }
    Click-Service 'Back to service runs'
    $null = Wait-Until 'Back restores the service run picker' {
        Find-Element "Journal for invocation $older" $button
    }
    $latest = '0123456789abcdef0123456789abcdef'
    $olderChoice = "$started${dot}$older"
    $latestChoice = "$finished${dot}$latest"
    $null = Wait-Until 'the preceding run is Before and the latest run is After by default' {
        (Get-JournalSelection 'Before service run') -ceq $olderChoice -and
            (Get-JournalSelection 'After service run') -ceq $latestChoice
    }
    Select-NativeComboItem 'Before service run' $latestChoice -Close
    $null = Wait-Until 'comparing the same run is disabled' {
        $compare = Find-Element 'Compare run journals' $button
        $compare -and !$compare.Current.IsEnabled -and (Get-JournalSelection 'Before service run') -ceq $latestChoice
    }
    Select-NativeComboItem 'After service run' $olderChoice -Close
    Select-NativeComboItem 'Service run severity' 'Errors and above' -Close
    $null = Wait-Until 'the comparison error cutoff is selected' {
        (Get-JournalSelection 'Service run severity') -ceq 'Errors and above'
    }
    Click-Service 'Compare run journals'
    $null = Wait-Until 'the comparison displays the two exact runs in the chosen order' {
        (Find-Element "Before${dot}Before service run journal.txt") -and
            (Find-Element "After${dot}After service run journal.txt") -and
            (Find-Element "Systemd journal for worker@canonical.service${dot}Invocation $latest") -and
            (Find-Element "Systemd journal for worker@canonical.service${dot}Invocation $older") -and
            (Find-Element 'older service run error fixture') -and
            @(Get-NativeTextLabels | Where-Object { $_ -ceq "Journal severity${dot}Errors and above" }).Count -eq 2
    }
    Assert-LiveShell 'shell-after-service-run-comparison/'
    $archive = Join-Path $State 'service run comparison.w11log'
    Invoke-Button (Get-ScrollableMenuAction 'Export log comparison' ('Save reopenable log comparison' + [char]0x2026) -VisibleItem)
    $dialog = Wait-OwnedDialog 'Save SSH log comparison'
    $null = Wait-Until 'choose the service run comparison archive path' {
        [FixtureDialog]::SetCommonDialogFilename($dialog, $archive) -or
            [FixtureDialog]::SetTimestampedFilename($dialog, $archive, 'ssh-log-comparison.w11log')
    }
    $null = Wait-Until 'save the service run comparison archive' { [FixtureDialog]::ClickButton($dialog, 1) }
    $null = Wait-Until 'the service run comparison archive is written' { [IO.File]::Exists($archive) }
    Click-Service 'Go back in active view'
    $null = Wait-Until 'the selected run order survives returning from the comparison' {
        (Get-JournalSelection 'Before service run') -ceq $latestChoice -and
            (Get-JournalSelection 'After service run') -ceq $olderChoice -and
            (Get-JournalSelection 'Service run severity') -ceq 'Errors and above'
    }
    Click-Service 'Back to service details'
    Click-Service 'Dependencies'
    $null = Wait-Until 'first dependency page contains the first twenty sorted units' {
        (Find-Element '24 of 24 related units') -and (Find-Element '1 / 2') -and
            (Find-Element 'backend-19.target') -and !(Find-Element 'cache.service')
    }
    Click-Service 'Next'
    $field = Wait-Until 'second page shows ordering-only units and reverse dependencies' {
        if ((Find-Element '2 / 2') -and (Find-Element 'network.target') -and (Find-Element 'WantedBy') -and
            (Find-Element "Requires${dot}After") -and
            !(Find-Element 'Inspect related service network.target' $button)) {
            Find-Element 'Filter service dependencies'
        }
    }
    $field.GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern).SetValue('requires')
    $null = Wait-Until 'filtering by Requires hides ordering-only units' {
        (Find-Element '1 of 24 related units') -and !(Find-Element 'network.target')
    }
    Click-Service 'Inspect related service cache.service'
    $null = Wait-Until 'related service opens by its own exact unit' { Find-Element 'Fixture cache service' }
    Assert-LiveShell 'shell-during-related-service-inspection/'
    Click-Service 'Back to dependencies'
    $null = Wait-Until 'Back restores the dependency filter' {
        (Find-Element '1 of 24 related units') -and (Find-Element 'Inspect related service cache.service' $button)
    }
    Click-Service 'Back to service details'
    Click-Service 'Back to service journal'
    $null = Wait-Until 'service journal keeps the selected result after inspection' {
        (Find-Element $firstMatch) -and (Has-JournalText 'Worker [ready] first')
    }
    [IO.File]::WriteAllText($mode, 'reject')
    Click-Service 'Refresh service journal'
    $null = Wait-Until 'journal denial is reported without clearing the saved output' {
        $result = Find-Element 'Service journal'
        $result -and (Find-Element $firstMatch) -and (@(Read-LiveLogTrace $trace | Where-Object { $_ -like 'journal *' }).Count -ge 3) -and
            (Find-Element 'Refresh service journal' $button).Current.IsEnabled -and
            (Find-Element ('Previous result ' + [char]0xb7 + ' The server rejected the SSH exec request for SSH service journal'))
    }
    Assert-LiveShell 'shell-after-journal-denial/'
    Click-Service 'Follow log'
    $firstChannel = Wait-LiveLogChannel $followTrace 3
    $null = Wait-Until 'follow starts with the current tail' {
        (Find-Element 'Following live output') -and (Has-JournalText 'initial journal follow line')
    }
    Assert-LiveShell 'shell-during-journal-follow/'
    [IO.File]::AppendAllText($followOutput, "appended journal entry`n")
    $null = Wait-Until 'a later journal batch is visible' { Has-JournalText 'appended journal entry' }
    $field = Wait-Until 'live journal search field' { Find-Element 'Find in service journal' }
    $field.GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern).SetValue('appended journal entry')
    Click-Service 'Show only matching live lines'
    (Wait-CheckBox 'Hide matches' 'Off').Toggle()
    $null = Wait-Until 'the newest retained line is hidden' {
        (Has-JournalText 'initial journal follow line') -and !(Has-JournalText 'appended journal entry')
    }
    Click-Service 'Pause follow'
    Wait-LiveLogClose $followTrace $firstChannel
    $null = Wait-Until 'pause highlights the last visible line and restores the hidden context' {
        (Find-Element 'Showing line 1') -and (Find-Element 'Copy log entry' $button) -and
            (Has-JournalText 'initial journal follow line') -and (Has-JournalText 'appended journal entry')
    }
    [IO.File]::AppendAllText($followOutput, "new entry while paused`n")
    $null = Wait-Until 'the paused document is retained' { Find-Element 'Live follow paused' }
    if (Has-JournalText 'new entry while paused') { throw 'A paused document accepted live output' }
    $field = Wait-Until 'paused journal search field' { Find-Element 'Find in service journal' }
    $field.GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern).SetValue('appended journal entry')
    Click-Service 'Find'
    $null = Wait-Until 'retained journal lines are searchable' { Find-Element "Match 1 of 1${dot}line 2" }
    Click-Service 'Follow log'
    $secondChannel = Wait-LiveLogChannel $followTrace 4
    $null = Wait-Until 'resume shows output received during pause without duplicates' {
        $log = Find-Element 'Service journal'
        if ($log) {
            $text = $log.GetCurrentPattern([System.Windows.Automation.TextPattern]::Pattern).DocumentRange.GetText(-1)
            $text.Contains('new entry while paused') -and [regex]::Matches($text, 'appended journal entry').Count -eq 1
        }
    }
    Select-NativeComboItem 'Journal severity' 'Warnings and above' -Close
    Wait-LiveLogClose $followTrace $secondChannel
    $null = Wait-Until 'a rejected cutoff retains and labels the unfiltered result' {
        (Find-Element "Displayed result${dot}All severities") -and
            (Find-Element "Previous result${dot}The server rejected the SSH exec request for SSH service journal") -and
            (Has-JournalText 'new entry while paused')
    }
    [IO.File]::WriteAllText($mode, 'ok')
    Click-Service 'Refresh service journal'
    $null = Wait-Until 'recent service entries use the warning cutoff' {
        (Has-JournalText 'worker: recent warning') -and !(Has-JournalText 'new entry while paused')
    }
    Click-Service 'Follow log'
    $warningChannel = Wait-LiveLogChannel $followTrace 5
    $null = Wait-Until 'the live service journal receives warnings' { Has-JournalText 'initial warning on follow' }
    Select-NativeComboItem 'Journal severity' 'Errors and above' -Close
    Wait-LiveLogClose $followTrace $warningChannel
    $errorChannel = Wait-LiveLogChannel $followTrace 6
    $null = Wait-Until 'the live service journal switches to errors' {
        (Has-JournalText 'initial error on follow') -and !(Has-JournalText 'initial warning on follow')
    }
    Assert-LiveShell 'shell-during-filtered-journal-follow/'
    Load-FixtureJournalRange
    Wait-LiveLogClose $followTrace $errorChannel
    $null = Wait-Until 'the historical service range receives errors' {
        (Has-JournalText 'worker: historical error') -and !(Has-JournalText 'initial error on follow')
    }
    Save-FixtureJournal (Join-Path $State 'filtered service journal.txt')
    Click-Service 'Back to services'
    $null = Wait-Until 'return to the same service filter' { Find-Element '1 of 4 services' }
    Click-Service 'Inspect service worker@demo.service'
    Click-Service 'Open unit file in Files'
    $null = Wait-Until 'the original SSH pane previews the literal service file' {
        $field = Find-Element 'File contents'
        if (!$field -or $field.Current.AutomationId -ne 'sftp-preview-text') { return }
        $text = $field.GetCurrentPattern([System.Windows.Automation.TextPattern]::Pattern).DocumentRange.GetText(-1)
        $text.Contains('Description=Exact inspected unit file') -and
            $text.Contains('ExecStart=/bin/true') -and
            !(Find-Element 'Refresh service details' $button)
    }
    Assert-LiveShell 'shell-after-unit-preview/'
    Click-Service 'Close preview'
    $null = Wait-Until 'the unit file stays selected in its containing folder' {
        (Find-Element "worker's unit.service") -and (Find-Element "/etc/systemd/service units")
    }
    Close-ServiceFiles
    $overridePath = "/etc/systemd/service units/worker overrides.d/90-operator's override.conf"
    $override = Get-NativeMenuAction 'Drop-ins' $overridePath
    # Keep the picker open across a Health polling interval before choosing.
    Start-Sleep -Milliseconds 1150
    Invoke-Button $override
    $null = Wait-Until 'opens the selected drop-in among the reported paths' {
        $field = Find-Element 'File contents'
        if (!$field -or $field.Current.AutomationId -ne 'sftp-preview-text') { return }
        $text = $field.GetCurrentPattern([System.Windows.Automation.TextPattern]::Pattern).DocumentRange.GetText(-1)
        $text.Contains('# Exact selected drop-in') -and $text.Contains('Nice=9')
    }
    Assert-LiveShell 'shell-after-drop-in-preview/'
    Click-Service 'Close preview'
    $null = Wait-Until 'the drop-in preview closes' { !(Find-Element 'Close preview' $button) }
    Close-ServiceFiles
    Click-Service 'Inspect main process'
    Click-Service 'Open working directory in Files'
    $null = Wait-Until 'the verified service process opens its literal directory in Files' {
        (Find-Element '/work area') -and (Find-Element 'service note.txt') -and
            !(Find-Element 'Back to service details' $button)
    }
    Assert-LiveShell 'shell-after-service-process-directory/'
    Click-Service 'Close files'
    $null = Wait-Until 'Files returns to the verified service process' {
        !(Find-Element 'Close files' $button) -and (Find-Element "Main PID${dot}42") -and
            (Find-Element '/usr/bin/service-worker') -and (Find-Element 'Back to service details' $button)
    }
    Click-Service 'Back to service details'
    Click-Service 'Back to services'
    $null = Wait-Until 'all three Files visits preserve the original service filter' {
        (Find-Element '1 of 4 services') -and (Find-Element 'Inspect service worker@demo.service' $button)
    }
    [IO.File]::WriteAllText((Join-Path $fixture 'systemd-timers-mode'), 'ok')
    [IO.File]::WriteAllText((Join-Path $fixture 'systemd-timer-details-mode'), 'ok')
    Click-Service 'Timers'
    Click-Service 'Inspect timer cache-refresh.timer'
    Click-Service 'Open unit file in Files'
    $null = Wait-Until 'the timer unit opens in the original SSH pane as a read-only preview' {
        $field = Find-Element 'File contents'
        if (!$field -or $field.Current.AutomationId -ne 'sftp-preview-text') { return }
        $text = $field.GetCurrentPattern([System.Windows.Automation.TextPattern]::Pattern).DocumentRange.GetText(-1)
        $text.Contains('Description=Exact inspected timer file') -and $text.Contains('OnBootSec=5min')
    }
    Assert-LiveShell 'shell-after-timer-file-preview/'
    Click-Service 'Close preview'
    $null = Wait-Until 'closing the timer preview leaves the containing folder visible' {
        (Find-Element 'cache-refresh.timer') -and (Find-Element '/etc/systemd/system')
    }
    Close-TimerFiles
    $timerOverride = "/etc/systemd/system/cache-refresh.timer.d/90-operator's schedule.conf"
    Invoke-Button (Get-ScrollableMenuAction 'Drop-ins' $timerOverride -VisibleItem -HalfPage)
    $null = Wait-Until 'the chosen timer drop-in opens with its exact contents' {
        $field = Find-Element 'File contents'
        if (!$field -or $field.Current.AutomationId -ne 'sftp-preview-text') { return }
        $text = $field.GetCurrentPattern([System.Windows.Automation.TextPattern]::Pattern).DocumentRange.GetText(-1)
        $text.Contains('# Exact selected timer drop-in') -and $text.Contains('RandomizedDelaySec=7min')
    }
    Assert-LiveShell 'shell-after-timer-drop-in-preview/'
    Click-Service 'Close preview'
    $null = Wait-Until 'close the timer drop-in preview' { !(Find-Element 'Close preview' $button) }
    Close-TimerFiles

    $ssh = (Get-Content -Raw -LiteralPath $profiles | ConvertFrom-Json).profiles.'palette-ssh'
    $endpoint = "$($ssh.user)@$($ssh.host):$($ssh.port)"
    $timerControlTrace = Join-Path $fixture 'timer-control-trace'
    $timerControlMode = Join-Path $fixture 'timer-control-mode'
    function Review-Timer([string]$Action) {
        Click-Service "$Action timer"
        $null = Wait-Until 'review shows the exact timer, endpoint and configured activation' {
            (Find-Element "Review $Action timer") -and
                (Find-Element "SSH $endpoint") -and
                (Find-Element "$Action cache-refresh.timer") -and
                (Find-Element 'Configured to activate cache.service') -and
                (Find-Element "Confirm $Action" $button)
        }
    }
    Review-Timer 'Restart'
    $null = Wait-Until 'the restart review calls out an immediate trigger' {
        Find-Element 'An elapsed or missed trigger may activate the configured units immediately.'
    }
    Click-Service 'Back to timer details'
    if ([IO.File]::ReadAllText($timerControlTrace)) { throw 'An unconfirmed timer action reached SSH' }

    [IO.File]::WriteAllText($timerControlMode, 'ok')
    Review-Timer 'Disable'
    $null = Wait-Until 'the disable review shows persistent scope' {
        (Find-Element "Unit file state${dot}enabled") -and
            (Find-Element "Remove the timer's persistent enablement links. Its install rules may also affect related units. Use Stop to end a running schedule.")
    }
    if ([IO.File]::ReadAllText($timerControlTrace)) { throw 'Opening an enablement review reached SSH' }
    Click-Service 'Confirm Disable'
    $null = Wait-Until 'disable refreshes persistent enablement and preserves the active schedule' {
        $enable = Find-Element 'Enable timer' $button
        $runtime = Get-ServiceDetails 'runtime' 'timer'
        $enable -and $enable.Current.IsEnabled -and $runtime -and
            $runtime.Contains("Unit file state${dot}disabled") -and $runtime.Contains("Active state${dot}active") -and
            (Find-Element "Disable cache-refresh.timer on $endpoint${dot}Completed")
    }
    Review-Timer 'Enable'
    $null = Wait-Until 'the enable review shows persistent scope' {
        (Find-Element "Unit file state${dot}disabled") -and
            (Find-Element 'Enable this timer persistently using its install rules, which may also enable related units. Use Start to activate it now.')
    }
    Click-Service 'Confirm Enable'
    $null = Wait-Until 'enable refreshes persistent enablement' {
        $disable = Find-Element 'Disable timer' $button
        $runtime = Get-ServiceDetails 'runtime' 'timer'
        $disable -and $disable.Current.IsEnabled -and $runtime -and
            $runtime.Contains("Unit file state${dot}enabled") -and $runtime.Contains("Active state${dot}active") -and
            (Find-Element "Enable cache-refresh.timer on $endpoint${dot}Completed")
    }

    [IO.File]::WriteAllText($timerControlMode, 'hold')
    Review-Timer 'Stop'
    if (@([IO.File]::ReadAllLines($timerControlTrace)).Count -ne 2) { throw 'Opening a timer review reached SSH' }
    Click-Service 'Confirm Stop'
    $null = Wait-Until 'the stop reaches SSH and other controls are disabled while pending' {
        $start = Find-Element 'Start timer' $button
        $start -and !$start.Current.IsEnabled -and ([IO.File]::ReadAllText($timerControlTrace) -match ' stop')
    }
    Assert-LiveShell 'shell-during-reviewed-timer-stop/'
    [IO.File]::WriteAllText((Join-Path $fixture 'timer-control-release'), '')
    $null = Wait-Until 'the acknowledged stop refreshes the exact timer inspector' {
        $runtime = Get-ServiceDetails 'runtime' 'timer'
        (Find-Element "Stop cache-refresh.timer on $endpoint${dot}Completed") -and
            (Find-Element 'No loaded schedule') -and
            $runtime -and $runtime.Contains("Active state${dot}inactive")
    }

    [IO.File]::WriteAllText($timerControlMode, 'retarget')
    Review-Timer 'Start'
    Click-Service 'Confirm Start'
    $null = Wait-Until 'a remote timer retarget refuses the reviewed start' {
        Find-Element "Start cache-refresh.timer on $endpoint${dot}Failed (exit 1)${dot}The units activated by this timer changed. Refresh timer details."
    }

    [IO.File]::WriteAllText($timerControlMode, 'no-status')
    Review-Timer 'Restart'
    Click-Service 'Confirm Restart'
    $null = Wait-Until 'a missing exit status stays unconfirmed' {
        $start = Find-Element 'Start timer' $button
        $start -and $start.Current.IsEnabled -and
            (Find-Element "Restart cache-refresh.timer on $endpoint${dot}Outcome unconfirmed${dot}The action channel ended without an exit status. Check the timer state before trying again.")
    }
    Click-Service 'Back to timers'
    $timerFilter = Wait-Until 'return to the timer filter after the action' { Find-Element 'Filter systemd timers' }
    $timerFilter.GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern).SetValue('cache-refresh')
    $null = Wait-Until 'the timer list refreshes the stopped schedule' {
        (Find-Element '1 of 7 timers') -and (Find-Element 'No loaded schedule') -and
            !(Find-Element "Next scheduled${dot}$finished")
    }
} catch {
    $labels = (Get-NativeTextLabels) -join ' | '
    $preview = Find-Element 'File contents'
    $text = if ($preview) {
        $preview.GetCurrentPattern([System.Windows.Automation.TextPattern]::Pattern).DocumentRange.GetText(-1)
    }
    throw "$($_.Exception.Message)$([char]10)$($_.ScriptStackTrace)$([char]10)Labels: $labels$([char]10)Preview: $text"
} finally {
    Close-FixtureApp $app
}
