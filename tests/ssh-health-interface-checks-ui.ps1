param([Parameter(Mandatory)][string]$Gui, [Parameter(Mandatory)][string]$Cli,
      [Parameter(Mandatory)][string]$State)
. (Join-Path $PSScriptRoot 'support/mixed-tab-layout.ps1')
. (Join-Path $PSScriptRoot 'support/analysis.ps1')

$fixture = [IO.File]::ReadAllText((Join-Path $State 'fixture-root'))
$edit = [System.Windows.Automation.ControlType]::Edit
$value = [System.Windows.Automation.ValuePattern]::Pattern
$review = 'Review interface checks in SSH scratchpad'
$app = Start-Process -FilePath $Gui -ArgumentList @('--profiles',('"' + $profiles + '"'),'--profile','palette-ssh') -WindowStyle Hidden -PassThru -RedirectStandardError (Join-Path $State 'gui.log')
try {
    $window = Wait-InputWindow
    $null = Wait-Until 'control pipe' { Test-Path -LiteralPath (Get-ControlManifestPath $app.Id) }
    $pane = (Control @('list')).sessions[0].id
    $null = Control @('wait-ssh-connected','--pane',"$pane",'--timeout','15')
    Invoke-NativeMenuAction 'Tab menu' 'SSH Health'
    Set-NativeExpansion 'Network' $true
    Click 'Show history for any'
    $null = Wait-Until 'the aggregate capture target has no interface checks' {
        (Find-Element 'Hide history for any' $button) -and !(Find-Element $review $button)
    }
    Click 'Show history for eth0.25'
    Click $review
    $null = Wait-Until 'both checks are pinned to the selected interface' {
        $link = Read-AnalysisField 'Scratchpad command'
        $traffic = Read-AnalysisField 'Scratchpad command 2'
        $link.Contains('# Interface eth0.25 index 7 - Link settings') -and
            $link.Contains('path=/sys/class/net/eth0.25') -and
            $traffic.Contains('# Interface eth0.25 index 7 - Traffic and packet counters') -and
            $traffic.Contains('sleep 1') -and (Find-Element 'Run 2 together' $button)
    }
    Set-Field 'Scratchpad command' 'ip link show dev {{interface}}'
    Click 'Fill check placeholders'
    Click 'Use inspected interface'
    Click 'Apply to checks'
    $null = Wait-Until 'the selected interface fills just the template' {
        (Read-AnalysisField 'Scratchpad command') -ceq "ip link show dev 'eth0.25'" -and
            (Read-AnalysisField 'Scratchpad command 2').Contains('sleep 1')
    }
    Click 'Cancel'
    $null = Wait-Until 'the draft is gone' { !(Find-Element 'Scratchpad command' $edit) }
    Click 'Go back in active view'
    Wait-Focus $pane
    $null = Wait-Until 'the same interface history is expanded' {
        (Find-Element 'Hide history for eth0.25' $button) -and (Find-Element $review $button)
    }
    Click $review
    $null = Wait-Until 'a fresh review restores the original checks' {
        (Read-AnalysisField 'Scratchpad command').Contains('operstate carrier mtu') -and
            (Find-Element 'Run 2 together' $button)
    }
    [IO.File]::WriteAllText((Join-Path $fixture 'approve-interface-checks'), '')
    Click 'Run 2 together'
    Click 'Include scratchpad results'
    $null = Wait-Until 'both readings are available locally before provider setup' {
        $text = Read-AnalysisField 'Scratchpad results'
        $text.Contains('mtu=1450') -and $text.Contains('rx_dropped=11') -and $text.Contains('rx_dropped=13') -and
            !(Find-Element 'Send reviewed request' $button)
    }
    Click 'Remove scratchpad results'
    Click 'Include local summaries only'
    $null = Wait-Until 'a summary shows the link and traffic without the name, index, raw readings or scripts' {
        $text = Read-AnalysisField 'Scratchpad results'
        $text.Contains('Link up') -and $text.Contains('MTU 1450') -and $text.Contains('Speed 1000 Mbps') -and
            $text.Contains('Traffic over 1.00 s') -and $text.Contains('RX 4.0 KiB/s, packets 4, errors 0, drops 2') -and
            $text.Contains('TX 1.0 KiB/s, packets 1, errors 0, drops 0') -and
            $text -notmatch 'eth0|index 7|uptime|39212|12288|rx_dropped|/sys/|/bin/sh' -and
            !(Find-Element 'Send reviewed request' $button)
    }
    Click 'Remove scratchpad results'
    Click 'Go back in active view'
    Wait-Focus $pane
    $null = Wait-Until 'the link stays selected after collection' {
        Find-Element 'Hide history for eth0.25' $button
    }
} finally {
    Close-FixtureApp $app
}
