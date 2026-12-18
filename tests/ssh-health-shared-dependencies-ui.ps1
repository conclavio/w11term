param([Parameter(Mandatory)][string]$Gui, [Parameter(Mandatory)][string]$Cli,
      [Parameter(Mandatory)][string]$State)
. (Join-Path $PSScriptRoot 'support/mixed-tab-layout.ps1')
. (Join-Path $PSScriptRoot 'support/analysis.ps1')
. (Join-Path $PSScriptRoot 'support/directory-actions.ps1')
. (Join-Path $PSScriptRoot 'support/service-details.ps1')
$edit = [System.Windows.Automation.ControlType]::Edit
$value = [System.Windows.Automation.ValuePattern]::Pattern
$canonical = "Canonical unit $([char]0xb7) worker@canonical.service"

function Test-ServiceEvent([string]$Scope, [string]$Event, [string]$At, [string]$Marker, [string]$Offset) {
    $trigger = 'Logs around service events'
    $seek = @{ scroll = $null }
    $reveal = { Move-NativeControlIntoView (Find-Element $trigger $button) $seek -HalfPage }
    Invoke-Button (Get-NativeMenuAction $trigger "$Scope around last $Event" -Reveal $reveal -VisibleItem)
    $time = [DateTimeOffset]::Parse($At)
    $format = 'yyyy-MM-dd HH:mm:ss zzz'
    $culture = [Globalization.CultureInfo]::InvariantCulture
    $from = $time.AddSeconds(-150).ToLocalTime().ToString($format, $culture)
    $rangeEnd = $time.AddSeconds(150).ToLocalTime().ToString($format, $culture)
    $null = Wait-Until "$Scope matches the recorded $Event in the Windows time zone" {
        $log = Find-Element $Scope
        $log -and (Find-Element "From $from $([char]0xb7) Before $rangeEnd") -and
            (Find-Element 'Showing line 1') -and (Find-Element $Offset) -and
            (Find-Element 'Back to service details' $button) -and !(Find-Element 'Inspect service' $button) -and
            $log.GetCurrentPattern([System.Windows.Automation.TextPattern]::Pattern).DocumentRange.GetText(-1).Contains($Marker)
    }
    Click 'Go back in active view'
    $null = Wait-Until 'the original failed dependency returns' {
        (Find-Element 'Fixture cache service') -and (Find-Element $trigger $button) -and
            (Find-Element 'Back to dependencies' $button)
    }
}

function Wait-Dependency {
    $null = Wait-Until 'the original dependency filter and the related service' {
        $field = Find-Element 'Filter service dependencies' $edit
        $field -and $field.GetCurrentPattern($value).Current.Value -ceq 'requires' -and
            (Find-Element '1 of 2 related units') -and
            (Find-Element 'Inspect related service cache.service' $button)
    }
}

$app = Start-Process -FilePath $Gui -ArgumentList @('--profiles',('"' + $profiles + '"'),'--profile','palette-ssh') -WindowStyle Hidden -PassThru -RedirectStandardError (Join-Path $State 'gui.log')
try {
    $window = Wait-InputWindow
    $null = Wait-Until 'control pipe' { Test-Path -LiteralPath (Get-ControlManifestPath $app.Id) }
    $first = (Control @('list')).sessions[0].id
    $generation = (Control @('wait-ssh-connected','--pane',"$first",'--timeout','15')).connection_generation
    Run-Palette 'SSH Health'
    Click 'Systemd services'
    $null = Wait-Until 'both units loaded' { Find-Element '2 of 2 services' }
    Set-Field 'Filter systemd services' 'worker'
    Click 'Inspect service worker@demo.service'
    $null = Wait-Until 'the inspected alias resolves to the expected service' { Find-Element $canonical }
    Click 'Dependencies'
    $null = Wait-Until 'both dependencies loaded' { Find-Element '2 of 2 related units' }
    Set-Field 'Filter service dependencies' 'requires'
    Wait-Dependency

    $peer = (Control @('open-ssh-shell','--pane',"$first",'--connection-generation',"$generation",'--axis','columns','--activate')).pane
    $null = Control @('wait-ssh-connected','--pane',"$peer",'--timeout','15')
    Wait-Focus $peer
    Wait-Dependency
    Click 'Inspect related service cache.service'
    $null = Wait-Until 'the related service is visible' { Find-Element 'Fixture cache service' }
    $null = Control @('focus-pane','--pane',"$first")
    Wait-Focus $first
    $null = Wait-Until 'the related service stays selected' { Find-Element 'Fixture cache service' }
    $directory = 'Open configured working directory in Files'
    $null = Wait-Until 'a stopped service has a configured path and no live PID' {
        $config = Get-ServiceDetails 'configuration'
        $runtime = Get-ServiceDetails 'runtime'
        $dot = " $([char]0xb7) "
        $runtime -and $runtime.Contains("Main process exit code${dot}200") -and
            $runtime.Contains("Possible systemd startup failure${dot}200/CHDIR") -and
            $runtime.Contains("Check WorkingDirectory") -and
            $runtime.Contains("Service message${dot}Cache = offline\u{202e}") -and
            $runtime.Contains("Service-reported errno${dot}2") -and
        $config -and $config.Contains("Service user${dot}cache") -and
            $config.Contains("Unit files changed on disk") -and $config.Contains("systemctl daemon-reload") -and
            $config.Contains("Service group${dot}workers") -and $config.Contains("DynamicUser${dot}yes") -and
        (Find-Element '/opt/cache service') -and (Find-Element $directory $button) -and
            !(Find-Element 'Inspect main process' $button)
    }
    $null = Wait-Until 'effective ceilings, unit settings and peaks are distinct' {
        $usage = Get-ServiceDetails 'resources'
        $dot = " $([char]0xb7) "
        $usage -and $usage.Contains("Memory${dot}64.0 MiB / 128.0 MiB effective max${dot}50%") -and
            $usage.Contains("Memory unit max${dot}256.0 MiB") -and
            $usage.Contains("Memory high${dot}96.0 MiB unit setting") -and
            $usage.Contains("Peak memory${dot}100.0 MiB") -and
            $usage.Contains("Swap${dot}0 B / 0 B unit max") -and
            $usage.Contains("Tasks${dot}3 / 6 effective max${dot}50%") -and
            $usage.Contains("Tasks unit max${dot}10")
    }
    if (Find-Element 'Journal for this invocation' $button) { throw 'No invocation was reported' }
    Test-ServiceEvent 'Service journal' 'start' '2026-01-01T00:05:00Z' 'cache: started' 'At event time'
    Test-ServiceEvent 'Kernel journal' 'exit' '2026-07-01T00:05:00Z' 'kernel: memory pressure' '1 s before event'
    Test-ServiceEvent 'System journal' 'exit' '2026-07-01T00:05:00Z' 'systemd: stopped cache' '1 s after event'
    Click 'Recent service journal'
    $null = Wait-Until 'recent entries for the selected dependency without a recursive inspector' {
        $log = Find-Element 'Service journal'
        $log -and (Find-Element 'Back to service details' $button) -and
            !(Find-Element 'Inspect service' $button) -and
            $log.GetCurrentPattern([System.Windows.Automation.TextPattern]::Pattern).DocumentRange.GetText(-1).Contains('Earlier cache run')
    }
    Click 'Go back in active view'
    $null = Wait-Until 'Back restores the same failed dependency without another lookup' {
        (Find-Element 'Fixture cache service') -and (Find-Element $directory $button) -and
            (Find-Element 'Back to dependencies' $button)
    }
    Click $directory
    $null = Wait-Until 'list the configured directory without opening its files' {
        (Find-Element '/opt/cache service') -and (Find-Element 'cache.conf' $button) -and
            (Find-Element 'Close files' $button) -and !(Find-Element 'Close preview' $button)
    }
    Click 'Go back in active view'
    $null = Wait-Until 'Back reveals the same stopped service and origin' {
        (Find-Element 'Fixture cache service') -and (Find-Element $directory $button -Visible) -and
            !(Find-Element 'Close files' $button)
    }
    $source = Sessions | Where-Object id -eq $first
    Invoke-NativeMenuAction 'Open shell in configured working directory' 'New tab'
    $child = Wait-DirectoryChild $source 3 'tab'
    Wait-Text $child.id 'workspace-command-started'
    Wait-Focus $child.id
    $null = Wait-Until 'the new shell retains the stopped service' { Find-Element 'Fixture cache service' }
    $null = Control @('close-pane','--pane',"$($child.id)")
    Wait-Focus $first
    $fixture = [IO.File]::ReadAllText((Join-Path $State 'fixture-root'))
    $path = Join-Path $fixture 'related-service-details-output'
    $identity = "Id=cache.service`nLoadState=loaded`nDescription=Fixture cache service`nMainPID=0`n"
    [IO.File]::WriteAllText($path, $identity + "ActiveState=failed`nResult=start-limit-hit`n")
    Click 'Refresh service details'
    $null = Wait-Until 'the unit start limit explains the next check even without a main exit' {
        $runtime = Get-ServiceDetails 'runtime'
        $runtime -and $runtime.Contains('start-limit-hit') -and $runtime.Contains('earlier journal entries') -and
            $runtime.Contains('StartLimitBurst') -and !$runtime.Contains('200/CHDIR')
    }
    if (Find-Element 'Logs around service events' $button) { throw 'Stale service event after refresh' }
    if ((Get-ServiceDetails 'runtime') -match 'Service message|Service-reported errno' -or
        (Get-ServiceDetails 'configuration') -match 'daemon-reload') {
        throw 'Service messages or reload warning survived a refresh with no reported properties'
    }
    [IO.File]::WriteAllText($path, $identity + "ActiveState=inactive`nResult=success`n")
    Click 'Refresh service details'
    $null = Wait-Until 'a clean exit clears the previous hint' {
        $runtime = Get-ServiceDetails 'runtime'
        $runtime -and $runtime.Contains('success') -and !$runtime.Contains('StartLimitBurst')
    }
    Click 'Back to dependencies'
    Wait-Dependency
    Click 'Back to service details'
    $null = Wait-Until 'the parent unit is still selected' { Find-Element $canonical }
    Click 'Back to services'
    $null = Wait-Until 'back refreshes the list with the original search' { Find-Element '1 of 2 services' }
    Click 'Inspect service worker@demo.service'
    $null = Wait-Until 'the parent service is loaded again' { Find-Element $canonical }
    $other = (Control @('open','--profile','palette-ssh','--activate')).pane
    $null = Control @('wait-ssh-connected','--pane',"$other",'--timeout','15')
    Wait-Focus $other
    $null = Wait-Until 'a separate login starts in its own service list' {
        (Find-Element '2 of 2 services') -and !(Find-Element $canonical)
    }
} finally {
    Close-FixtureApp $app
}
