[CmdletBinding()]
param([Parameter(Mandatory)][string]$Gui, [Parameter(Mandatory)][string]$Cli,
      [Parameter(Mandatory)][string]$State)
. (Join-Path $PSScriptRoot 'support/mixed-tab-layout.ps1')
Add-Type -Path (Join-Path $PSScriptRoot 'support/save-dialog.cs')
$env:W11TERM_EXPORT_SMOKE_DIR = $State

$fixture = [IO.File]::ReadAllText((Join-Path $State 'fixture-root'))
$trace = Join-Path $fixture 'health-trace'
$dot = ' ' + [char]0xb7 + ' '
$ellipsis = [char]0x2026
$storageFile = Join-Path $fixture 'health-io-sample'
$nextStorageFile = Join-Path $fixture 'health-io-sample-next'
$beforeCounters = [IO.File]::ReadAllBytes($storageFile)
$panelPath = Join-Path $State 'panel-process-storage.json'
$controlPath = Join-Path $State 'control-process-storage.json'

function Count-StorageRequests {
    @(Get-Content -LiteralPath $trace | Where-Object { $_ -like 'process-io-probe *' }).Count
}

function Set-StorageFilter([string]$Query) {
    $null = Wait-Until "process filter '$Query'" {
        $field = Find-Element 'Filter processes' ([System.Windows.Automation.ControlType]::Edit)
        if (!$field) { return }
        $entry = $field.GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern)
        if ($entry.Current.Value -cne $Query) {
            $entry.SetValue($Query)
            return
        }
        $true
    }
}

function Assert-StorageSnapshot($Report) {
    $rows = $Report.processes.entries
    $coverage = $Report.processes.storage_io
    $reader = ($rows | Where-Object pid -eq 42).storage_io
    $writer = ($rows | Where-Object pid -eq 60).storage_io
    if ($Report.processes.state -cne 'partial' -or
        $coverage.interval_seconds -ne 5 -or $coverage.baseline_partial -ne $false -or
        $coverage.readable_processes -ne 3 -or $rows.Count -ne 4 -or
        $reader.read_bytes_per_second -ne 1024 -or $reader.write_bytes_per_second -ne 0 -or
        $writer.read_bytes_per_second -ne 0 -or $writer.write_bytes_per_second -ne 4096) {
        throw 'Snapshot lost measured storage rates or interval coverage'
    }
    foreach ($unmeasuredPid in 99, 101) {
        $row = $rows | Where-Object pid -eq $unmeasuredPid
        if (!$row -or !$row.PSObject.Properties['storage_io'] -or $null -ne $row.storage_io) {
            throw "Snapshot did not preserve the unavailable rate for PID $unmeasuredPid"
        }
    }
}

$app = Start-Process -FilePath $Gui -ArgumentList @('--profiles',('"' + $profiles + '"'),'--profile','palette-ssh') -WindowStyle Hidden -PassThru -RedirectStandardError (Join-Path $State 'gui.log')
try {
    $window = Wait-InputWindow
    $null = Wait-Until 'control pipe' { Test-Path -LiteralPath (Get-ControlManifestPath $app.Id) }
    $remote = (Control @('list')).sessions[0].id
    $generation = (Control @('wait-ssh-connected','--pane',"$remote",'--timeout','15')).connection_generation
    Invoke-NativeMenuAction 'Tab menu' 'SSH Health'
    Set-NativeExpansion 'Disk I/O' $true
    $rank = Wait-Until 'Disk I/O offers a process ranking' { Find-Element 'Rank processes by storage I/O' $button }
    if ((Count-StorageRequests) -ne 0) { throw 'Disk I/O opted into process counters before the user chose the action' }
    Invoke-Button $rank

    $null = Wait-Until 'the first interval shows read coverage without inventing rates' {
        (Find-Element "Measuring storage I/O${ellipsis}${dot}3 of 4 processes readable") -and
            (Find-Element "Storage I/O for PID 42${dot}Storage I/O unavailable")
    }
    [IO.File]::Copy($nextStorageFile, $storageFile, $true)
    $marker = 'shell-live-with-storage-ranking/'
    $crlf = [string][char]13 + [char]10
    $payload = [Convert]::ToBase64String([Text.Encoding]::ASCII.GetBytes("$crlf$marker$crlf"))
    $null = Control @('send-text','--pane',"$remote",'--no-paste','--base64',$payload)
    $null = Control @('wait-for-text','--pane',"$remote",'--timeout','3',$marker)

    $null = Wait-Until 'measured rows rank by total storage rate and exclude reused identities' {
        $reader = Find-Element 'Inspect PID 42' $button
        $writer = Find-Element 'Inspect PID 60' $button
        $reader -and $writer -and $writer.Current.BoundingRectangle.Top -lt $reader.Current.BoundingRectangle.Top -and
            (Find-Element "2 of 4 processes measured over 5.00 s${dot}3 readable") -and
            (Find-Element "Storage I/O for PID 42${dot}Read 1.0 KiB/s${dot}Write 0 B/s") -and
            (Find-Element "Storage I/O for PID 60${dot}Read 0 B/s${dot}Write 4.0 KiB/s") -and
            (Find-Element "Storage I/O for PID 101${dot}Storage I/O unavailable") -and
            (Find-Element 'Partial process sample')
    }
    Invoke-Button (Find-Element 'Pause SSH Health sampling' $button)
    $null = Wait-Until 'hold measured rates while saving and filtering' { Find-Element 'Resume SSH Health sampling' $button }
    $save = 'Save SSH Health snapshot' + $ellipsis
    Invoke-Button (Wait-Until 'save the ranked live sample' { Find-Element $save $button -Visible })
    $dialog = Wait-OwnedDialog 'Save SSH Health snapshot'
    $null = Wait-Until 'enter the storage snapshot destination' {
        [FixtureDialog]::SetCommonDialogFilename($dialog, $panelPath) -or
            [FixtureDialog]::SetTimestampedFilename($dialog, $panelPath, 'ssh-health.json')
    }
    $null = Wait-Until 'save the storage snapshot' { [FixtureDialog]::ClickButton($dialog, 1) }
    $null = Wait-Until 'the live storage evidence was published' { [IO.File]::Exists($panelPath) }
    Assert-StorageSnapshot ([IO.File]::ReadAllText($panelPath) | ConvertFrom-Json)

    Set-StorageFilter 'read:>=1KiB/s write:0'
    $null = Wait-Until 'only the reader meets both rate thresholds' {
        (Find-Element '1 of 4 processes') -and (Find-Element 'Inspect PID 42' $button)
    }
    Select-NativeComboItem 'Process order' 'CPU usage' -Close
    Set-StorageFilter 'io:>=4KiB/s'
    $null = Wait-Until 'the combined rate identifies the writer under CPU order' {
        (Find-Element '1 of 4 processes') -and
            (Find-Element "Storage I/O for PID 60${dot}Read 0 B/s${dot}Write 4.0 KiB/s")
    }
    Set-StorageFilter 'io:0'
    $null = Wait-Until 'neither inaccessible rates nor PID reuse count as measured zero' {
        Find-Element '0 of 4 processes'
    }
    Set-StorageFilter ''
    $null = Wait-Until 'clearing the final I/O threshold removes the rate columns' {
        (Find-Element '4 of 4 processes') -and
            !(Find-Element "Storage I/O for PID 60${dot}Read 0 B/s${dot}Write 4.0 KiB/s")
    }
    $reads = Count-StorageRequests
    Invoke-Button (Find-Element 'Resume SSH Health sampling' $button)
    $null = Wait-Until 'clearing the filter restores basic process sampling' {
        (Get-Content -LiteralPath $trace | Where-Object { $_ -like 'process-probe *' }) -and
            !(Find-Element "Storage I/O for PID 42${dot}Read 1.0 KiB/s${dot}Write 0 B/s") -and
            (Find-Element '1 of 1 processes')
    }
    if ((Count-StorageRequests) -ne $reads) { throw 'Storage counters were sampled after clearing the filter' }
    Invoke-Button (Wait-Until 'close Health before collecting a new snapshot' {
        Find-Element 'Close SSH Health' $button -Visible
    })
    $null = Wait-Until 'Health is closed' { !(Find-Element 'SSH Health panel') }

    $mode = Join-Path $fixture 'health-mode'
    $capture = $null
    try {
        [IO.File]::WriteAllBytes($storageFile, $beforeCounters)
        [IO.File]::WriteAllText($mode, 'hold')
        $start = [Diagnostics.ProcessStartInfo]::new($Cli)
        $start.Arguments = (@('--pid',"$($app.Id)",'ssh-health-snapshot','--pane',"$remote",
            '--connection-generation',"$generation",'--process-io','--output-file',('"' + $controlPath + '"')) -join ' ')
        $start.UseShellExecute = $false
        $start.CreateNoWindow = $true
        $start.RedirectStandardOutput = $true
        $start.RedirectStandardError = $true
        $capture = [Diagnostics.Process]::Start($start)
        $out = $capture.StandardOutput.ReadToEndAsync()
        $err = $capture.StandardError.ReadToEndAsync()
        $null = Wait-Until 'control storage probe holds the first sample' {
            [IO.File]::Exists((Join-Path $fixture 'health-ready'))
        }
        [IO.File]::Copy($nextStorageFile, $storageFile, $true)
        [IO.File]::WriteAllText($mode, 'sample')
        [IO.File]::WriteAllText((Join-Path $fixture 'health-release'), '')
        $null = Wait-Until 'control storage capture completes' {
            $capture.HasExited -and $out.IsCompleted -and $err.IsCompleted
        }
        $text = $out.GetAwaiter().GetResult()
        $reply = $text | ConvertFrom-Json
        if ($capture.ExitCode -ne 0 -or !$reply.ok -or $reply.result.connection_generation -ne $generation) {
            throw "Storage capture failed $text $($err.GetAwaiter().GetResult())"
        }
        Assert-StorageSnapshot ([IO.File]::ReadAllText($controlPath) | ConvertFrom-Json)
        if (Find-Element 'SSH Health panel') { throw 'Storage capture opened the Health sidebar' }
    } finally {
        if ($capture) {
            if (!$capture.HasExited) { $capture.Kill() }
            $capture.Dispose()
        }
        [IO.File]::WriteAllText($mode, 'sample')
    }
    $markdown = Join-Path $State 'process-storage-comparison.md'
    $null = & $Cli compare-ssh-health $panelPath $controlPath --format markdown --output-file $markdown
    if ($LASTEXITCODE -ne 0) { throw 'The offline CLI comparison failed' }
    $comparison = [IO.File]::ReadAllText($markdown)
    if (!$comparison.Contains('Process storage I/O') -or
        !$comparison.Contains("Measured writes${dot}Before 4.0 KiB/s${dot}After 4.0 KiB/s")) {
        throw 'The offline CLI comparison omitted the saved storage measurement'
    }
    $windowId = ((Control @('list-windows')).windows | Select-Object -First 1).window_id
    $null = Control @('open-diagnostic','--window',"$windowId",'--kind','health-snapshot','--file',$controlPath)
    Set-NativeExpansion 'Process storage I/O' $true
    $null = Wait-Until 'the saved viewer displays the ranked processes and measurement coverage' {
        (Find-Element 'writer (PID 60)') -and
            (Find-Element "Read 0 B/s${dot}Write 4.0 KiB/s") -and
            (Find-Element "2 of 4 processes measured${dot}3 readable${dot}5.00 s interval${dot}Partial sample")
    }
} catch {
    throw "$($_.Exception.Message)$([char]10)$($_.ScriptStackTrace)"
} finally {
    Close-FixtureApp $app
}
