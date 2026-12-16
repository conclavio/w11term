[CmdletBinding()]
param([Parameter(Mandatory)][string]$Gui, [Parameter(Mandatory)][string]$Cli,
      [Parameter(Mandatory)][string]$State)
. (Join-Path $PSScriptRoot 'support/mixed-tab-layout.ps1')
Add-Type -Path (Join-Path $PSScriptRoot 'support/save-dialog.cs')
$env:W11TERM_EXPORT_SMOKE_DIR = $State

$before = Join-Path $State 'before.json'
$after = Join-Path $State 'after.json'
$dot = ' ' + [char]0xb7 + ' '
$editor = [System.Windows.Automation.ControlType]::Edit
$readLimit = 'Max read wait increase (ms)'
$writeLimit = 'Max write wait increase (ms)'
$queueLimit = 'Max average queue increase'
$save = 'Save disk timing budget report' + [char]0x2026

function Set-Field([string]$Name, [string]$Value) {
    $field = Wait-Until "'$Name' is available" { Find-Element $Name $editor }
    $field.GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern).SetValue($Value)
}

function Open-Disk([string]$Filter) {
    Select-NativeComboItem 'History resource group' 'Disk I/O' -Close
    Set-Field 'Filter history measurements' $Filter
    Set-NativeExpansion 'Disk timing budgets' $true
}

$app = Start-Process -FilePath $Gui -ArgumentList @('--profiles',('"' + $profiles + '"'),
    '--demo','--cols','100') -WindowStyle Hidden -PassThru -RedirectStandardError (Join-Path $State 'gui.log')
try {
    $window = Wait-InputWindow
    $null = Wait-Until 'control pipe' { Test-Path -LiteralPath (Get-ControlManifestPath $app.Id) }
    $windowId = ((Control @('list-windows')).windows | Select-Object -First 1).window_id
    $opened = Control @('open-diagnostic','--window',"$windowId",'--kind','health-history',
        '--file',$before,'--compare-with',$after)
    if (!$opened.comparison) { throw 'Control did not open the Health comparison' }

    Select-NativeComboItem 'History resource group' 'Memory' -Close
    Set-NativeExpansion 'Memory activity budgets' $true
    $swapIn = 'Max swap-in increase (pages/s)'
    $faults = 'Max major fault increase (faults/s)'
    $memorySave = 'Save memory activity budget report' + [char]0x2026
    Set-Field $swapIn '0.701'
    Set-Field $faults '0'
    $null = Wait-Until 'memory peaks pass at the exact rate limits' {
        (Find-Element 'Budgets passed') -and (Find-Element "Swap in${dot}Passed") -and
            (Find-Element "Major page faults${dot}Passed") -and
            (Find-Element "Increase 0.701 pages/s${dot}Limit 0.701 pages/s")
    }
    Set-Field $swapIn '0.700'
    $null = Wait-Until 'memory budget detects an increase one thousandth over the limit' {
        (Find-Element 'Budget exceeded') -and (Find-Element "Swap in${dot}Exceeded")
    }
    Invoke-Button (Wait-Until 'swap memory history order' { Find-Element 'Swap Before and After histories' $button })
    $null = Wait-Until 'swapping keeps memory inputs and recalculates the result' {
        (Find-Element 'Budgets passed') -and
            (Find-Element "Before 1.101 pages/s (2 measured)${dot}After 0.400 pages/s (2 measured)") -and
            (Find-Element "Increase 0.000 pages/s${dot}Limit 0.700 pages/s")
    }
    $memoryReport = Join-Path $State 'gui-memory-budget.json'
    $memoryCliReport = Join-Path $State 'cli-memory-budget.json'
    Invoke-Button (Wait-Until 'save the memory activity budget' { Find-Element $memorySave $button })
    $dialog = Wait-OwnedDialog 'Save memory activity budget report'
    $null = Wait-Until 'enter the memory activity report path' {
        [FixtureDialog]::SetCommonDialogFilename($dialog, $memoryReport) -or
            [FixtureDialog]::SetTimestampedFilename($dialog, $memoryReport, 'ssh-memory-activity-budget.json')
    }
    $null = Wait-Until 'confirm the memory activity report path' { [FixtureDialog]::ClickButton($dialog, 1) }
    $null = Wait-Until 'the memory budget report was written' { [IO.File]::Exists($memoryReport) }
    $memoryArgs = @('check-ssh-health-history', $after, $before, '--max-swap-in-increase-pages-per-second', '0.700',
        '--max-major-fault-increase-per-second', '0', '--output-file', $memoryCliReport)
    $null = & $Cli @memoryArgs
    if ($LASTEXITCODE -ne 0 -or
        [Convert]::ToBase64String([IO.File]::ReadAllBytes($memoryReport)) -cne
        [Convert]::ToBase64String([IO.File]::ReadAllBytes($memoryCliReport))) {
        throw 'The memory activity budget exports differ between the GUI and CLI'
    }
    Invoke-Button (Wait-Until 'restore the original history order' { Find-Element 'Swap Before and After histories' $button })
    Open-Disk "nvme0n1${dot}Read wait"
    $null = Wait-Until 'empty budget on the requested disk' {
        (Find-Element 'Device 259:0') -and (Find-Element 'Enter at least one disk timing limit.')
    }

    Set-Field $readLimit '7.6661'
    $null = Wait-Until 'invalid precision blocks export' {
        (Find-Element "$readLimit${dot}Use a nonnegative number with up to three decimal places.") -and
            !(Find-Element $save $button)
    }
    Set-Field $readLimit '7.667'
    Set-Field $writeLimit '0'
    Set-Field $queueLimit '0'
    $null = Wait-Until 'read, write and queue pass at the exact limits' {
        (Find-Element 'Budgets passed') -and (Find-Element "Read wait${dot}Passed") -and
            (Find-Element "Write wait${dot}Passed") -and (Find-Element "Avg queue${dot}Passed")
    }
    Set-Field $readLimit '7.666'
    $null = Wait-Until 'a one-microsecond increase exceeds the limit' {
        (Find-Element 'Budget exceeded') -and (Find-Element "Increase 7.667 ms${dot}Limit 7.666 ms")
    }
    Invoke-Button (Wait-Until 'swap history order' { Find-Element 'Swap Before and After histories' $button })
    $null = Wait-Until 'swap preserves the limits and evaluates the displayed order' {
        (Find-Element 'Budgets passed') -and
            (Find-Element "Before 16.000 ms (2 measured)${dot}After 8.333 ms (2 measured)") -and
            (Find-Element "Increase 0.000 ms${dot}Limit 7.666 ms")
    }

    $guiReport = Join-Path $State 'gui-budget.json'
    $cliReport = Join-Path $State 'cli-budget.json'
    Invoke-Button (Wait-Until 'save the disk budget' { Find-Element $save $button })
    $dialog = Wait-OwnedDialog 'Save disk timing budget report'
    $null = Wait-Until 'enter the disk budget report path' {
        [FixtureDialog]::SetCommonDialogFilename($dialog, $guiReport) -or
            [FixtureDialog]::SetTimestampedFilename($dialog, $guiReport, 'ssh-disk-timing-budget.json')
    }
    $null = Wait-Until 'confirm the budget report path' { [FixtureDialog]::ClickButton($dialog, 1) }
    $null = Wait-Until 'the report was written and the result stayed open' {
        [IO.File]::Exists($guiReport) -and (Find-Element 'Budgets passed')
    }
    $checkArgs = @('check-ssh-health-history', $after, $before, '--disk', '259:0',
        '--max-disk-read-wait-increase-ms', '7.666', '--max-disk-write-wait-increase-ms', '0',
        '--max-disk-queue-increase', '0', '--output-file', $cliReport)
    $null = & $Cli @checkArgs
    if ($LASTEXITCODE -ne 0 -or
        [Convert]::ToBase64String([IO.File]::ReadAllBytes($guiReport)) -cne
        [Convert]::ToBase64String([IO.File]::ReadAllBytes($cliReport))) {
        throw 'The swapped GUI report differs from the CLI report'
    }

    Open-Disk "sdb${dot}Read wait"
    $null = Wait-Until 'switching disks clears the previous limits' {
        (Find-Element 'Device 8:16') -and (Find-Element 'Enter at least one disk timing limit.')
    }
    Set-Field $readLimit '0'
    $null = Wait-Until 'a replacement disk is inconclusive with an explanation' {
        (Find-Element 'Budget check inconclusive') -and
            (Find-Element 'The device identity changed between captures.') -and (Find-Element $save $button)
    }

    $archive = Join-Path $State 'pair.json'
    $null = & $Cli compare-ssh-health-history $before $after --archive --output-file $archive
    if ($LASTEXITCODE -ne 0) { throw 'The CLI could not create the fixture archive' }
    $null = Control @('open-diagnostic','--window',"$windowId",'--kind','health-history-comparison','--file',$archive)
    Open-Disk "nvme0n1${dot}Read wait"
    $null = Wait-Until 'the archive opens with a new disk budget draft' {
        (Find-Element 'Device 259:0') -and (Find-Element 'Enter at least one disk timing limit.')
    }
    Set-Field $readLimit '7.667'
    $null = Wait-Until 'the archive budget has the original capture order' {
        (Find-Element 'Budgets passed') -and
            (Find-Element "Before 8.333 ms (2 measured)${dot}After 16.000 ms (2 measured)")
    }

    $rebooted = Join-Path $State 'rebooted.json'
    $null = Control @('open-diagnostic','--window',"$windowId",'--kind','health-history',
        '--file',$before,'--compare-with',$rebooted)
    Select-NativeComboItem 'History resource group' 'Disk I/O' -Close
    Set-Field 'Filter history measurements' "nvme0n1${dot}Read wait"
    $listItem = [System.Windows.Automation.ControlType]::ListItem
    $row = "nvme0n1${dot}Read wait${dot}Device 259:0${dot}Seq 7"
    $picked = Wait-Until 'different Linux boots keep separate rows with the same device identity' {
        if ((Find-Element "Different Linux boots${dot}Core, interface, and disk readings are shown separately.") -and
            (Find-Element "$row${dot}Before boot" $listItem)) {
            Find-Element "$row${dot}After boot" $listItem
        }
    }
    $picked.GetCurrentPattern([System.Windows.Automation.SelectionItemPattern]::Pattern).Select()
    $null = Wait-Until 'the selected after-boot row has no before chart or delta' {
        (Find-Element 'Before peak unavailable') -and
            (Find-Element "After history${dot}Peak 16.000 ms") -and
            (Find-Element "Before Unavailable${dot}After 16.000 ms")
    }
    Invoke-Button (Wait-Until 'swap boot order' { Find-Element 'Swap Before and After histories' $button })
    $null = Wait-Until 'swapping relabels the selected boot and leaves it one-sided' {
        (Find-Element "$row${dot}Before boot" $listItem) -and
            (Find-Element "Before history${dot}Peak 16.000 ms") -and
            (Find-Element 'After peak unavailable')
    }
} catch {
    throw "$($_.Exception.Message)$([char]10)$($_.ScriptStackTrace)"
} finally {
    Close-FixtureApp $app
}
