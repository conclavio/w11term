param([Parameter(Mandatory)][string]$Gui, [Parameter(Mandatory)][string]$Cli,
      [Parameter(Mandatory)][string]$State)
. (Join-Path $PSScriptRoot 'support/mixed-tab-layout.ps1')
. (Join-Path $PSScriptRoot 'support/ssh-log-follow.ps1')

$keymap.shortcuts.ssh_health = 'F13'
[IO.File]::WriteAllText($env:W11TERM_SETTINGS_PATH, ($keymap | ConvertTo-Json))

$fixture = [IO.File]::ReadAllText((Join-Path $State 'fixture-root'))
$diskMode = Join-Path $fixture 'disk-mode'
$diskTrace = Join-Path $fixture 'disk-trace'
$diskRelease = Join-Path $fixture 'disk-release'
$trace = Join-Path $fixture 'health-trace'
$directory = Join-Path $fixture 'data archive/logs'
$null = [IO.Directory]::CreateDirectory($directory)
[IO.File]::WriteAllText((Join-Path $directory 'access.log'), 'fixture')
$sample = @(
    'w11term-health-v1', "uptime`t100.5", "load`t0.1`t0.2`t0.3", "cpu`tcpu`t100`t0`t0`t400",
    "memory`tMemTotal`t8192", "memory`tMemAvailable`t6144", "memory`tMemFree`t4096",
    "mount`t21`t/`text4`t8:0", "mount`t22`t/data\040archive`txfs`t259:0",
    "mount`t23`t/archive-bind`txfs`t259:0", "mount`t42`t/net`tnfs4`t0:50",
    "block-io`t259`t0`tnvme0n1`t15`t100`t200`t8000`t7", "block-io-end`t100.5`tcomplete", 'end'
)
[IO.File]::WriteAllText((Join-Path $fixture 'health-sample'), ($sample -join "`n") + "`n")
[IO.File]::WriteAllText((Join-Path $fixture 'health-mode'), 'sample')
[IO.File]::WriteAllText($diskMode, 'hold')

function Invoke-DiskAction([string]$Name) {
    $search = @{ scroll = $null }
    $null = Wait-Until "enabled disk action '$Name'" {
        try {
            $item = Find-Element $Name $button
            if (!$item -or !$item.Current.IsEnabled) { return }
            if ($item.Current.IsOffscreen) { Move-NativeControlIntoView $item $search; return }
            Invoke-Button $item
            $true
        } catch {
            if (!(Test-RetiredNativeProvider $_)) { throw }
        }
    }
}

function Wait-DeviceMounts {
    $null = Wait-Until 'only the two mounts for nvme0n1' {
        (Find-Element 'Device 259:0') -and (Find-Element 'Scan disk /data archive' $button) -and
            (Find-Element 'Scan disk /archive-bind' $button) -and !(Find-Element 'Scan disk /net' $button)
    }
}

function Wait-ChildScan {
    $null = Wait-Until 'the partial logs scan and a usable parent link' {
        $up = Find-Element 'Up' $button
        $up -and $up.Current.IsEnabled -and (Find-Element '/data archive/logs') -and
            (Find-Element 'Partial disk scan') -and (Find-Element 'Scan directory old' $button)
    }
}

function Wait-InodeRoot {
    $dot = ' ' + [char]0xb7 + ' '
    $null = Wait-Until 'media outranks logs by inode count on the selected device' {
        $media = Find-Element 'Scan directory media' $button
        $logs = Find-Element 'Scan directory logs' $button
        (Find-Element 'Device 259:0') -and (Find-Element "Inode scan complete${dot}1024 inodes") -and
            $media -and $logs -and $media.Current.BoundingRectangle.Top -lt $logs.Current.BoundingRectangle.Top
    }
}

function Wait-InodeChild {
    $null = Wait-Until 'drill-down retained inode counts for the partial logs scan' {
        (Find-Element '/data archive/logs') -and (Find-Element 'Partial inode scan') -and
            (Find-Element 'Scan directory old' $button)
    }
}

function Wait-Files {
    $dot = ' ' + [char]0xb7 + ' '
    $null = Wait-Until 'largest direct files with their allocated and logical sizes' {
        (Find-Element "Partial file scan${dot}ranked only among reported files") -and
            (Find-Element 'access.log') -and (Find-Element "4.0 MiB allocated${dot}4.0 MiB logical") -and
            (Find-Element 'sparse.data') -and (Find-Element "0 B allocated${dot}1.0 GiB logical") -and
            !(Find-Element 'foreign') -and !(Find-Element 'Scan directory old' $button)
    }
}

$app = Start-Process -FilePath $Gui -ArgumentList @('--profiles',('"' + $profiles + '"'),'--profile','palette-ssh') -WindowStyle Hidden -PassThru -RedirectStandardError (Join-Path $State 'gui.log')
try {
    $window = Wait-InputWindow
    $null = Wait-Until 'control pipe' { Test-Path -LiteralPath (Get-ControlManifestPath $app.Id) }
    $first = (Control @('list')).sessions[0].id
    $generation = (Control @('wait-ssh-connected','--pane',"$first",'--timeout','15')).connection_generation
    Press-Key 0x7c # F13 opens SSH Health on the connected pane.
    Set-NativeExpansion 'Disk I/O' $true
    Invoke-DiskAction 'Browse mountpoints for nvme0n1'
    Wait-DeviceMounts
    Invoke-DiskAction 'Scan disk /data archive'
    $rootScan = '^scan [0-9]+ 22 /data archive device=259:0$'
    $pending = Wait-Until 'a held scan on the selected device' {
        Read-LiveLogTrace $diskTrace | Where-Object { $_ -match $rootScan } | Select-Object -First 1
    }
    $peer = (Control @('open-ssh-shell','--pane',"$first",'--connection-generation',"$generation",'--axis','columns','--activate')).pane
    $null = Control @('wait-ssh-connected','--pane',"$peer",'--timeout','15')
    Wait-Focus $peer
    $null = Wait-Until 'the original scan is still pending on the sibling' {
        (Find-Element 'Device 259:0') -and (Find-Element 'Stop disk scan' $button)
    }
    if ((Read-LiveLogTrace $trace) -contains "close $($pending.Split(' ')[1])") { throw 'Opening the sibling canceled the pending scan' }
    [IO.File]::WriteAllText($diskMode, 'sample')
    [IO.File]::WriteAllText($diskRelease, '')
    Invoke-DiskAction 'Scan directory logs'
    Wait-ChildScan
    Invoke-DiskAction 'Largest files'
    Wait-Files
    $null = Control @('focus-pane','--pane',"$first")
    Wait-Focus $first
    Wait-Files
    Invoke-DiskAction 'Show access.log in SSH Files'
    $null = Wait-Until 'Files selected the exact entry from the shared scan' {
        $actions = Find-Element 'Selected entry actions' $button
        (Find-Element '/data archive/logs') -and (Find-Element 'access.log') -and
            $actions -and $actions.Current.IsEnabled -and !(Find-Element 'Largest files' $button)
    }
    Invoke-DiskAction 'Close files'
    Wait-Files
    Invoke-DiskAction 'Show sparse.data in SSH Files'
    $null = Wait-Until 'a missing file leaves the list without a selection' {
        (Find-Element 'No entry named sparse.data in this directory') -and
            !(Find-Element 'Selected entry actions' $button).Current.IsEnabled
    }
    Invoke-DiskAction 'Close files'
    Wait-Files
    Invoke-DiskAction 'Go back in active view'
    Wait-ChildScan
    Invoke-DiskAction 'Go back in active view'
    $null = Wait-Until 'Back rescans the parent without leaving the device' {
        (Find-Element 'Device 259:0') -and (Find-Element 'Scan directory logs' $button)
    }

    Invoke-DiskAction 'Inodes'
    Wait-InodeRoot
    Invoke-DiskAction 'Scan directory logs'
    Wait-InodeChild
    Invoke-DiskAction 'Largest files'
    Wait-Files
    Invoke-DiskAction 'Go back in active view'
    Wait-InodeChild
    Invoke-DiskAction 'Up'
    Wait-InodeRoot

    Remove-Item -LiteralPath $diskRelease -ErrorAction Stop
    [IO.File]::WriteAllText($diskMode, 'hold')
    Invoke-DiskAction 'Rescan'
    $held = Wait-Until 'the explicit rescan still counts inodes on the selected device' {
        $scans = @(Read-LiveLogTrace $diskTrace | Where-Object { $_ -match '^inodes [0-9]+ 22 /data archive device=259:0$' })
        if ($scans.Count -eq 3) { $scans[-1].Split(' ')[1] }
    }
    Invoke-DiskAction 'Stop disk scan'
    $null = Wait-Until 'the rescan channel closes' {
        (Find-Element 'Disk scan stopped') -and ((Read-LiveLogTrace $trace) -contains "close $held")
    }
    $null = Control @('focus-pane','--pane',"$peer")
    Wait-Focus $peer
    $null = Wait-Until 'the sibling keeps the stopped scan' { Find-Element 'Disk scan stopped' }
    Invoke-DiskAction 'Mounts'
    Wait-DeviceMounts
    Invoke-DiskAction 'Back to Disk I/O'
    Set-NativeExpansion 'Disk I/O' $false

    # The same mount reached through Disk has no device constraint.
    [IO.File]::WriteAllText($diskMode, 'sample')
    Set-NativeExpansion 'Disk' $true
    Invoke-DiskAction 'Scan disk /data archive'
    $null = Wait-Until 'the completed mount scan before the pane switch' { Find-Element 'Scan directory logs' $button }
    $null = Control @('focus-pane','--pane',"$first")
    Wait-Focus $first
    Invoke-DiskAction 'Scan directory logs'
    Wait-ChildScan
    Invoke-DiskAction 'Largest files'
    Wait-Files
    Invoke-DiskAction 'Space'
    Wait-ChildScan
    Invoke-DiskAction 'Inodes'
    Wait-InodeChild
    Invoke-DiskAction 'Space'
    Wait-ChildScan
    $null = Control @('focus-pane','--pane',"$peer")
    Wait-Focus $peer
    Wait-ChildScan
    $other = (Control @('open','--profile','palette-ssh','--activate')).pane
    $null = Control @('wait-ssh-connected','--pane',"$other",'--timeout','15')
    Wait-Focus $other
    Set-NativeExpansion 'Disk' $true
    $null = Wait-Until 'an independent login starts at its own mount list' {
        (Find-Element 'Scan disk /data archive' $button) -and (Find-Element 'Scan disk /net' $button) -and
            !(Find-Element '/data archive/logs') -and !(Find-Element 'Scan directory old' $button)
    }
    $paths = @(Read-LiveLogTrace $diskTrace | ForEach-Object { $_ -replace '^(scan |files |inodes )([0-9]+) 22 ', '$1' -replace '^scan ', '' })
    $root = '/data archive device=259:0'
    $expected = @($root, '/data archive/logs device=259:0', 'files /data archive/logs device=259:0',
        $root, "inodes $root", 'inodes /data archive/logs device=259:0', 'files /data archive/logs device=259:0',
        "inodes $root", "inodes $root", '/data archive', '/data archive/logs', 'files /data archive/logs',
        'inodes /data archive/logs', '/data archive/logs')
    if (($paths -join '|') -cne ($expected -join '|')) { throw "Unexpected scans: $paths" }
} finally {
    Close-FixtureApp $app
}
