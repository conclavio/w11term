[CmdletBinding()]
param([Parameter(Mandatory)][string]$Gui, [Parameter(Mandatory)][string]$Cli,
      [Parameter(Mandatory)][string]$State)
. (Join-Path $PSScriptRoot 'support/mixed-tab-layout.ps1')
. (Join-Path $PSScriptRoot 'support/ssh-log-follow.ps1')

$fixture = [IO.File]::ReadAllText((Join-Path $State 'fixture-root'))
$samplePath = Join-Path $fixture 'health-sample'
$boot = '9bad41f7-3825-4cc5-b7e9-28eba53a1615'
$journal = 'Kernel journal for last OOM increase'

function Set-Sample([string]$BootId, [int]$Uptime, [int]$Kills) {
    $records = @(
        'w11term-health-v1',
        "boot-id $BootId",
        "uptime $Uptime",
        'load 0 0 0',
        'cpu cpu 100 0 0 800',
        'memory MemTotal 8192',
        'memory MemFree 4096',
        "oom-kill $Kills",
        'end'
    ) | ForEach-Object { $_.Replace(' ', [string][char]9) }
    # The Health protocol uses LF on Linux.
    [IO.File]::WriteAllText($samplePath, (($records -join [char]10) + [char]10))
}

function Find-Reading([string]$Name, [string]$Value) {
    $labels = @(Get-NativeTextLabels)
    $index = [Array]::IndexOf($labels, $Name)
    $index -ge 0 -and $index + 1 -lt $labels.Count -and $labels[$index + 1] -ceq $Value
}

Set-Sample $boot 100 7
$app = Start-Process -FilePath $Gui -ArgumentList @('--profiles',('"' + $profiles + '"'),
    '--profile','palette-ssh') -WindowStyle Hidden -PassThru -RedirectStandardError (Join-Path $State 'gui.log')
try {
    $window = Wait-InputWindow
    $null = Wait-Until 'control pipe' { Test-Path -LiteralPath (Get-ControlManifestPath $app.Id) }
    $pane = (Control @('list')).sessions[0].id
    $generation = (Control @('wait-ssh-connected','--pane',"$pane",'--timeout','15')).connection_generation
    Invoke-NativeMenuAction 'Tab menu' 'SSH Health'
    $null = Wait-Until 'initial Health sample' { Find-Element 'Memory' }
    Set-NativeExpansion 'Memory' $true
    $null = Wait-Until 'first boot total without an OOM incident link' {
        (Find-Reading 'Kernel OOM kills since boot' '7') -and !(Find-Element $journal $button)
    }

    Set-Sample $boot 105 9
    Invoke-Button (Wait-Until 'refresh is enabled' { Find-Element 'Refresh SSH Health' $button })
    $null = Wait-Until 'the observed increase is associated with the original boot' {
        (Find-Reading 'Kernel OOM kills since boot' '9') -and (Find-Reading 'Last observed OOM increase' '2')
    }
    Invoke-Button (Wait-Until 'refresh again' { Find-Element 'Refresh SSH Health' $button })
    $null = Wait-Until 'a quiet sample keeps the recent event link' {
        (Find-Reading 'Kernel OOM kills since previous sample' '0') -and
            (Find-Reading 'Last observed OOM increase' '2') -and (Find-Element $journal $button)
    }

    $snapshot = Join-Path $State 'oom-health.json'
    $reply = Control @('ssh-health-snapshot','--pane',"$pane",'--connection-generation',"$generation",
        '--output-file',$snapshot)
    if ($reply.snapshot_path -cne $snapshot) {
        throw 'The CLI did not return its saved snapshot path'
    }
    $saved = Get-Content -Raw -LiteralPath $snapshot | ConvertFrom-Json
    if ($saved.memory.oom_kills_since_boot -ne 9 -or $saved.memory.oom_kills_since_previous_sample -ne 0) {
        throw 'The saved snapshot omitted the sampled OOM counters'
    }

    $scroll = @{ scroll = $null }
    Invoke-Button (Wait-Until 'open the journal for the retained increase' {
        $item = Find-Element $journal $button
        if (!$item -or !$item.Current.IsEnabled) { return }
        if ($item.Current.IsOffscreen) { Move-NativeControlIntoView $item $scroll }
        else { $item }
    })
    $null = Wait-Until 'the kernel journal shows the OOM evidence' {
        (Find-Element 'Back to SSH Health' $button) -and
            (Read-DisplayedHealthLog $window) -like '*Out of memory: Killed process 891*'
    }
    $bytes = [Convert]::ToBase64String([Text.Encoding]::ASCII.GetBytes(([string][char]13 + [char]10) + 'ssh-alive-during-oom-report'))
    $null = Control @('send-text','--pane',"$pane",'--no-paste','--base64',$bytes)
    Wait-Text $pane 'ssh-alive-during-oom-report'
    Invoke-Button (Find-Element 'Back to SSH Health' $button)

    Set-Sample '9bad41f7-3825-4cc5-b7e9-28eba53a1616' 5000 17
    Invoke-Button (Wait-Until 'refresh after the new boot' { Find-Element 'Refresh SSH Health' $button })
    $null = Wait-Until 'the different boot resets the incident even with higher uptime and counter' {
        (Find-Reading 'Kernel OOM kills since boot' '17') -and
            !(Find-Element 'Last observed OOM increase') -and !(Find-Element $journal $button)
    }
    if ((Control @('wait-ssh-connected','--pane',"$pane",'--timeout','3')).connection_generation -ne $generation) {
        throw 'The OOM workflow replaced the SSH connection'
    }
} catch {
    throw "$($_.Exception.Message)$([char]10)$($_.ScriptStackTrace)$([char]10)Visible text: $((Get-NativeTextLabels) -join ' | ')"
} finally {
    Close-FixtureApp $app
}
