param([Parameter(Mandatory)][string]$Gui, [Parameter(Mandatory)][string]$Cli,
      [Parameter(Mandatory)][string]$State)
. (Join-Path $PSScriptRoot 'support/mixed-tab-layout.ps1')
. (Join-Path $PSScriptRoot 'support/analysis.ps1')

$fixture = [IO.File]::ReadAllText((Join-Path $State 'fixture-root'))
$edit = [System.Windows.Automation.ControlType]::Edit
$value = [System.Windows.Automation.ValuePattern]::Pattern
$review = 'Review disk checks in SSH scratchpad'
$app = Start-Process -FilePath $Gui -ArgumentList @('--profiles',('"' + $profiles + '"'),'--profile','palette-ssh') -WindowStyle Hidden -PassThru -RedirectStandardError (Join-Path $State 'gui.log')
try {
    $window = Wait-InputWindow
    $null = Wait-Until 'control pipe' { Test-Path -LiteralPath (Get-ControlManifestPath $app.Id) }
    $pane = (Control @('list')).sessions[0].id
    $null = Control @('wait-ssh-connected','--pane',"$pane",'--timeout','15')
    Invoke-NativeMenuAction 'Tab menu' 'SSH Health'
    Set-NativeExpansion 'Network' $true
    Click 'Show history for eth0.25'
    Set-NativeExpansion 'Disk I/O' $true
    Click 'Show history for sdb'
    $null = Wait-Until 'no shortcut for a device without a Linux disk sequence' {
        (Find-Element 'Hide history for sdb' $button) -and !(Find-Element $review $button)
    }
    Click 'Show history for nvme0n1p1'
    Click 'Review interface checks in SSH scratchpad'
    Set-Field 'Scratchpad command' 'ip link show dev {{interface}}'
    Click 'Fill check placeholders'
    Click 'Use inspected interface'
    Click 'Apply to checks'
    $null = Wait-Until 'the interface still fills a network check with both histories open' {
        (Read-AnalysisField 'Scratchpad command') -ceq "ip link show dev 'eth0.25'"
    }
    Click 'Cancel'
    $null = Wait-Until 'the network draft is gone' { !(Find-Element 'Scratchpad command' $edit) }
    Click 'Go back in active view'
    Wait-Focus $pane
    Click $review
    $null = Wait-Until 'both disk checks are bound to the inspected partition' {
        $queue = Read-AnalysisField 'Scratchpad command'
        $stats = Read-AnalysisField 'Scratchpad command 2'
        $queue.Contains('# Block device nvme0n1p1 (259:1) sequence 15 - Queue settings') -and
            $queue.Contains('path=/sys/dev/block/259:1') -and
            $stats.Contains('# Block device nvme0n1p1 (259:1) sequence 15 - I/O counters') -and
            $stats.Contains('sleep 1') -and (Find-Element 'Run 2 together' $button)
    }
    Set-Field 'Scratchpad command' 'iostat -d {{device}}'
    Click 'Fill check placeholders'
    Click 'Use inspected block device'
    Click 'Apply to checks'
    $null = Wait-Until 'the disk template uses the selected kernel name' {
        (Read-AnalysisField 'Scratchpad command') -ceq "iostat -d 'nvme0n1p1'" -and
            (Read-AnalysisField 'Scratchpad command 2').Contains('sleep 1')
    }
    Click 'Cancel'
    $null = Wait-Until 'the disk draft is gone' { !(Find-Element 'Scratchpad command' $edit) }
    Click 'Go back in active view'
    Wait-Focus $pane
    Click $review
    $null = Wait-Until 'opening the review again restores the original settings check' {
        (Read-AnalysisField 'Scratchpad command').Contains('physical_block_size') -and
            (Find-Element 'Run 2 together' $button)
    }
    [IO.File]::WriteAllText((Join-Path $fixture 'approve-block-checks'), '')
    Click 'Run 2 together'
    Click 'Include scratchpad results'
    $null = Wait-Until 'disk counters and settings are available before provider setup' {
        $text = Read-AnalysisField 'Scratchpad results'
        $text.Contains('logical_block_size=512') -and $text.Contains('read_sectors=100') -and
            $text.Contains('read_sectors=110') -and !(Find-Element 'Send reviewed request' $button)
    }
    Click 'Remove scratchpad results'
    Click 'Go back in active view'
    Wait-Focus $pane
    $null = Wait-Until 'Back from the results keeps both histories expanded' {
        (Find-Element 'Hide history for nvme0n1p1' $button) -and (Find-Element 'Hide history for eth0.25' $button)
    }
} finally {
    Close-FixtureApp $app
}
