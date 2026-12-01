[CmdletBinding()]
param([Parameter(Mandatory)][string]$Gui, [Parameter(Mandatory)][string]$Cli,
      [Parameter(Mandatory)][string]$State)
. (Join-Path $PSScriptRoot 'support/mixed-tab-layout.ps1')
Add-Type -Path (Join-Path $PSScriptRoot 'support/save-dialog.cs')
$env:W11TERM_EXPORT_SMOKE_DIR = $State

$fixture = [IO.File]::ReadAllText((Join-Path $State 'fixture-root'))
$counters = Join-Path $fixture 'process-storage-watch'
$trace = Join-Path $fixture 'process-storage-watch-trace'
$dot = ' ' + [char]0xb7 + ' '
$record = 'Record process storage I/O'
$save = 'Save process storage recording' + [char]0x2026
$progress = [System.Windows.Automation.ControlType]::ProgressBar
$appearance = Get-Content -Raw -LiteralPath $env:W11TERM_SETTINGS_PATH | ConvertFrom-Json
$appearance | Add-Member -NotePropertyName ssh_health_width -NotePropertyValue 272
[IO.File]::WriteAllText($env:W11TERM_SETTINGS_PATH, ($appearance | ConvertTo-Json -Depth 8))

function Write-Counters([int]$Uptime, [int]$Read, [int]$Write) {
    [IO.File]::WriteAllText($counters, "w11term-health-process-io-v1`nsample`twatch`t$Uptime`nread_bytes`t$Read`nwrite_bytes`t$Write`nsample-end`nend`n")
}

function Click-Button([string]$Name) {
    $search = @{ scroll = $null }
    $null = Wait-Until "enabled '$Name'" {
        try {
            $control = Find-Element $Name $button
            if (!$control -or !$control.Current.IsEnabled) { return }
            if ($control.Current.IsOffscreen) {
                Move-NativeControlIntoView $control $search
                return
            }
            Invoke-Button $control
            return $true
        } catch {
            if (!(Test-RetiredNativeProvider $_)) { throw }
        }
    }
}

function Wait-Probes([int]$Count) {
    $null = Wait-Until "$Count process storage probes" {
        @(Get-Content -LiteralPath $trace).Count -ge $Count
    }
}

Write-Counters 100 4096 8192
$app = Start-Process -FilePath $Gui -ArgumentList @('--profiles',('"' + $profiles + '"'),'--profile','palette-ssh') -WindowStyle Hidden -PassThru -RedirectStandardError (Join-Path $State 'gui.log')
try {
    $window = Wait-InputWindow
    $null = Wait-Until 'control pipe' { Test-Path -LiteralPath (Get-ControlManifestPath $app.Id) }
    $remote = (Control @('list')).sessions[0].id
    $null = Control @('wait-ssh-connected','--pane',"$remote",'--timeout','15')
    Run-Palette 'SSH Health'
    Click-Button 'Processes'
    Click-Button 'Inspect PID 42'
    Click-Button 'Inspect process I/O'
    $null = Wait-Until 'the manual I/O snapshot' { Find-Element "16.0 KiB/s${dot}24.0 KiB total" }

    Invoke-Button (Get-NativeMenuAction $record 'Record for 115 seconds' -VisibleItem)
    $null = Wait-Until 'process recording progress' { Find-Element 'Process storage recording progress' $progress }
    Wait-Probes 1
    Click-Button 'Cancel process storage recording'
    $null = Wait-Until 'cancellation clears progress' {
        (Find-Element 'Process storage recording canceled') -and !(Find-Element $save $button)
    }

    Invoke-Button (Get-NativeMenuAction $record 'Record for 5 seconds' -VisibleItem)
    Wait-Probes 2
    Write-Counters 105 9216 18432
    Click-Button 'Close SSH Health'
    $null = Wait-Until 'Health is closed during collection' { !(Find-Element 'SSH Health panel') }
    $null = Control @('open','--profile','Palette PowerShell','--activate')
    $null = Wait-Until 'the local tab has focus' {
        (Sessions | Where-Object { $_.active -and $_.id -ne $remote })
    }
    $marker = 'source-shell-live-during-gui-recording'
    $null = Control @('send-text','--pane',"$remote",'--no-paste',$marker)
    $null = Control @('wait-for-text','--pane',"$remote",'--timeout','3',$marker)
    $null = Control @('focus-pane','--pane',"$remote")
    $null = Wait-Until 'the source tab has focus again' {
        (Sessions | Where-Object { $_.active -and $_.id -eq $remote })
    }
    Run-Palette 'SSH Health'
    $null = Wait-Until 'the completed process recording is retained on return' {
        (Find-Element 'Process storage recording ready') -and
            (Find-Element "Measured intervals${dot}Read 1${dot}Write 1")
    }
    if (Find-OwnedDialog 'Save process storage I/O history') { throw 'Recording opened a save dialog on its own' }

    Click-Button 'Inspect process storage recording'
    $null = Wait-Until 'inspection shows the retained process and both peak rates' {
        (Find-Element 'Process storage I/O recording') -and
            (Find-Element 'Completed 5-second recording') -and
            (Find-Element "PID 42${dot}Start time 7 ticks") -and
            (Find-Element "Storage read rate history${dot}Peak 1.0 KiB/s") -and
            (Find-Element "Storage write rate history${dot}Peak 2.0 KiB/s")
    }
    $file = Join-Path $State 'recorded process storage.json'
    Click-Button $save
    $dialog = Wait-OwnedDialog 'Save process storage I/O history'
    $null = Wait-Until 'enter the process recording path' {
        [FixtureDialog]::SetCommonDialogFilename($dialog, $file) -or
            [FixtureDialog]::SetFilename($dialog, $file, 'ssh-process-storage-42.json')
    }
    $null = Wait-Until 'save the process recording' { [FixtureDialog]::ClickButton($dialog, 1) }
    $null = Wait-Until 'the recording file is written' { [IO.File]::Exists($file) }
    $report = [IO.File]::ReadAllText($file) | ConvertFrom-Json
    if ($report.recording_seconds -ne 5 -or $report.process.pid -ne 42 -or
        $report.buckets[-1].read_bytes_per_second -ne 1024 -or $report.buckets[-1].write_bytes_per_second -ne 2048) {
        throw 'The saved recording differs from the inspection'
    }
    Click-Button 'Return to SSH Health'
    $null = Wait-Until 'the completed process recording remains in Health after saving' {
        (Find-Element 'SSH Health panel') -and (Find-Element 'Process storage recording ready')
    }
    Click-Button 'Dismiss process storage recording'
    $null = Wait-Until 'dismiss clears the completed recording' { !(Find-Element 'Process storage recording ready') }
} catch {
    throw "$($_.Exception.Message)$([char]10)$($_.ScriptStackTrace)"
} finally {
    Close-FixtureApp $app
}
