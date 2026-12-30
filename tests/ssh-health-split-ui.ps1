param([Parameter(Mandatory)][string]$Gui, [Parameter(Mandatory)][string]$Cli,
      [Parameter(Mandatory)][string]$State)
. (Join-Path $PSScriptRoot 'support/mixed-tab-layout.ps1')
. (Join-Path $PSScriptRoot 'support/ssh-log-follow.ps1')
$keymap.shortcuts.split_right = 'F14'
[IO.File]::WriteAllText($env:W11TERM_SETTINGS_PATH, ($keymap | ConvertTo-Json))
$fixture = [IO.File]::ReadAllText((Join-Path $State 'fixture-root'))
function Write-Sample($uptime, $available) {
    $body = "w11term-health-v1`nuptime`t$uptime`nload`t0.1`t0.2`t0.3`ncpu`tcpu`t100`t0`t0`t400`nmemory`tMemTotal`t8192`nmemory`tMemFree`t$available`nmemory`tMemAvailable`t$available`nend`n"
    [IO.File]::WriteAllText((Join-Path $fixture 'health-sample'), $body)
}
function Get-RamPeaks($pane) {
    (Control @('ssh-health-history','--pane',"$pane")).history.buckets |
        ForEach-Object { $_.peaks.memory.ram_used_percent }
}
function Get-HealthProbeCount {
    $events = Read-LiveLogTrace (Join-Path $fixture 'health-trace')
    @($events | Where-Object { $_ -like 'probe *' }).Count
}
function Click-Health([string]$Name) {
    Invoke-Button (Wait-Until "enabled '$Name'" {
        $item = Find-Element $Name $button
        if ($item -and $item.Current.IsEnabled) { $item }
    })
}
function Get-HealthChoice([string]$Name) {
    $field = Find-Element $Name ([System.Windows.Automation.ControlType]::ComboBox)
    if ($field) {
        $pattern = $field.GetCurrentPattern([System.Windows.Automation.SelectionPattern]::Pattern)
        $pattern.Current.GetSelection() | ForEach-Object { $_.Current.Name }
    }
}
function Wait-FilteredProcesses {
    $null = Wait-CheckBox 'Process tree' On
    $null = Wait-Until 'PID order and the filtered worker with its parent' {
        $field = Find-Element 'Filter processes'
        $field -and $field.GetCurrentPattern($value).Current.Value -ceq 'worker ppid:42' -and
            (Get-HealthChoice 'Process order') -ceq 'PID' -and
            (Find-Element ('1 of 28 processes ' + [char]0xb7 + ' 1 parent row')) -and
            (Find-Element 'PID 42') -and (Find-Element 'PID 222')
    }
}
function Wait-FilteredServices([int]$Total) {
    $null = Wait-Until "both running workers in recent order out of $Total services" {
        if (!(Find-Element "2 of $Total services")) { return }
        $recent = Find-Element 'Inspect service z-restarted.service' $button
        $older = Find-Element 'Inspect service overlay-worker.service' $button
        $field = Find-Element 'Filter systemd services'
        $recent -and $older -and $recent.Current.BoundingRectangle.Top -lt $older.Current.BoundingRectangle.Top -and
            $field -and $field.GetCurrentPattern($value).Current.Value -ceq 'worker' -and
            (Get-HealthChoice 'Service status') -ceq 'Running' -and
            (Get-HealthChoice 'Service order') -ceq 'Recent starts'
    }
}
$value = [System.Windows.Automation.ValuePattern]::Pattern
Write-Sample '100.00' 2048
$app = Start-Process -FilePath $Gui -ArgumentList @('--profiles',('"' + $profiles + '"'),'--profile','palette-ssh') -WindowStyle Hidden -PassThru -RedirectStandardError (Join-Path $State 'gui.log')
try {
    $window = Wait-InputWindow
    $first = (Control @('list')).sessions[0].id
    $null = Control @('wait-ssh-connected','--pane',"$first",'--timeout','15')
    Run-Palette 'SSH Health'
    $null = Wait-Until 'the first sample' { Find-Element '2.0 MiB available of 8.0 MiB' }
    Write-Sample '105.00' 6144
    $null = Wait-Until 'a cooler sample in another time interval' { (Get-RamPeaks $first) -contains 25 } 20
    # Split while the terminal has keyboard focus, before editing Health filters.
    Press-Key 0x7d # F14, split the focused SSH shell without specifying a profile
    $sibling = Wait-Until 'the second shell' {
        ((Control @('list')).sessions | Where-Object id -ne $first | Select-Object -First 1).id
    }
    $null = Control @('wait-ssh-connected','--pane',"$sibling",'--timeout','15')
    $null = Control @('focus-pane','--pane',"$first")
    Wait-Focus $first
    Click-Health 'Processes'
    $null = Wait-Until 'the original process sample' { Find-Element '28 of 28 processes' }
    (Wait-CheckBox 'Process tree' Off).Toggle()
    Select-NativeComboItem 'Process order' 'PID' -Close
    (Find-Element 'Filter processes').GetCurrentPattern($value).SetValue('worker ppid:42')
    Wait-FilteredProcesses
    Click-Health 'Systemd services'
    $null = Wait-Until 'the original unfiltered inventory' { Find-Element '4 of 4 services' }
    Select-NativeComboItem 'Service status' 'Running' -Close
    Select-NativeComboItem 'Service order' 'Recent starts' -Close
    (Find-Element 'Filter systemd services').GetCurrentPattern($value).SetValue('worker')
    Wait-FilteredServices 4
    Click-Health 'Back to Health'
    $null = Wait-Until 'return to the overview' { Find-Element '6.0 MiB available of 8.0 MiB' }
    Click-Health 'Docker containers'
    $null = Wait-Until 'the service filter does not apply to Docker' { Find-Element '5 of 5 containers' }
    (Find-Element 'Filter Docker containers').GetCurrentPattern($value).SetValue('nginx restarting')
    $null = Wait-Until 'only the restarting web container matches' {
        (Find-Element '1 of 5 containers') -and (Find-Element 'Logs for web' $button)
    }
    # The query should survive the switch, but the displayed container must come from a new read.
    $containers = Join-Path $fixture 'docker-list'
    [IO.File]::WriteAllText($containers, [IO.File]::ReadAllText($containers).Replace('"web"', '"web-next"'))
    $null = Control @('focus-pane','--pane',"$sibling")
    Wait-Focus $sibling
    $null = Wait-Until 'the sibling applies the Docker filter to the renamed container' {
        $field = Find-Element 'Filter Docker containers'
        $field -and $field.GetCurrentPattern($value).Current.Value -ceq 'nginx restarting' -and
            (Find-Element '1 of 5 containers') -and (Find-Element 'Logs for web-next' $button)
    }
    Click-Health 'Back to Health'
    $null = Wait-Until 'return from Docker to the shared overview' { Find-Element '6.0 MiB available of 8.0 MiB' }
    foreach ($pane in $first,$sibling) {
        $null = Control @('focus-pane','--pane',"$pane")
        Wait-Focus $pane
        if ((Get-RamPeaks $pane) -notcontains 75) { throw "Lost the original RAM peak on pane $pane" }
    }
    # Give the independent-login checks their own recent peak. On busy
    # runners the first reading can age out of the two-minute window.
    Write-Sample '107.00' 2048
    Click-Health 'Refresh SSH Health'
    $null = Wait-Until 'a new 75 percent peak on the original login' { Find-Element '2.0 MiB available of 8.0 MiB' }
    Write-Sample '108.00' 6144
    Click-Health 'Processes'
    Wait-FilteredProcesses
    Click-Health 'Systemd services'
    Wait-FilteredServices 4
    # The unrelated fifth service proves the pane fetched a fresh inventory.
    # Running excludes the failed worker, and the query excludes this daemon.
    $output = Join-Path $fixture 'services-output'
    $fresh = [IO.File]::ReadAllText($output).Replace("`nstarts`n", "`nother.service loaded active running Other daemon`nstarts`n")
    [IO.File]::WriteAllText($output, $fresh)
    $null = Control @('focus-pane','--pane',"$first")
    Wait-Focus $first
    Wait-FilteredServices 5
    $separate = (Control @('open','--profile','palette-ssh','--activate')).pane
    $null = Control @('wait-ssh-connected','--pane',"$separate",'--timeout','15')
    Wait-Focus $separate
    $null = Wait-Until 'a separate connection to the same endpoint starts with default service controls' {
        if (!(Find-Element '5 of 5 services')) { return }
        $field = Find-Element 'Filter systemd services'
        $field -and $field.GetCurrentPattern($value).Current.Value -ceq '' -and
            (Get-HealthChoice 'Service status') -ceq 'All states' -and
            (Get-HealthChoice 'Service order') -ceq 'Failures first'
    }
    Click-Health 'Back to Health'
    $null = Wait-Until 'a new reading' { Find-Element '6.0 MiB available of 8.0 MiB' }
    $null = Wait-Until 'the independent SSH connection has its own samples' {
        $peaks = Get-RamPeaks $separate
        $peaks -contains 25 -and $peaks -notcontains 75
    }
    Click-Health 'Docker containers'
    $null = Wait-Until 'the independent connection starts with no Docker filter' {
        $field = Find-Element 'Filter Docker containers'
        $field -and $field.GetCurrentPattern($value).Current.Value -ceq '' -and
            (Find-Element '5 of 5 containers') -and (Find-Element 'Logs for web-next' $button)
    }
    Click-Health 'Processes'
    $null = Wait-CheckBox 'Process tree' Off
    $null = Wait-Until 'a separate SSH connection starts with default process controls' {
        $field = Find-Element 'Filter processes'
        $field -and $field.GetCurrentPattern($value).Current.Value -ceq '' -and
            (Get-HealthChoice 'Process order') -ceq 'CPU usage' -and
            (Find-Element '28 of 28 processes')
    }
    # Give the second login its own peak, then return by a sibling of the
    # original pane. The two logins use identical profiles and addresses.
    Click-Health 'Back to Health'
    Write-Sample '110.00' 4096
    Click-Health 'Refresh SSH Health'
    $null = Wait-Until 'only the independent connection sampled 50 percent' {
        Find-Element '4.0 MiB available of 8.0 MiB'
    }
    Write-Sample '115.00' 6144
    $null = Control @('focus-pane','--pane',"$sibling")
    Wait-Focus $sibling
    $null = Wait-Until 'the first connection has its own reading again' {
        Find-Element '6.0 MiB available of 8.0 MiB'
    }
    $peaks = Get-RamPeaks $sibling
    if ($peaks -notcontains 75 -or $peaks -contains 50) { throw "Wrong first history: $peaks" }
    Click-Health 'Processes'
    Wait-FilteredProcesses
    Click-Health 'Systemd services'
    Wait-FilteredServices 5
    Click-Health 'Docker containers'
    $null = Wait-Until 'the first login also kept its Docker filter' {
        $field = Find-Element 'Filter Docker containers'
        $field -and $field.GetCurrentPattern($value).Current.Value -ceq 'nginx restarting' -and
            (Find-Element '1 of 5 containers')
    }
    Click-Health 'Back to Health'
    $null = Wait-Until 'the final Docker list has closed' { Find-Element '6.0 MiB available of 8.0 MiB' }
    $local = (Control @('open','--profile','Palette PowerShell','--activate')).pane
    Wait-Focus $local
    $null = Wait-Until 'no previous host reading is shown beside PowerShell' {
        (Find-Element 'Select a connected Linux SSH pane') -and
            !(Find-Element '6.0 MiB available of 8.0 MiB') -and
            !(Find-Element '4.0 MiB available of 8.0 MiB')
    }
    # Wait more than a polling interval with both logins hidden.
    # A channel opened before switching can still report its close.
    $before = Get-HealthProbeCount
    Start-Sleep -Seconds 6
    if ((Get-HealthProbeCount) -ne $before) { throw 'A hidden connection kept polling' }
    foreach ($pane in $separate,$first) {
        $null = Control @('focus-pane','--pane',"$pane")
        Wait-Focus $pane
        $null = Wait-Until 'current reading after returning to SSH' { Find-Element '6.0 MiB available of 8.0 MiB' }
        $peaks = Get-RamPeaks $pane
        if ($pane -eq $separate) {
            if ($peaks -notcontains 50 -or $peaks -contains 75) { throw "Wrong second history: $peaks" }
        } elseif ($peaks -notcontains 75 -or $peaks -contains 50) { throw "Lost first history: $peaks" }
    }
} finally {
    Close-FixtureApp $app
}
