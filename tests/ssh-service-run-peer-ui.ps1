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

$app = Start-Process -FilePath $Gui -ArgumentList @('--profiles',('"' + $profiles + '"'),'--profile','baseline-ssh') `
    -WindowStyle Hidden -PassThru -RedirectStandardError (Join-Path $State 'gui.log')
try {
    $window = Wait-InputWindow
    $null = Wait-Until 'control pipe' { Test-Path -LiteralPath (Get-ControlManifestPath $app.Id) }
    $baseline = (Control @('list')).sessions[0].id
    $null = Control @('wait-ssh-connected','--pane',"$baseline",'--timeout','15')
    $peer = (Control @('open','--profile','peer-ssh')).pane
    $generation = (Control @('wait-ssh-connected','--pane',"$peer",'--timeout','15')).connection_generation
    $label = "$afterEndpoint${dot}Pane $peer"

    Invoke-Button (Get-NativeMenuAction 'Tab menu' 'SSH Health')
    Click-Ready 'Systemd services'
    Click-Ready 'Inspect service worker@demo.service'
    Click-Ready 'Recent service runs'
    $null = Wait-Until 'the only Before run is selected and the After pane can be chosen' {
        (Get-Selection 'Before service run') -like "*$current" -and
            (Get-Selection 'After SSH pane') -ceq 'This pane' -and !(Can-Compare)
    }
    Select-NativeComboItem 'After SSH pane' $label -Close
    $null = Wait-Until 'the matching peer service loads by default' {
        (Get-Selection 'After SSH pane') -ceq $label -and
            (Get-Selection 'After service run') -like "*$current" -and (Can-Compare)
    }

    $draft = Wait-Until 'After service unit field' { Find-Element 'After service unit' }
    $value = [System.Windows.Automation.ValuePattern]::Pattern
    $draft.GetCurrentPattern($value).SetValue($otherUnit)
    $null = Wait-Until 'changing the unit invalidates the previously read runs' { !(Can-Compare) }
    [IO.File]::WriteAllText((Join-Path $peerRoot 'invocation-journal-unit'), $otherUnit)
    Click-Ready 'Load peer service runs'
    $null = Wait-Until 'the new unit has selectable After runs' { Can-Compare }
    Select-NativeComboItem 'After service run' $earlierChoice -Close
    Select-NativeComboItem 'Service run severity' 'Warnings and above' -Close
    Click-Ready 'Compare run journals'
    $null = Wait-Until 'both endpoint headers and selected runs are visible in the comparison' {
        (Find-Element "SSH $beforeEndpoint") -and (Find-Element "SSH $afterEndpoint") -and
            (Find-Element "Systemd journal for $unit${dot}Invocation $current") -and
            (Find-Element "Systemd journal for $otherUnit${dot}Invocation $older") -and
            (Find-Element 'peer phase failed')
    }
    Click-Ready 'Back to service runs'
    $null = Wait-Until 'Back restores the chosen peer, run, and severity' {
        (Get-Selection 'Before service run') -like "*$current" -and
            (Get-Selection 'After SSH pane') -ceq $label -and
            (Get-Selection 'After service run') -ceq $earlierChoice -and
            (Get-Selection 'Service run severity') -ceq 'Warnings and above'
    }

    $null = Control @('disconnect-ssh-shell','--pane',"$peer",'--connection-generation',"$generation")
    $token = Wait-Until 'peer shell exits' { (Control @('events','--pane',"$peer")).restart_token }
    $null = Control @('restart','--pane',"$peer",'--exit-token',"$token")
    $null = Control @('wait-ssh-connected','--pane',"$peer",'--after-generation',"$generation",'--timeout','15')
    $null = Wait-Until 'comparison stays disabled until the new peer generation is loaded' {
        !(Can-Compare) -and (Find-Element 'The After pane disconnected or reconnected. Load its service runs again.')
    }
    Click-Ready 'Load peer service runs'
    $null = Wait-Until 'reloading the peer enables comparison with the same baseline' {
        (Can-Compare) -and (Get-Selection 'After service run') -like "*$current" -and
            (Get-Selection 'Before service run') -like "*$current"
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
