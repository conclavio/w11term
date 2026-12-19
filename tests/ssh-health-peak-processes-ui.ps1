param([Parameter(Mandatory)][string]$Gui, [Parameter(Mandatory)][string]$Cli,
      [Parameter(Mandatory)][string]$State)
. (Join-Path $PSScriptRoot 'support/mixed-tab-layout.ps1')
. (Join-Path $PSScriptRoot 'support/analysis.ps1')
$edit = [System.Windows.Automation.ControlType]::Edit
$value = [System.Windows.Automation.ValuePattern]::Pattern
$providerKey = 'sk-or-v1-w11term-fixture'
$env:W11TERM_OPENROUTER_FIXTURE_PORT = [IO.File]::ReadAllText((Join-Path $State 'port'))
$fixture = [IO.File]::ReadAllText((Join-Path $State 'fixture-root'))
$dot = ' ' + [char]0xb7 + ' '
function Write-Reading($time, $user, $idle, $free, $ticks, $name, $rss) {
    $health = "w11term-health-v1`nuptime`t$time`nload`t0.1`t0.2`t0.3`ncpu`tcpu`t$user`t0`t0`t$idle`nmemory`tMemTotal`t8192`nmemory`tMemAvailable`t$free`nmemory`tMemFree`t$free`nend`n"
    $processes = "process-units`t$time`t100`t4096`nprocess`t42`t7`t$ticks`t0`t$rss`t$name`nprocess-end`tcomplete`n"
    [IO.File]::WriteAllText((Join-Path $fixture 'health-process-sample'), $processes)
    [IO.File]::WriteAllText((Join-Path $fixture 'health-sample'), $health)
}
function Click-Peak([string]$name) {
    $scroll = @{}
    Invoke-Button (Wait-Until $name {
        $item = Find-Element $name $button
        if (!$item -or !$item.Current.IsEnabled) { return }
        if ($item.Current.IsOffscreen) { Move-NativeControlIntoView $item $scroll -HalfPage } else { $item }
    })
}
function Read-PeakDraft {
    $field = Find-Element 'OpenRouter request preview' ([System.Windows.Automation.ControlType]::Edit)
    if ($field) { $field.GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern).Current.Value }
}

Write-Reading '100.00' 100 400 6144 2 'starter' 256
$app = Start-Process -FilePath $Gui -ArgumentList @('--profiles',('"' + $profiles + '"'),'--profile','"palette-ssh"') -WindowStyle Hidden -PassThru -RedirectStandardError (Join-Path $State 'gui.log')
try {
    $window = Wait-InputWindow
    $remote = ((Control @('list')).sessions | Select-Object -First 1).id
    $null = Control @('wait-ssh-connected','--pane',"$remote",'--timeout','15')
    Run-Palette 'SSH Health'
    Set-NativeExpansion 'CPU' $true
    $null = Wait-Until 'a first process sample' { Find-Element ('Waiting for a second process sample' + [char]0x2026) }
    Write-Reading '101.00' 190 410 2048 162 'private-peak' 768
    Click-Peak 'Refresh SSH Health'
    $null = Wait-Until 'a 160 percent process in the live sample' {
        (Find-Element 'private-peak') -and (Find-Element '160.0%')
    }
    Write-Reading '102.00' 200 500 4096 172 'after-load' 512
    $history = Wait-Until 'the earlier peak and a separate current column' {
        $recent = (Control @('ssh-health-history','--pane',"$remote")).history
        if ($recent.buckets[-1].peaks.memory.ram_used_percent -eq 50) { $recent }
    } 20
    if (($history | ConvertTo-Json -Depth 12) -match 'private-peak|after-load') { throw 'Process names leaked into history JSON' }
    Click-Peak 'Inspect recent SSH Health history'
    Set-NativeExpansion 'Processes at interval peaks' $true
    $null = Wait-Until 'the latest column has only the post-spike sample' {
        (Find-Element 'after-load') -and !(Find-Element 'private-peak')
    }
    $search = 'Search recent process rankings'
    Set-Field $search '4'
    $null = Wait-Until 'PID search is exact' {
        Find-Element 'No matching process in the recorded rankings.'
    }
    Set-Field $search '42'
    $null = Wait-Until 'one process across both rankings and names' {
        (Find-Element "Open ranked process after-load${dot}PID 42" $button) -and
            !(Find-Element "Open ranked process private-peak${dot}PID 42" $button)
    }
    Set-Field $search 'PEAK priv'
    Click-Peak "Open ranked process private-peak${dot}PID 42"
    $null = Wait-Until 'a historical name opens its matching interval and process' {
        (Find-Element "CPU${dot}160.0%${dot}Peak 160.0%") -and (Find-Element 'private-peak') -and
            ((Find-Element $search $edit).GetCurrentPattern($value).Current.Value -eq '')
    }
    Click-Peak 'Next ranked interval'
    $null = Wait-Until 'current name and readings restored' {
        (Find-Element "CPU${dot}10.0%${dot}Peak 160.0%") -and (Find-Element 'after-load')
    }
    Click-Peak 'Close process history'
    Invoke-Button (Get-ScrollableMenuAction 'Jump to peak' "Total CPU${dot}90%" -VisibleItem)
    $null = Wait-Until 'the CPU peak selects its historical process table' {
        (Find-Element "CPU peak${dot}90%") -and (Find-Element "RAM peak${dot}75%") -and
            (Find-Element 'private-peak') -and (Find-Element '160.0%') -and
            (Find-Element '3.0 MiB') -and !(Find-Element 'after-load') -and
            !(Find-Element "Inspect CPU process private-peak${dot}PID 42" $button)
    }
    Click-Peak 'Use interval as baseline'
    $null = Wait-Until 'matching values on both sides of the pin' {
        (Find-Element 'CPU by process') -and (Find-Element '0.0 pp')
    }
    (Wait-CheckBox 'Changes only' Off).Toggle()
    $null = Wait-Until 'the unchanged ranking disappears' { Find-Element 'No ranked process changes' }
    $at = [DateTimeOffset]::Parse($history.sampled_at, [Globalization.CultureInfo]::InvariantCulture)
    $stamp = $at.ToLocalTime().ToString('yyyy-MM-dd HH:mm:ss zzz', [Globalization.CultureInfo]::InvariantCulture)
    Select-NativeComboItem 'SSH Health history interval' ("Latest${dot}$stamp") -Close
    $null = Wait-Until 'the pinned comparison tracks the process across its name change' {
        (Find-Element ('private-peak ' + [char]0x2192 + " after-load${dot}PID 42")) -and
            (Find-Element ([char]0x2212 + '150.0 pp')) -and (Find-Element ([char]0x2212 + '1.0 MiB'))
    }
    Click-Peak "Show CPU history for after-load${dot}PID 42"
    $null = Wait-Until 'aligned CPU and RSS charts for this process' {
        (Find-Element "Process CPU history${dot}Peak 160.0%") -and
            (Find-Element "Process RSS history${dot}Peak 3.0 MiB") -and
            (Find-Element "CPU${dot}10.0%${dot}Peak 160.0%")
    }
    Click-Peak 'Jump to process CPU peak'
    $null = Wait-Until 'process peak keeps the pin and the process even when the table is filtered' {
        (Find-Element "CPU${dot}160.0%${dot}Peak 160.0%") -and
            (Find-Element "private-peak${dot}PID 42") -and (Find-Element 'No ranked process changes')
    }
    Click-Peak 'Next ranked interval'
    $null = Wait-Until 'later process reading restored' {
        (Find-Element "CPU${dot}10.0%${dot}Peak 160.0%") -and (Find-Element ([char]0x2212 + '150.0 pp'))
    }
    Click-Peak 'Close process history'
    $null = Wait-Until 'closing the trace leaves the comparison' {
        !(Find-Element 'Close process history' $button) -and (Find-Element 'CPU by process')
    }
    $share = 'Include process rankings in analysis'
    $review = 'Review interval comparison with OpenRouter' + [char]0x2026
    $null = Wait-CheckBox $share Off
    Click-Peak $review
    $null = Wait-Until 'the default draft includes only aggregate readings' {
        $text = Read-PeakDraft
        $text -and $text.Contains('Pinned baseline') -and $text -notmatch 'Process rankings|private-peak|after-load|160\.0%'
    }
    (Wait-CheckBox $share Off).Toggle()
    $null = Wait-Until 'local comparison explains the process label and keeps the draft frozen' {
        (Find-Element ("P1${dot}private-peak " + [char]0x2192 + " after-load${dot}PID 42")) -and
            (Read-PeakDraft) -notmatch 'Process rankings'
    }
    Click-Peak $review
    $null = Wait-Until 'review omits process identity and uses one label across CPU and RSS' {
        $text = Read-PeakDraft
        $text -and $text.Contains("P1${dot}Before 160.0%${dot}After 10.0%") -and
            $text.Contains("P1${dot}Before 3.0 MiB${dot}After 2.0 MiB") -and
            $text -notmatch 'private-peak|after-load|PID 42|starter'
    }
    Click-Peak 'Clear interval baseline'
    $null = Wait-CheckBox $share Off
    $null = Wait-Until 'clearing the pin restores the latest ranking' {
        (Find-Element 'after-load') -and !(Find-Element 'CPU by process')
    }
    Click-Peak "Show RSS history for after-load${dot}PID 42"
    Click-Peak 'Previous ranked interval'
    $null = Wait-Until 'single ranking follows the same process before it changed name' {
        (Find-Element "RSS${dot}3.0 MiB${dot}Peak 3.0 MiB") -and (Find-Element 'private-peak')
    }
    Click-Peak 'Next ranked interval'
    Click-Peak 'Close process history'
    Set-MaskedKey
    Click 'Save OpenRouter key'
    $null = Wait-Until 'protected fixture key saved' { Find-Element 'OpenRouter API key saved' }
    Set-Field 'OpenRouter model ID' 'fixture/model'
    Click 'Review OpenRouter request'
    $null = Wait-Until 'review ready' { Find-Element 'Send reviewed request' $button }
    [IO.File]::WriteAllText((Join-Path $State 'approved'), 'yes')
    Click 'Send reviewed request'
    $null = Wait-Until 'only one valid process reference' { Find-Element "Cited evidence${dot}1" }
    Set-NativeExpansion 'Cited evidence' $true
    Click 'Inspect process P1'
    $null = Wait-Until 'process link shows original readings without moving the current pin' {
        (Find-Element "Local process P1${dot}PID 42") -and
            (Find-Element "CPU${dot}160.0%${dot}private-peak") -and
            (Find-Element "RSS${dot}2.0 MiB${dot}after-load") -and
            (Find-Element 'Use interval as baseline' $button) -and
            !(Find-Element 'Inspect process P2' $button)
    }
    Click 'Inspect process P1'
    $null = Wait-Until 'close the local process readings' { !(Find-Element "Local process P1${dot}PID 42") }
} catch {
    throw "$_ at $($_.ScriptStackTrace)"
} finally { Close-FixtureApp $app }
