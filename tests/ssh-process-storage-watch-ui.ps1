[CmdletBinding()]
param([Parameter(Mandatory)][string]$Gui, [Parameter(Mandatory)][string]$Cli,
      [Parameter(Mandatory)][string]$State)
. (Join-Path $PSScriptRoot 'support/mixed-tab-layout.ps1')

$fixture = [IO.File]::ReadAllText((Join-Path $State 'fixture-root'))
$counters = Join-Path $fixture 'process-storage-watch'
$trace = Join-Path $fixture 'process-storage-watch-trace'
$dot = ' ' + [char]0xb7 + ' '
$appearance = Get-Content -Raw -LiteralPath $env:W11TERM_SETTINGS_PATH | ConvertFrom-Json
$appearance | Add-Member -NotePropertyName ssh_health_width -NotePropertyValue 272
[IO.File]::WriteAllText($env:W11TERM_SETTINGS_PATH, ($appearance | ConvertTo-Json -Depth 8))

function Write-Counters([int]$Uptime, [int]$Read, [int]$Write) {
    [IO.File]::WriteAllText($counters, "w11term-health-process-io-v1`nsample`twatch`t$Uptime`nread_bytes`t$Read`nwrite_bytes`t$Write`nsample-end`nend`n")
}

function Watch-Requests {
    @([IO.File]::ReadAllLines($trace)).Count
}

function Click-Inspector([string]$Name) {
    $scroll = @{ scroll = $null }
    Invoke-Button (Wait-Until "available '$Name'" {
        $control = Find-Element $Name $button
        if ($control -and $control.Current.IsEnabled) {
            if (!$control.Current.IsOffscreen) { return $control }
            Move-NativeControlIntoView $control $scroll
        }
    })
}

Write-Counters 100 4096 8192
$app = Start-Process -FilePath $Gui -ArgumentList @('--profiles',('"' + $profiles + '"'),'--profile','palette-ssh') -WindowStyle Hidden -PassThru -RedirectStandardError (Join-Path $State 'gui.log')
try {
    $window = Wait-InputWindow
    $null = Wait-Until 'control pipe' { Test-Path -LiteralPath (Get-ControlManifestPath $app.Id) }
    $remote = (Control @('list')).sessions[0].id
    $null = Control @('wait-ssh-connected','--pane',"$remote",'--timeout','15')
    Run-Palette 'SSH Health'
    Click-Inspector 'Processes'
    Click-Inspector 'Inspect PID 42'
    Click-Inspector 'Inspect process I/O'
    $manual = "16.0 KiB/s${dot}24.0 KiB total"
    $null = Wait-Until 'the manual I/O snapshot is visible' { Find-Element $manual }
    if ((Watch-Requests) -ne 0) { throw 'The inspector started sampling before Watch was selected' }

    Click-Inspector 'Watch storage I/O'
    $null = Wait-Until 'the first watch sample provides a baseline' { (Watch-Requests) -ge 1 }
    Write-Counters 105 9216 18432
    $crlf = [string][char]13 + [char]10
    $marker = 'shell-live-while-watching-storage/'
    $payload = [Convert]::ToBase64String([Text.Encoding]::ASCII.GetBytes("$crlf$marker$crlf"))
    $null = Control @('send-text','--pane',"$remote",'--no-paste','--base64',$payload)
    $null = Control @('wait-for-text','--pane',"$remote",'--timeout','3',$marker)
    $readPeak = "Storage read rate history${dot}Peak 1.0 KiB/s"
    $null = Wait-Until 'the two storage histories show the five-second rates' {
        (Find-Element $readPeak) -and (Find-Element "Storage write rate history${dot}Peak 2.0 KiB/s") -and
            (Find-Element "Latest${dot}Read 1.0 KiB/s${dot}Write 2.0 KiB/s over 5.00 s")
    }
    if (!(Find-Element $manual)) { throw 'The live charts replaced the manual snapshot' }

    Click-Inspector 'Pause storage history'
    $paused = Watch-Requests
    Write-Counters 115 409600 819200
    Start-Sleep -Seconds 6
    if ((Watch-Requests) -ne $paused -or !(Find-Element $readPeak)) {
        throw 'Pause continued sampling or discarded the recent rates'
    }
    Click-Inspector 'Resume storage history'
    $null = Wait-Until 'resume reads a fresh baseline' { (Watch-Requests) -gt $paused }
    Write-Counters 120 409600 834560
    $writePeak = "Storage write rate history${dot}Peak 3.0 KiB/s"
    $null = Wait-Until 'resume leaves out I/O while paused and retains the read peak' {
        (Find-Element $readPeak) -and (Find-Element $writePeak) -and
            (Find-Element "Latest${dot}Read 0 B/s${dot}Write 3.0 KiB/s over 5.00 s")
    }
    [IO.File]::WriteAllText($counters, 'changed')
    $null = Wait-Until 'a reused PID stops collection and leaves the chart visible' {
        (Find-Element 'Resume storage history' $button) -and (Find-Element $writePeak) -and
            (Get-NativeTextLabels | Where-Object {
                $_.StartsWith("Storage history stopped${dot}") -and $_.Contains('different process')
            })
    }
    Click-Inspector 'Back to process details'
    $null = Wait-Until 'leaving the inspector removes the watch' {
        (Find-Element 'Inspect process I/O' $button) -and !(Find-Element $writePeak)
    }
} catch {
    throw "$($_.Exception.Message)$([char]10)$($_.ScriptStackTrace)"
} finally {
    Close-FixtureApp $app
}
