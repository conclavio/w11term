[CmdletBinding()]
param([Parameter(Mandatory)][string]$Gui, [Parameter(Mandatory)][string]$Cli,
      [Parameter(Mandatory)][string]$State)
. (Join-Path $PSScriptRoot 'support/mixed-tab-layout.ps1')

$config = [IO.File]::ReadAllText($profiles) | ConvertFrom-Json
$beforeEndpoint = 'test@127.0.0.1:' + $config.profiles.'baseline-ssh'.port
$afterEndpoint = 'test@127.0.0.1:' + $config.profiles.'peer-ssh'.port
$peerRoot = [IO.File]::ReadAllText((Join-Path $State 'peer-fixture-root'))
$unit = 'worker@canonical.service'
$otherUnit = 'worker@peer.service'
$current = '0123456789abcdef0123456789abcdef'
$older = 'ffffffffffffffffffffffffffffffff'
$dot = ' ' + [char]0xb7 + ' '
$earlierTime = [DateTimeOffset]::FromUnixTimeSeconds(1767225900).ToLocalTime().ToString(
    'yyyy-MM-dd HH:mm:ss zzz', [Globalization.CultureInfo]::InvariantCulture)
$earlierChoice = "$earlierTime${dot}$older"
$ellipsis = [char]0x2026
$value = [System.Windows.Automation.ValuePattern]::Pattern
$beforeFrom = '2026-11-01 01:30:00 -07:00'
$beforeUntil = '2026-11-01 01:31:00 -07:00'
$afterFrom = '2026-11-01 01:30:00 -08:00'
$afterUntil = '2026-11-01 01:31:00 -08:00'
$matchWindows = "Match run windows$ellipsis"

function Click-Ready([string]$Name) {
    $scroll = @{ scroll = $null }
    Invoke-Button (Wait-Until "visible '$Name'" {
        $item = Find-Element $Name $button
        if (!$item -or !$item.Current.IsEnabled) { return }
        if ($item.Current.IsOffscreen) { Move-NativeControlIntoView $item $scroll } else { $item }
    })
}

function Get-Selection([string]$Name) {
    if ($field = Find-Element $Name ([System.Windows.Automation.ControlType]::ComboBox)) {
        $field.GetCurrentPattern([System.Windows.Automation.SelectionPattern]::Pattern).Current.GetSelection() |
            ForEach-Object { $_.Current.Name }
    }
}

function Can-Compare {
    $compare = Find-Element 'Compare run journals' $button
    $compare -and $compare.Current.IsEnabled
}

function Window-Label([string]$From, [string]$Until) {
    $culture = [Globalization.CultureInfo]::InvariantCulture
    $start = [DateTimeOffset]::Parse($From, $culture).ToLocalTime().ToString('yyyy-MM-dd HH:mm:ss zzz', $culture)
    $end = [DateTimeOffset]::Parse($Until, $culture).ToLocalTime().ToString('yyyy-MM-dd HH:mm:ss zzz', $culture)
    "From $start${dot}Before $end"
}

function Edit-Window([string]$Side, [string]$From, [string]$Until) {
    Click-Ready "$Side time window$ellipsis"
    $start = Wait-Until "$Side start field" { Find-Element "$Side window from" }
    $end = Wait-Until "$Side exclusive end field" { Find-Element "$Side window until" }
    $start.GetCurrentPattern($value).SetValue($From)
    $end.GetCurrentPattern($value).SetValue($Until)
}

$app = Start-Process -FilePath $Gui -ArgumentList @('--profiles',('"' + $profiles + '"'),'--profile','baseline-ssh') `
    -WindowStyle Hidden -PassThru -RedirectStandardError (Join-Path $State 'gui.log')
try {
    $window = Wait-InputWindow
    $null = Wait-Until 'control pipe' { Test-Path -LiteralPath (Get-ControlManifestPath $app.Id) }
    $baseline = (Control @('list')).sessions[0].id
    $null = Control @('wait-ssh-connected','--pane',"$baseline",'--timeout','15')

    Invoke-Button (Get-NativeMenuAction 'Tab menu' 'SSH Health')
    Click-Ready 'Systemd services'
    Click-Ready 'Inspect service worker@demo.service'
    Click-Ready 'Recent service runs'
    $null = Wait-Until 'a single run can be selected on both sides' {
        $match = Find-Element $matchWindows $button
        (Get-Selection 'Before service run') -like "*$current" -and
            (Get-Selection 'After service run') -like "*$current" -and !(Can-Compare) -and
            $match -and !$match.Current.IsEnabled
    }
    $beforeLabel = Window-Label $beforeFrom $beforeUntil
    $afterLabel = Window-Label $afterFrom $afterUntil
    Edit-Window 'Before' $beforeFrom $beforeUntil
    Click-Ready 'Apply Before window'
    $null = Wait-Until 'one ranged side and one recent side are comparable' {
        (Find-Element $beforeLabel) -and (Can-Compare)
    }
    Edit-Window 'After' $beforeFrom $beforeUntil
    Click-Ready 'Apply After window'
    $null = Wait-Until 'the same invocation and same window cannot be compared' {
        (Find-Element 'Use recent After entries' $button) -and !(Can-Compare)
    }
    Click-Ready 'Use recent After entries'
    Select-NativeComboItem 'Service run severity' 'Warnings and above' -Close
    Click-Ready 'Compare run journals'
    $null = Wait-Until 'the result shows one selected window and recent entries from the same run' {
        (Find-Element $beforeLabel) -and (Find-Element 'Recent entries') -and
            (Find-Element 'baseline phase complete')
    }
    Click-Ready 'Back to service runs'
    $null = Wait-Until 'Back restores only the Before window' {
        (Find-Element 'Use recent Before entries' $button) -and !(Find-Element 'Use recent After entries' $button)
    }

    $peer = (Control @('open','--profile','peer-ssh')).pane
    $generation = (Control @('wait-ssh-connected','--pane',"$peer",'--timeout','15')).connection_generation
    $label = "$afterEndpoint${dot}Pane $peer"
    Select-NativeComboItem 'After SSH pane' $label -Close
    $null = Wait-Until 'the matching peer service loads by default' {
        (Get-Selection 'After SSH pane') -ceq $label -and
            (Get-Selection 'After service run') -like "*$current" -and (Can-Compare)
    }

    $draft = Wait-Until 'After service unit field' { Find-Element 'After service unit' }
    $draft.GetCurrentPattern($value).SetValue('unresolved')
    $null = Wait-Until 'changing the unit invalidates the previously read runs' { !(Can-Compare) }
    Click-Ready 'Find peer services'
    $null = Wait-Until 'the peer inventory excludes the uninstantiated template' {
        (Find-Element '22 of 22 peer services') -and (Find-Element '1 / 2') -and
            !(Find-Element "Use peer service $otherUnit" $button)
    }
    Click-Ready 'Next peer services'
    $null = Wait-Until 'the second page contains the peer service' {
        (Find-Element '2 / 2') -and (Find-Element "Use peer service $otherUnit" $button)
    }
    $filter = Wait-Until 'peer inventory search field' { Find-Element 'Filter peer services' }
    $filter.GetCurrentPattern($value).SetValue('GATEWAY deploy')
    $null = Wait-Until 'the description finds the exact peer unit regardless of case or word order' {
        (Find-Element '1 of 22 peer services') -and (Find-Element "Use peer service $otherUnit" $button) -and
            !(Find-Element 'Use peer service backend-20.service' $button)
    }
    [IO.File]::WriteAllText((Join-Path $peerRoot 'invocation-journal-unit'), $otherUnit)
    Click-Ready "Use peer service $otherUnit"
    $null = Wait-Until 'choosing the unit closes the list and loads its runs' {
        $unitField = Find-Element 'After service unit'
        $unitField -and $unitField.GetCurrentPattern($value).Current.Value -ceq $otherUnit -and
            !(Find-Element 'Filter peer services') -and (Can-Compare)
    }
    Select-NativeComboItem 'After service run' $earlierChoice -Close
    $null = Wait-Until 'the older peer run is selected for the preset' {
        (Get-Selection 'After service run') -ceq $earlierChoice
    }
    Click-Ready $matchWindows
    Invoke-Button (Wait-Until 'first-minute preset' {
        Find-Element 'First minute' ([System.Windows.Automation.ControlType]::MenuItem) -Visible
    })
    $presetBeforeLabel = Window-Label '2026-07-01T00:05:00Z' '2026-07-01T00:06:00Z'
    $presetAfterLabel = Window-Label '2026-01-01T00:04:35Z' '2026-01-01T00:05:35Z'
    $null = Wait-Until 'the preset anchors each window to its own first listed entry' {
        (Find-Element $presetBeforeLabel) -and (Find-Element $presetAfterLabel) -and (Can-Compare)
    }
    Click-Ready 'Compare run journals'
    $null = Wait-Until 'the preset result displays the peer change and both ranges' {
        (Find-Element $presetBeforeLabel) -and (Find-Element $presetAfterLabel) -and
            (Find-Element 'peer first minute failed')
    }
    Select-NativeComboItem 'Log change category' 'Missing messages' -Close
    $null = Wait-Until 'the preset result includes the baseline entry' {
        Find-Element 'baseline first minute complete'
    }
    Select-NativeComboItem 'Log change category' 'First-entry timing changes' -Close
    $null = Wait-Until 'an unchanged message count can still have a timing shift' {
        (Find-Element 'dependencies ready') -and
            (Find-Element "Since window start${dot}Before 1.000 s${dot}After 7.000 s${dot}Shift +6.000 s")
    }
    Set-NativeExpansion 'dependencies ready' $true
    Invoke-Button (Wait-Until 'timing rows retain both original entry links' {
        $entry = Find-Element 'Open Before log entry' $button
        if ($entry -and $entry.Current.IsEnabled -and (Find-Element 'Open After log entry' $button)) { $entry }
    })
    $null = Wait-Until 'the original entry offers a return to its comparison' {
        Find-Element 'Return to SSH log comparison' $button
    }
    Click-Ready 'Go back in active view'
    $null = Wait-Until 'toolbar Back restores the timing comparison and expanded row' {
        (Find-Element 'Back to service runs' $button) -and
            (Find-Element 'Open Before log entry' $button) -and
            (Find-Element "Since window start${dot}Before 1.000 s${dot}After 7.000 s${dot}Shift +6.000 s")
    }
    Click-Ready 'Go back in active view'
    $null = Wait-Until 'toolbar Back restores both preset windows and the peer run' {
        (Can-Compare) -and (Find-Element $presetBeforeLabel) -and (Find-Element $presetAfterLabel) -and
            (Get-Selection 'After service run') -ceq $earlierChoice
    }
    Edit-Window 'Before' $beforeFrom $beforeUntil
    Click-Ready 'Apply Before window'
    Edit-Window 'After' $afterUntil $afterFrom
    Click-Ready 'Apply After window'
    $null = Wait-Until 'a reversed window reports a validation error in the editor' {
        (Find-Element 'From must be earlier than Before') -and !(Can-Compare)
    }
    Click-Ready 'Cancel After window'
    Edit-Window 'After' $afterFrom $afterUntil
    Click-Ready 'Apply After window'
    Click-Ready 'Compare run journals'
    $null = Wait-Until 'both endpoint headers and selected runs are visible in the comparison' {
        (Find-Element "SSH $beforeEndpoint") -and (Find-Element "SSH $afterEndpoint") -and
            (Find-Element "Systemd journal for $unit${dot}Invocation $current") -and
            (Find-Element "Systemd journal for $otherUnit${dot}Invocation $older") -and
        (Find-Element $beforeLabel) -and (Find-Element $afterLabel) -and (Find-Element 'peer window failed')
    }
    Click-Ready 'Back to service runs'
    $null = Wait-Until 'Back restores the chosen peer, run, and severity' {
        (Get-Selection 'Before service run') -like "*$current" -and
            (Get-Selection 'After SSH pane') -ceq $label -and
            (Get-Selection 'After service run') -ceq $earlierChoice -and
            (Get-Selection 'Service run severity') -ceq 'Warnings and above' -and
            (Find-Element $beforeLabel) -and (Find-Element $afterLabel)
    }

    Click-Ready 'Find peer services'
    $null = Wait-Until 'the catalog is open before the peer reconnects' { Find-Element '22 of 22 peer services' }
    $null = Control @('disconnect-ssh-shell','--pane',"$peer",'--connection-generation',"$generation")
    $token = Wait-Until 'peer shell exits' { (Control @('events','--pane',"$peer")).restart_token }
    $null = Control @('restart','--pane',"$peer",'--exit-token',"$token")
    $null = Control @('wait-ssh-connected','--pane',"$peer",'--after-generation',"$generation",'--timeout','15')
    $null = Wait-Until 'comparison stays disabled until the new peer generation is loaded' {
        $match = Find-Element $matchWindows $button
        !(Can-Compare) -and (Find-Element 'The After pane disconnected or reconnected. Load its service runs again.') -and
            !(Find-Element 'Filter peer services') -and $match -and !$match.Current.IsEnabled
    }
    Click-Ready 'Find peer services'
    $null = Wait-Until 'finding services reloads the catalog on the replacement connection' {
        (Find-Element '22 of 22 peer services') -and (Find-Element 'Filter peer services') -and !(Can-Compare)
    }
    Click-Ready 'Close peer service list'
    Click-Ready 'Load peer service runs'
    $null = Wait-Until 'reloading the peer enables comparison with the same baseline' {
        (Can-Compare) -and (Get-Selection 'After service run') -like "*$current" -and
            (Get-Selection 'Before service run') -like "*$current" -and
            (Find-Element $beforeLabel) -and !(Find-Element 'Use recent After entries' $button)
    }
    if (((Control @('list')).sessions | Where-Object active).id -ne $baseline) {
        throw 'The peer picker activated the After tab'
    }
} catch {
    $labels = (Get-NativeTextLabels) -join ' | '
    throw "$($_.Exception.Message)`n$($_.ScriptStackTrace)`nLabels: $labels"
} finally {
    Close-FixtureApp $app
}
