[CmdletBinding()]
param([Parameter(Mandatory)][string]$Gui, [Parameter(Mandatory)][string]$Cli,
      [Parameter(Mandatory)][string]$State)
. (Join-Path $PSScriptRoot 'support/mixed-tab-layout.ps1')

$fixture = [IO.File]::ReadAllText((Join-Path $State 'fixture-root'))
$trace = Join-Path $fixture 'health-trace'
$dot = ' ' + [char]0xb7 + ' '
$ellipsis = [char]0x2026

function Count-StorageRequests {
    @(Get-Content -LiteralPath $trace | Where-Object { $_ -like 'process-io-probe *' }).Count
}

$app = Start-Process -FilePath $Gui -ArgumentList @('--profiles',('"' + $profiles + '"'),'--profile','palette-ssh') -WindowStyle Hidden -PassThru -RedirectStandardError (Join-Path $State 'gui.log')
try {
    $window = Wait-InputWindow
    $null = Wait-Until 'control pipe' { Test-Path -LiteralPath (Get-ControlManifestPath $app.Id) }
    $remote = (Control @('list')).sessions[0].id
    $null = Control @('wait-ssh-connected','--pane',"$remote",'--timeout','15')
    Invoke-NativeMenuAction 'Tab menu' 'SSH Health'
    Set-NativeExpansion 'Disk I/O' $true
    $rank = Wait-Until 'Disk I/O offers a process ranking' { Find-Element 'Rank processes by storage I/O' $button }
    if ((Count-StorageRequests) -ne 0) { throw 'Disk I/O opted into process counters before the user chose the action' }
    Invoke-Button $rank

    $null = Wait-Until 'the first interval shows read coverage without inventing rates' {
        (Find-Element "Measuring storage I/O${ellipsis}${dot}3 of 4 processes readable") -and
            (Find-Element "Storage I/O for PID 42${dot}Storage I/O unavailable")
    }
    [IO.File]::Copy((Join-Path $fixture 'health-io-sample-next'), (Join-Path $fixture 'health-io-sample'), $true)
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
    Select-NativeComboItem 'Process order' 'CPU usage' -Close
    $reads = Count-StorageRequests
    $null = Wait-Until 'changing order restores the basic process probe and removes storage rates' {
        (Get-Content -LiteralPath $trace | Where-Object { $_ -like 'process-probe *' }) -and
            !(Find-Element "Storage I/O for PID 42${dot}Read 1.0 KiB/s${dot}Write 0 B/s") -and
            (Find-Element '1 of 1 processes')
    }
    if ((Count-StorageRequests) -ne $reads) { throw 'Storage counters were sampled after changing order' }
} catch {
    throw "$($_.Exception.Message)$([char]10)$($_.ScriptStackTrace)"
} finally {
    Close-FixtureApp $app
}
