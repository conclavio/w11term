#Requires -Version 5.1
<#
.SYNOPSIS
Checks the Windows SSH Health UI against a disposable process on a real Linux host.
.DESCRIPTION
Use Windows PowerShell on an unlocked desktop. The process checks run a bounded
Python worker over a second SSH login. The host must already be trusted and
the identity must work without prompting.
.PARAMETER InspectOnly
Inspect the disposable worker's arguments and working directory. Print $PWD
in the two new test shells to check where they started.
With a ui-smoke build, W11TERM_TEST_COPY_FILE enables isolated copy checks.
.PARAMETER RankingOnly
Check Back from Files through process details to Top CPU processes. The
disposable worker performs short sums between 150 ms waits for at most
45 seconds. Use a host where about 20% of one core can reach the top ten.
.PARAMETER KeepSampling
With RankingOnly, leave sampling on. Verify that Back restores the ranking
and that samples continue after the selected worker becomes idle.
.PARAMETER FilesOnly
Check folder navigation using just SFTP, with no worker or separate SSH login.
With a ui-smoke build, set W11TERM_TEST_COPY_FILE to a fresh disposable
file path to check shell copies without using the Windows clipboard.
The batch selection check requires regular files /usr/bin/bash and /usr/bin/gzip.
.PARAMETER SharedJournal
Check a completed five-minute system journal across two shells on one
connection and a separate login to the same account. Check the local event
time and open the surrounding seven seconds. Requires recent timestamped system journal
entries and a second shell channel.
.PARAMETER IntervalJournal
Record two SSH Health samples five seconds apart, open the saved history
and check the automatic jump to the latest sample in the system journal.
Requires a recent timestamped entry on the host.
.PARAMETER ServiceUnit
Inspect a specific systemd service and check its journal or directory.
This mode does not launch a worker or change the service.
.PARAMETER ServiceDirectory
The absolute WorkingDirectory expected for ServiceUnit on the SSH host.
.PARAMETER ServiceJournal
Check Recent or Invocation, or check the five-minute service journal at
Start or Exit using the reported timestamp. Start and Exit also compare a
temporary CLI capture against the UI. The test does not print the log.
.PARAMETER ServiceUser
Optionally check the configured User for the selected systemd service.
.PARAMETER ServiceResources
Check an active service on a host with peak memory and effective task and memory limits.
.PARAMETER ServiceStatus
Require a nonempty service message, without printing its contents.
.PARAMETER ServiceProcessId
Also open this service directly from one of its running processes and return to the PID filter.
.PARAMETER LogPath
With FilesOnly, also check mouse history and moving a paused SFTP log to a
separate reader using a readable text file of at least 70 lines. This test
does not print its contents or modify the file.
.PARAMETER LogRequestId
For a test log containing the same ID on exactly two lines, including a
request_id field on line 70, check that clicking it finds both entries and
Back restores line 70. Use a synthetic ID, since this is a command argument.
.PARAMETER LogInterval
Expected positive seconds from the earlier matching entry to line 70, as
displayed without trailing fractional zeros. Both must have leading timestamps.
#>
[CmdletBinding()]
param(
    [Parameter(Mandatory)][string]$BinaryDirectory,
    [Parameter(Mandatory)][ValidatePattern('^[a-zA-Z0-9][a-zA-Z0-9.-]*$')][string]$Server,
    [Parameter(Mandatory)][ValidatePattern('^[a-zA-Z0-9_][a-zA-Z0-9_.+-]*$')][string]$User,
    [Parameter(Mandatory)][string]$Identity,
    [ValidateRange(1,65535)][int]$Port = 22,
    [switch]$FilesOnly,
    [switch]$InspectOnly,
    [switch]$RankingOnly,
    [switch]$KeepSampling,
    [switch]$SharedJournal,
    [switch]$IntervalJournal,
    [ValidatePattern('^[a-zA-Z0-9_.@:-]+\.service$')][string]$ServiceUnit,
    [ValidateSet('Recent','Invocation','Start','Exit')][string]$ServiceJournal,
    [ValidatePattern('^/[^\r\n]*$')][string]$ServiceDirectory,
    [ValidatePattern('^[^\r\n]+$')][string]$ServiceUser,
    [switch]$ServiceResources,
    [switch]$ServiceStatus,
    [ValidateRange(1,2147483647)][int]$ServiceProcessId,
    [ValidatePattern('^/[^\r\n]+$')][string]$LogPath,
    [ValidatePattern('^[A-Za-z0-9][A-Za-z0-9_.-]{2,126}[A-Za-z0-9]$')][string]$LogRequestId,
    [ValidatePattern('^\d+(\.\d{1,9})?$')][string]$LogInterval
)
$ErrorActionPreference = 'Stop'
if ([bool]$ServiceUnit -ne [bool]($ServiceDirectory -or $ServiceJournal)) {
    throw 'Specify ServiceUnit with ServiceDirectory or ServiceJournal.'
}
if (!$ServiceDirectory -and ($ServiceUser -or $ServiceProcessId -or $ServiceResources)) {
    throw 'ServiceUser, ServiceProcessId and ServiceResources require ServiceDirectory.'
}
if ($ServiceStatus -and !$ServiceUnit) { throw 'ServiceStatus requires ServiceUnit.' }
if ($KeepSampling -and !$RankingOnly) { throw 'KeepSampling requires RankingOnly.' }
if (@($FilesOnly, $InspectOnly, $RankingOnly, $ServiceUnit, $SharedJournal, $IntervalJournal | Where-Object { $_ }).Count -gt 1) {
    throw 'Choose only one of FilesOnly, InspectOnly, RankingOnly, ServiceUnit, SharedJournal and IntervalJournal.'
}
if ($LogRequestId -and (!$FilesOnly -or !$LogPath)) {
    throw 'LogRequestId requires FilesOnly and LogPath.'
}
if ($LogInterval -and !$LogRequestId) { throw 'LogInterval requires LogRequestId.' }
$principal = [Security.Principal.WindowsPrincipal]::new([Security.Principal.WindowsIdentity]::GetCurrent())
if ($principal.IsInRole([Security.Principal.WindowsBuiltInRole]::Administrator)) {
    throw 'Run from unelevated Windows PowerShell to use the same known_hosts for both connections.'
}
$key = (Resolve-Path -LiteralPath $Identity).ProviderPath
$binary = (Resolve-Path -LiteralPath $BinaryDirectory).ProviderPath
$Gui = Join-Path $binary 'w11term.exe'
$Cli = Join-Path $binary 'w11term-cli.exe'
if (![IO.File]::Exists($key) -or ![IO.File]::Exists($Gui) -or ![IO.File]::Exists($Cli)) {
    throw 'Provide a private key and a directory containing both Windows binaries.'
}

function Start-MemoryWorker {
    # A read gates each transition. A disconnected client closes stdin and
    # timeout also bounds the worker's lifetime if a network failure intervenes.
    $python = @(
        'import mmap,os,subprocess,sys,threading'
        # Use a predictable, readable directory without touching the account home
        # or creating test files on the host. Typically /usr with a bin/ entry.
        'prefix,folder=os.path.split(os.path.dirname(os.path.realpath(sys.executable)))'
        'os.chdir(prefix)'
        'print(os.getpid())'
        'print(os.getcwd())'
        'print(folder)'
        'print(os.path.basename(os.path.realpath(sys.executable)))'
    ) -join ';'
    $activity = @(
        'sys.stdin.readline() or sys.exit(0)'
        'region=mmap.mmap(-1, 8*1024**2)'
        'region[::4096]=bytes([1])*2048'
        'print(1)'
        'sys.stdin.readline() or sys.exit(0)'
        'region.close()'
        'print(2)'
        'sys.stdin.readline() or sys.exit(0)'
        'helper=subprocess.Popen([sys.executable],stdin=subprocess.PIPE)'
        'print(helper.pid)'
        'sys.stdin.readline()'
        'helper.stdin.close()'
        'print(helper.wait())'
        'sys.stdin.readline() or sys.exit(0)'
        'threading.Thread(target=threading.Event().wait, daemon=True).start()'
        'print(3)'
        'sys.stdin.readline()'
    ) -join ';'
    if ($RankingOnly) {
        $activity = @(
            'import select,time'
            'until=time.monotonic()+45'
            'while time.monotonic()<until and not select.select([sys.stdin], [], [], 0.15)[0]:'
            '    stop=time.monotonic()+0.04'
            '    while time.monotonic()<stop: sum(range(10000))'
            'if sys.stdin.readline(): sys.stdin.readline()'
        ) -join "`n"
    }
    $python += ';' + $activity
    $start = [Diagnostics.ProcessStartInfo]::new()
    $start.FileName = (Get-Command ssh.exe -CommandType Application | Select-Object -First 1).Source
    $examples = if ($InspectOnly) { " 'two words' '' /etc/services --demo=one --demo=two" } else { '' }
    $start.Arguments = '-F none -T -o BatchMode=yes -o IdentitiesOnly=yes -o StrictHostKeyChecking=yes ' +
        '-o ConnectTimeout=10 -i "' + $key + '" -p ' + $Port + ' -l ' + $User + ' ' + $Server +
        ' "timeout 180 python3 -u -c ''' + $python + '''' + $examples + '"'
    $start.UseShellExecute = $false
    $start.CreateNoWindow = $true
    $start.RedirectStandardInput = $true
    $start.RedirectStandardOutput = $true
    [Diagnostics.Process]::Start($start)
}

function Read-WorkerLine {
    $line = $child.StandardOutput.ReadLineAsync()
    if (!$line.Wait(20000) -or $null -eq $line.Result) {
        throw 'The test worker did not respond. Check OpenSSH authentication, timeout and python3.'
    }
    $line.Result
}

function Wait-ProcessLabel([string]$Description, [string]$Pattern) {
    $null = Wait-Until $Description {
        # A sample can replace the WinUI provider during FindAll.
        try {
            $tree = [System.Windows.Automation.AutomationElement]::FromHandle($window)
            $tree.FindAll([System.Windows.Automation.TreeScope]::Descendants,
                [System.Windows.Automation.Condition]::TrueCondition) |
                Where-Object { $_.Current.Name -cmatch $Pattern } | Select-Object -First 1
        } catch {
            if (!(Test-RetiredNativeProvider $_)) { throw }
        }
    } 25
}

function Invoke-HealthButton([string]$Name) {
    Invoke-Button (Wait-Until $Name {
        try {
            $element = Find-Element $Name $button
            if ($element -and $element.Current.IsEnabled) { $element }
        } catch {
            if (!(Test-RetiredNativeProvider $_)) { throw }
        }
    })
}

function Set-WorkerFilter([string]$Query, [bool]$Expected) {
    $null = Wait-Until "the process list to apply '$Query'" {
        $field = Find-Element 'Filter processes' ([System.Windows.Automation.ControlType]::Edit)
        if (!$field) { return }
        $entry = $field.GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern)
        if ($entry.Current.Value -cne $Query) {
            $entry.SetValue($Query)
            return
        }
        [bool](Find-Element "Inspect PID $worker" $button) -eq $Expected
    } 25
}

function Assert-LiveJournalPosition([DateTimeOffset]$EventTime, [string]$Description) {
    $shown = Read-DisplayedHealthLog $window
    if ($shown) {
        $null = Wait-Until 'the selected journal entry and its offset from the original event' {
            foreach ($row in [regex]::Matches($shown, '(?m)^\s*(\d+)  (\d{4}-\d\d-\d\d[T ]\d\d:\d\d:\d\d(?:Z|[+-]\d\d:?\d\d))\s')) {
                if (!(Find-Element "Showing line $($row.Groups[1].Value)")) { continue }
                $seconds = ([DateTimeOffset]::Parse($row.Groups[2].Value, [Globalization.CultureInfo]::InvariantCulture) - $EventTime).TotalSeconds
                $offset = if ($seconds -eq 0) { 'At event time' }
                    elseif ($seconds -lt 0) { "$(-$seconds) s before event" }
                    else { "$seconds s after event" }
                return (Find-Element $offset)
            }
        }
        Write-Output "Verified position and offset in $Description."
    }
}

function Test-LiveServiceJournal {
    if ($ServiceJournal -in 'Start','Exit') {
        $field = if ($ServiceJournal -eq 'Start') { 'Last started' } else { 'Last exited' }
        $dot = " $([char]0xb7) "
        $stamp = Wait-Until "the service reports $field" {
            $prefix = "$field$dot"
            foreach ($line in ((Get-ServiceDetails 'runtime') -split '\r?\n')) {
                if ($line -and $line.StartsWith($prefix)) { return $line.Substring($prefix.Length) }
            }
        } 25
        $format = 'yyyy-MM-dd HH:mm:ss zzz'
        $culture = [Globalization.CultureInfo]::InvariantCulture
        $time = [DateTimeOffset]::ParseExact($stamp, $format, $culture)
        $from = $time.AddSeconds(-150).ToLocalTime().ToString($format, $culture)
        $rangeEnd = $time.AddSeconds(150).ToLocalTime().ToString($format, $culture)
        $trigger = 'Logs around service events'
        $seek = @{ scroll = $null }
        $reveal = { Move-NativeControlIntoView (Find-Element $trigger $button) $seek -HalfPage }
        $choice = 'Service journal around last ' + $ServiceJournal.ToLowerInvariant()
        Invoke-Button (Get-NativeMenuAction $trigger $choice -Reveal $reveal -VisibleItem)
        $null = Wait-Until 'the exact local range and selected service journal' {
            (Find-Element "From $from${dot}Before $rangeEnd") -and (Find-Element 'Back to service details' $button) -and
                !(Find-Element 'Inspect service' $button) -and ((Find-Element 'Service journal') -or
                    (Find-Element 'No journal entries available for this service'))
        } 40
        Assert-LiveJournalPosition $time 'the original service journal'
        Invoke-HealthButton ('Time range' + [char]0x2026)
        Select-NativeComboItem 'Log range preset' ('Around a timestamp' + [char]0x2026) -Close
        $pattern = [System.Windows.Automation.ValuePattern]::Pattern
        $eventField = Wait-Until 'event time' { Find-Element 'Log event time' }
        $eventField.GetCurrentPattern($pattern).SetValue($stamp)
        $duration = Wait-Until 'total duration' { Find-Element 'Log window duration' }
        $duration.GetCurrentPattern($pattern).SetValue('7s')
        Invoke-HealthButton 'Load range'
        $shortFrom = $time.AddSeconds(-3).ToLocalTime().ToString($format, $culture)
        $shortEnd = $time.AddSeconds(4).ToLocalTime().ToString($format, $culture)
        $null = Wait-Until 'a seven-second window around the same service event' {
            (Find-Element "From $shortFrom${dot}Before $shortEnd") -and (Find-Element 'Back to service details' $button)
        } 40
        Write-Output 'Verified seven-second range in the SSH journal editor.'
        $other = 'Other journals for this time window'
        $seek = @{ scroll = $null }
        $reveal = { Move-NativeControlIntoView (Find-Element $other $button) $seek -HalfPage }
        $kind = if ($ServiceJournal -eq 'Start') { 'System' } else { 'Kernel' }
        Invoke-Button (Get-NativeMenuAction $other "$kind journal" -Reveal $reveal -VisibleItem)
        $null = Wait-Until "$kind journal for the same seven seconds" {
            $refresh = Find-Element ("Refresh " + $kind.ToLowerInvariant() + ' journal') $button
            $refresh -and $refresh.Current.IsEnabled -and (Find-Element 'Back to original log' $button) -and
                (Find-Element "From $shortFrom${dot}Before $shortEnd") -and
                ((Find-Element "$kind journal") -or
                    (Find-Element ("No " + $kind.ToLowerInvariant() + " journal entries available to this SSH account")))
        } 40
        Assert-LiveJournalPosition $time "the related $kind journal"
        Invoke-HealthButton 'Go back in active view'
        $null = Wait-Until 'Back opens the same service log' {
            (Find-Element "From $shortFrom${dot}Before $shortEnd") -and (Find-Element 'Back to service details' $button) -and
                (Find-Element $other $button)
        }
        Write-Output "Verified related $kind journal and return to the event log."
        $earlier = $time.AddSeconds(-10).ToLocalTime().ToString($format, $culture)
        Invoke-HealthButton ('Time range' + [char]0x2026)
        Select-NativeComboItem 'Log range preset' 'Previous time window'
        $null = Wait-Until 'previous journal interval abuts the service event window' {
            Find-Element "From $earlier${dot}Before $shortFrom"
        } 40
        Invoke-HealthButton ('Time range' + [char]0x2026)
        Select-NativeComboItem 'Log range preset' 'Next time window'
        $null = Wait-Until 'the service event window returns after stepping forward' {
            (Find-Element "From $shortFrom${dot}Before $shortEnd") -and (Find-Element 'Back to service details' $button)
        } 40
        Write-Output 'Verified adjacent journal windows and the original event interval.'
        Invoke-HealthButton 'Go back in active view'
        $null = Wait-Until 'Back restores the original service event' {
            $runtime = Get-ServiceDetails 'runtime'
            $runtime -and $runtime.Contains("$field$dot$stamp") -and (Find-Element $ServiceUnit)
        }
        $path = Join-Path $State 'service-event.txt'
        $reply = Control @('ssh-health-log','--pane',"$remote",'--connection-generation',"$generation",
            '--service',$ServiceUnit,'--around',$stamp,'--output-file',$path)
        $reader = [IO.File]::OpenText($path)
        try {
            $header = @(for ($i = 0; $i -lt 8; $i++) {
                $line = $reader.ReadLine()
                if ([string]::IsNullOrEmpty($line)) { break }
                $line
            })
        } finally { $reader.Dispose() }
        $outputFormat = 'yyyy-MM-ddTHH:mm:sszzz'
        $startLabel = $time.AddSeconds(-150).ToLocalTime().ToString($outputFormat, $culture)
        $endLabel = $time.AddSeconds(150).ToLocalTime().ToString($outputFormat, $culture)
        if ($reply.connection_generation -ne $generation -or $reply.pane -ne $remote -or
            $header -cnotcontains "From $startLabel${dot}Before $endLabel") {
            throw 'The CLI service event capture differed from the displayed window'
        }
        Write-Output 'Verified CLI capture against the service journal window.'
        Write-Output "Verified $ServiceJournal journal scope and return to service details."
        return
    }
    $recent = 'Recent service journal'
    $specific = 'Journal for this invocation'
    $scoped = $ServiceJournal -eq 'Invocation'
    $action = if ($scoped) { $specific } else { $recent }
    $other = if ($scoped) { $recent } else { $specific }
    $null = Wait-Until "only the $ServiceJournal journal action" {
        (Find-Element $action $button) -and !(Find-Element $other $button)
    } 25
    Invoke-HealthButton $action
    $null = Wait-Until "the expected $ServiceJournal journal scope" {
        if (!(Find-Element 'Back to service details' $button)) { return }
        $hasId = [bool](Get-NativeTextLabels | Where-Object { $_ -match '^Invocation ID [0-9a-f]{32}$' })
        if ($scoped) {
            return $hasId -and ((Find-Element 'Invocation journal') -or
                (Find-Element 'No journal entries for this service invocation'))
        }
        !$hasId -and !(Find-Element 'Inspect service' $button) -and
            ((Find-Element 'Service journal') -or (Find-Element 'No journal entries available for this service'))
    } 25
    Invoke-HealthButton 'Go back in active view'
    $null = Wait-Until 'Back restores the same inspected service' {
        (Find-Element $ServiceUnit) -and (Find-Element $action $button) -and (Get-ServiceDetails 'runtime')
    }
    Write-Output "Verified $ServiceJournal journal scope and return to service details."
}

function Test-IntervalJournal {
    $window = Wait-InputWindow
    $remote = (Sessions | Where-Object label -eq 'measurement').id
    Wait-Focus $remote
    $generation = (Control @('wait-ssh-connected','--pane',"$remote",'--timeout','30')).connection_generation
    $windowId = ((Control @('list-windows')).windows | Select-Object -First 1).window_id
    $path = Join-Path $State 'sample-history.json'
    $null = Control @('ssh-health-record','--pane',"$remote",'--connection-generation',"$generation",
        '--seconds','5','--output-file',$path)
    $null = Control @('open-diagnostic','--window',"$windowId",'--kind','health-history','--file',$path)
    Set-NativeExpansion 'Inspect interval' $true
    $trigger = 'Logs around sample' + [char]0x2026
    $scroll = @{ scroll = $null }
    $triggerType = $button
    $reveal = {
        $entry = Find-Element $trigger $triggerType
        if ($entry) { Move-NativeControlIntoView $entry $scroll }
    }.GetNewClosure()
    Invoke-Button (Get-NativeMenuAction $trigger 'System journal' -VisibleItem -Reveal $reveal)
    $null = Wait-Until 'a visible system journal entry selected relative to the sample' {
        $labels = Get-NativeTextLabels
        $line = $labels -match '^Showing line \d+$' | Select-Object -First 1
        if ($line -and ($labels -match '^(At sample time|<?[\d.]+ (ms|s) (before|after) sample)$')) {
            $number = $line.Substring('Showing line '.Length)
            (Read-DisplayedHealthLog $window) -match "(?m)^\s*$number  \d{4}-\d\d-\d\d[T ]"
        }
    } 30
    Invoke-HealthButton 'Back to interval'
    $null = Wait-Until 'the sample inspector after Back' { Find-Element $trigger $button }
    Write-Output 'Verified automatic sample positioning in the live system journal and Back to the saved history.'
}

function Test-SharedJournal {
    $window = Wait-InputWindow
    $remote = (Sessions | Where-Object label -eq 'measurement').id
    Wait-Focus $remote
    $generation = (Control @('wait-ssh-connected','--pane',"$remote",'--timeout','30')).connection_generation
    Invoke-NativeMenuAction 'Tab menu' 'SSH Health'
    Invoke-HealthButton 'Systemd services'
    Invoke-HealthButton 'System journal'
    $rangeButton = 'Time range' + [char]0x2026
    Invoke-HealthButton $rangeButton
    $pattern = [System.Windows.Automation.ValuePattern]::Pattern
    $before = [DateTimeOffset]::UtcNow
    $format = 'yyyy-MM-dd HH:mm:ss zzz'
    $culture = [Globalization.CultureInfo]::InvariantCulture
    $startLabel = $before.AddMinutes(-5).ToLocalTime().ToString($format, $culture)
    $endLabel = $before.ToLocalTime().ToString($format, $culture)
    $from = Wait-Until 'journal start field' { Find-Element 'Log range from' }
    $from.GetCurrentPattern($pattern).SetValue($startLabel)
    (Find-Element 'Log range before').GetCurrentPattern($pattern).SetValue($endLabel)
    Invoke-HealthButton 'Load range'
    $label = "From $startLabel $([char]0xb7) Before $endLabel"
    $original = Wait-Until 'a nonempty five-minute journal page' {
        if ((Find-Element $label) -and (Find-Element 'Other journals for this time window' $button)) {
            Read-DisplayedHealthLog $window
        }
    } 40
    $peer = (Control @('open-ssh-shell','--pane',"$remote",'--connection-generation',"$generation",'--axis','columns','--activate')).pane
    $null = Control @('wait-ssh-connected','--pane',"$peer",'--timeout','25')
    foreach ($pane in $peer,$remote) {
        if ($pane -eq $remote) { $null = Control @('focus-pane','--pane',"$remote") }
        Wait-Focus $pane
        $null = Wait-Until 'same journal content, window and inactive follow control on the focused pane' {
            $follow = Find-Element 'Follow log' $button
            $follow -and !$follow.Current.IsEnabled -and (Find-Element $label) -and
                (Read-DisplayedHealthLog $window) -ceq $original
        }
    }
    $row = [regex]::Match($original, '(?m)^\s*(\d+)  (\d{4}-\d\d-\d\d[T ]\d\d:\d\d:\d\d(?:Z|[+-]\d\d:?\d\d))\s')
    if (!$row.Success) { throw 'No timestamped system journal row to highlight.' }
    $number = $row.Groups[1].Value
    $eventTime = [DateTimeOffset]::Parse($row.Groups[2].Value, $culture).ToLocalTime().ToString($format, $culture)
    (Find-Element 'Log line number').GetCurrentPattern($pattern).SetValue($number)
    Invoke-HealthButton 'Go to line'
    $null = Wait-Until 'highlighted journal row' { Find-Element "Showing line $number" }
    Invoke-HealthButton $rangeButton
    Select-NativeComboItem 'Log range preset' ('Around a timestamp' + [char]0x2026) -Close
    $null = Wait-Until 'the highlighted journal time with the Windows offset' {
        $field = Find-Element 'Log event time'
        $field -and $field.GetCurrentPattern($pattern).Current.Value -ceq $eventTime
    }
    Invoke-HealthButton 'Cancel'
    $null = Wait-Until 'the same selection after cancel' {
        (Find-Element $label) -and (Find-Element "Showing line $number")
    }
    Write-Output 'Verified selected journal time in Windows local time and cancellation.'
    Invoke-HealthButton $rangeButton
    Select-NativeComboItem 'Log range preset' ('Around a timestamp' + [char]0x2026) -Close
    $duration = Wait-Until 'event window width' { Find-Element 'Log window duration' }
    $duration.GetCurrentPattern($pattern).SetValue('7s')
    Invoke-HealthButton 'Load range'
    $at = [DateTimeOffset]::ParseExact($eventTime, $format, $culture)
    $start = $at.AddSeconds(-3).ToLocalTime().ToString($format, $culture)
    $end = $at.AddSeconds(4).ToLocalTime().ToString($format, $culture)
    $null = Wait-Until 'the closest entry is highlighted in the new journal window' {
        if (!(Find-Element "From $start $([char]0xb7) Before $end")) { return $false }
        $shown = Read-DisplayedHealthLog $window
        foreach ($match in [regex]::Matches($shown, '(?m)^\s*(\d+)  ' + [regex]::Escape($row.Groups[2].Value) + '\s')) {
            if (Find-Element "Showing line $($match.Groups[1].Value)") { return $true }
        }
        $false
    } 40
    Write-Output 'Verified the selected instant is highlighted in a new seven-second journal window.'
    $other = (Control @('open','--profile','measurement','--activate')).pane
    $null = Control @('wait-ssh-connected','--pane',"$other",'--timeout','25')
    Wait-Focus $other
    $null = Wait-Until 'separate login opens the service list without prior log content' {
        (Find-Element 'Filter systemd services') -and !(Find-Element $rangeButton $button) -and
            !(Read-DisplayedHealthLog $window)
    }
    Write-Output 'Verified historical journal across sibling shells and isolation on a new login.'
}

function Test-LiveService {
    $window = Wait-InputWindow
    $remote = (Sessions | Where-Object label -eq 'measurement').id
    Wait-Focus $remote
    $generation = (Control @('wait-ssh-connected','--pane',"$remote",'--timeout','30')).connection_generation
    Invoke-NativeMenuAction 'Tab menu' 'SSH Health'
    Invoke-HealthButton 'Systemd services'
    $edit = [System.Windows.Automation.ControlType]::Edit
    $value = [System.Windows.Automation.ValuePattern]::Pattern
    $box = Wait-Until 'service filter' { Find-Element 'Filter systemd services' $edit } 25
    $box.GetCurrentPattern($value).SetValue($ServiceUnit)
    Invoke-HealthButton "Inspect service $ServiceUnit"
    if ($ServiceStatus) {
        $prefix = "Service message $([char]0xb7) "
        $null = Wait-Until 'the service reports its own status' {
            (Get-ServiceDetails 'runtime') -split '\r?\n' | Where-Object {
                $_ -and $_.StartsWith($prefix) -and $_.Length -gt $prefix.Length
            }
        } 25
        Write-Output 'Verified service-supplied status in Runtime.'
    }
    if ($ServiceJournal) {
        Test-LiveServiceJournal
        if (!$ServiceDirectory) { return }
    }
    $action = 'Open configured working directory in Files'
    $null = Wait-Until 'service reports the expected working directory' {
        (Find-Element $ServiceDirectory) -and (Find-Element $action $button)
    } 25
    if ($ServiceUser) {
        $null = Wait-Until 'service configuration shows the expected service user' {
            $config = Get-ServiceDetails 'configuration'
            $config -and ($config.Split([char]10) -ccontains "Service user $([char]0xb7) $ServiceUser")
        }
        Write-Output 'Verified service user in Configuration.'
    }
    if ($ServiceResources) {
        $null = Wait-Until 'peak memory and effective limits for memory and tasks' {
            $usage = Get-ServiceDetails 'resources'
            $dot = " $([char]0xb7) "
            $usage -and $usage.Contains("Peak memory${dot}") -and
                $usage -match "(?m)^Memory${dot}.+ / .+ effective max${dot}<?[0-9]+%" -and
                $usage -match "(?m)^Tasks${dot}[0-9]+ / [0-9]+ effective max${dot}<?[0-9]+%"
        }
        Write-Output 'Verified peak memory and effective service limits.'
    }
    Invoke-HealthButton $action
    $null = Wait-Until 'SFTP shows the configured service folder' {
        (Find-Element 'Close files' $button) -and (Find-Element $ServiceDirectory) -and !(Find-Element $action $button)
    } 25
    Invoke-HealthButton 'Go back in active view'
    $null = Wait-Until 'Back restores the configured directory in service details' {
        (Find-Element $action $button -Visible) -and (Find-Element $ServiceDirectory) -and
            !(Find-Element 'Close files' $button)
    } 25
    $source = Sessions | Where-Object id -eq $remote
    Invoke-NativeMenuAction 'Open shell in configured working directory' 'Split below source pane'
    $child = Wait-DirectoryChild $source 2 'below'
    Assert-LiveShellDirectory $child.id $ServiceDirectory
    $null = Control @('close-pane','--pane',"$($child.id)")
    Wait-Focus $remote
    Invoke-HealthButton 'Go back in active view'
    $null = Wait-Until 'Back restores the service list filter' {
        $box = Find-Element 'Filter systemd services' $edit
        $box -and $box.GetCurrentPattern($value).Current.Value -ceq $ServiceUnit -and
            (Find-Element "Inspect service $ServiceUnit" $button)
    } 25
    Write-Output 'Verified configured service working directory, SFTP listing, shell PWD and both Back steps.'
    if ($ServiceProcessId) {
        $worker = "$ServiceProcessId"
        Invoke-HealthButton 'Processes'
        Set-WorkerFilter $worker $true
        Invoke-HealthButton "Inspect PID $worker"
        Invoke-HealthButton 'Inspect owning service'
        $null = Wait-Until 'systemd reports the expected owner directly from process details' {
            (Find-Element "From PID $worker") -and (Find-Element $ServiceUnit) -and
                (Find-Element $action $button) -and !(Find-Element 'Service journal')
        } 25
        Invoke-HealthButton $action
        $null = Wait-Until 'the owning service opens its configured folder' {
            (Find-Element 'Close files' $button) -and (Find-Element $ServiceDirectory)
        } 25
        Invoke-HealthButton 'Go back in active view'
        $null = Wait-Until 'Back restores the process service directory' {
            (Find-Element "From PID $worker") -and (Find-Element $action $button -Visible)
        }
        Invoke-HealthButton 'Go back in active view'
        $null = Wait-Until 'Back to the owning process' {
            (Find-Element 'Inspect owning service' $button) -and ((Get-NativeTextLabels) -match "PID $worker$")
        }
        Invoke-HealthButton 'Go back in active view'
        $null = Wait-Until 'Back to the same process filter' {
            $box = Find-Element 'Filter processes' $edit
            $box -and $box.GetCurrentPattern($value).Current.Value -ceq $worker -and
                (Find-Element "Inspect PID $worker" $button)
        }
        Write-Output 'Verified direct service inspection from a live PID, Files and the full Back path.'
    }
}

function Test-LiveFolderHistory {
    $window = Wait-InputWindow
    $remote = (Sessions | Where-Object label -eq 'measurement').id
    Wait-Focus $remote
    $null = Control @('wait-ssh-connected','--pane',"$remote",'--timeout','30')
    $edit = [System.Windows.Automation.ControlType]::Edit
    $value = [System.Windows.Automation.ValuePattern]::Pattern
    $filterButton = 'Filter filenames' + [char]0x2026
    Run-Palette 'SFTP files'
    Invoke-HealthButton ('Go to folder' + [char]0x2026)
    $field = Wait-Until 'remote folder prompt' { Find-Element 'Remote folder path' $edit }
    $field.GetCurrentPattern($value).SetValue('/usr/bin')
    Invoke-HealthButton 'Open'
    $null = Wait-Until 'Linux binary folder' { Find-Element '/usr/bin' } 25
    Invoke-HealthButton $filterButton
    $field = Wait-Until 'filename filter' { Find-Element 'Filter filenames' $edit }
    $field.GetCurrentPattern($value).SetValue('true')
    $null = Wait-Until 'filtered binary' { Find-Element 'true' $button }
    Invoke-HealthButton 'Done'
    Invoke-HealthButton 'true'
    if ($env:W11TERM_TEST_COPY_FILE) {
        Invoke-NativeMenuAction 'Folder navigation' 'Current folder' -Submenu 'Copy for shell'
        $null = Wait-Until 'copy the canonical remote folder' { (Read-ClipboardFixture) -ceq '/usr/bin' }
        Invoke-NativeMenuAction 'Folder navigation' 'Selected entry' -Submenu 'Copy for shell'
        $null = Wait-Until 'copy the selected remote file' { (Read-ClipboardFixture) -ceq '/usr/bin/true' }
        Write-Output 'Verified shell copies of a remote directory and its selected file.'
    }
    $dot = ' ' + [char]0xb7 + ' '
    Invoke-NativeMenuAction 'Folder navigation' ('Up 2' + $dot + '/')
    $null = Wait-Until 'jump from /usr/bin directly to root and select usr' {
        (Find-Element '/') -and (Find-Element 'usr/' $button) -and
            (Find-Element 'Open folder' $button).Current.IsEnabled -and (Find-Element 'Folder navigation' $button)
    } 25
    Send-NavigationButton Back
    $null = Wait-Until 'one Back from root restores the filtered selection under /usr/bin' {
        (Find-Element '/usr/bin') -and (Find-Element 'true' $button) -and
            (Find-Element 'Selected entry actions' $button).Current.IsEnabled
    } 25
    Write-Output 'Verified jumping directly to a remote ancestor and returning to the selected file.'
    Invoke-HealthButton 'Up'
    $null = Wait-Until 'unfiltered parent folder' { (Find-Element '/usr') -and (Find-Element 'bin/' $button) } 25
    $null = Wait-Until 'Up selects the bin folder automatically' { (Find-Element 'Open folder' $button).Current.IsEnabled }
    Send-NavigationButton Back
    $null = Wait-Until 'Back restores the filtered binary and selection' {
        (Find-Element '/usr/bin') -and (Find-Element 'true' $button) -and
            (Find-Element 'Selected entry actions' $button).Current.IsEnabled
    } 25
    Invoke-HealthButton $filterButton
    $field = Wait-Until 'restored filename filter' { Find-Element 'Filter filenames' $edit }
    if ($field.GetCurrentPattern($value).Current.Value -cne 'true') { throw 'Lost filename filter' }
    Invoke-HealthButton 'Done'
    $null = Wait-Until 'folder navigation after filter editing' {
        !(Find-Element 'Filter filenames' $edit) -and (Find-Element 'Forward' $button).Current.IsEnabled
    }
    Send-NavigationButton Forward
    $null = Wait-Until 'Forward restores the selected folder' {
        (Find-Element '/usr') -and (Find-Element 'bin/' $button) -and
            (Find-Element 'Open folder' $button).Current.IsEnabled
    } 25
    Invoke-HealthButton 'Open folder'
    $null = Wait-Until 'the restored selection opens the original directory' { Find-Element '/usr/bin' } 25
    Invoke-NativeMenuAction 'Folder navigation' ('Back 2' + $dot + '/usr/bin' + $dot + 'Filter true') -Submenu 'Back history'
    $null = Wait-Until 'earlier visit to the same folder with its own filter and selection' {
        (Find-Element 'Forward' $button).Current.IsEnabled -and (Find-Element 'true' $button) -and
            (Find-Element 'Selected entry actions' $button).Current.IsEnabled
    } 25
    Invoke-NativeMenuAction 'Folder navigation' ('Forward 2' + $dot + '/usr/bin') -Submenu 'Forward history'
    $null = Wait-Until 'return to the new unfiltered visit without a selection' {
        (Find-Element '/usr/bin') -and !(Find-Element 'Forward' $button).Current.IsEnabled -and
            !(Find-Element 'Selected entry actions' $button).Current.IsEnabled
    } 25
    Write-Output 'Verified distinct folder history visits to the same remote path.'
    if ($env:W11TERM_TEST_COPY_FILE) {
        Invoke-HealthButton ('Select entries' + [char]0x2026)
        # Coreutils names such as true can be symlinks, which are deliberately
        # unavailable for batch transfers. Select in reverse display order.
        foreach ($name in 'gzip','bash') {
            Invoke-HealthButton $filterButton
            $field = Wait-Until 'edit the filter while selecting' { Find-Element 'Filter filenames' $edit }
            $field.GetCurrentPattern($value).SetValue($name)
            $null = Wait-CheckBox "Mark $name" ([System.Windows.Automation.ToggleState]::Off)
            Invoke-HealthButton 'Done'
            (Wait-CheckBox "Mark $name" ([System.Windows.Automation.ToggleState]::Off)).Toggle()
            $null = Wait-CheckBox "Mark $name" ([System.Windows.Automation.ToggleState]::On)
        }
        Invoke-NativeMenuAction 'Folder navigation' 'Marked entries (2)' -Submenu 'Copy for shell'
        $null = Wait-Until 'both marks copied in listing order across filters' {
            (Read-ClipboardFixture) -ceq '/usr/bin/bash /usr/bin/gzip'
        }
        Invoke-HealthButton 'Exit selection'
        Write-Output 'Verified shell arguments across two remote filename filters.'
    }
    if ($LogPath) {
        Invoke-HealthButton 'Close files'
        $null = Wait-Until 'Files closes before opening a log by path' { !(Find-Element 'Close files' $button) }
        Run-Palette ('Open SFTP log' + [char]0x2026)
        $field = Wait-Until 'remote log path' { Find-Element 'Remote log path' $edit }
        $field.GetCurrentPattern($value).SetValue($LogPath)
        Invoke-HealthButton 'Open log'
        foreach ($line in 2, 70) {
            $field = Wait-Until 'log line number editor' {
                $box = Find-Element 'Log line number' $edit
                if ($box -and $box.Current.IsEnabled) { $box }
            } 25
            $field.GetCurrentPattern($value).SetValue("$line")
            Invoke-HealthButton 'Go to line'
            $null = Wait-Until "selected line $line" { Find-Element "Showing line $line" }
        }
        Send-NavigationButton Back
        $null = Wait-Until 'mouse Back to line 2' { Find-Element 'Showing line 2' }
        Send-NavigationButton Forward
        $null = Wait-Until 'mouse Forward to line 70' { Find-Element 'Showing line 70' }
        . (Join-Path $PSScriptRoot '../tests/support/log-snapshot.ps1')
        Invoke-HealthButton 'Move to window'
        $reader = Wait-LogSnapshot 'SFTP' '70  '
        try {
            $readerWindow = [IntPtr]$reader.Current.NativeWindowHandle
            Invoke-Button (Wait-Until 'the SFTP source line number is actionable' { Find-ReaderItem '70' })
            $null = Wait-Until 'line 70 opens directly from the SFTP snapshot' {
                (Find-ReaderItem 'Back to log') -and (Find-ReaderItem 'Line 70')
            }
            if ($LogRequestId) {
                if ($LogInterval) {
                    Invoke-Button (Wait-Until 'measure time from line 70' { Find-ReaderItem 'Measure from this entry' })
                    $null = Wait-Until 'show the time reference on the SFTP snapshot' { Find-ReaderItem 'Clear time reference' }
                    Invoke-Button (Wait-Until 'reopen the reference line to find its ID' { Find-ReaderItem '70' })
                }
                Invoke-Button (Wait-Until 'request ID link on line 70' { Find-ReaderItem $LogRequestId })
                $null = Wait-Until 'the ID finds both matching lines in the captured log' {
                    $query = Find-ReaderItem 'Filter log snapshot'
                    $query -and $query.GetCurrentPattern($value).Current.Value -ceq $LogRequestId -and
                        (Find-ReaderItem ('Matches 1' + [char]0x2013 + '2 of 2')) -and
                        [regex]::Matches((Read-DisplayedHealthLog $readerWindow), [regex]::Escape($LogRequestId)).Count -eq 2
                }
                if ($LogInterval) {
                    $null = Wait-Until 'both time offsets on the filtered lines' {
                        $body = Read-DisplayedHealthLog $readerWindow
                        $body -like "*$([char]0x2212)$LogInterval s*" -and $body -match '\s0 s\s'
                    }
                    Write-Output 'Verified elapsed time between the two SFTP request ID matches.'
                }
                Send-NavigationButton Back -Target $readerWindow
                $null = Wait-Until 'return to the original entry after an ID search' {
                    (Find-ReaderItem 'Back to log') -and (Find-ReaderItem 'Line 70') -and (Find-ReaderItem $LogRequestId)
                }
                Write-Output 'Verified the SFTP request ID search and Back to the original entry.'
            }
            Send-NavigationButton Back -Target $readerWindow
            $null = Wait-Until 'Back restores the SFTP snapshot before a jump' {
                (Find-ReaderItem 'Log line number or timestamp') -and (Find-ReaderItem '70')
            }
            $jump = Find-ReaderItem 'Log line number or timestamp'
            $jump.GetCurrentPattern($value).SetValue('2')
            Invoke-Button (Wait-Until 'line navigation in the detached local snapshot' {
                $go = Find-ReaderItem 'Go to line'
                if ($go -and $go.Current.IsEnabled) { $go }
            })
            $null = Wait-Until 'the reader can navigate to line 2' {
                (Read-DisplayedHealthLog $readerWindow) -match '(?<!\d)2  ' -and
                    (Find-ReaderItem 'Back to previous log location').Current.IsEnabled
            }
            Invoke-Button (Wait-Until 'inspect the highlighted SFTP line' { Find-ReaderItem 'View full entry' })
            $null = Wait-Until 'line 2 is open in the full entry view' {
                (Find-ReaderItem 'Back to log') -and (Find-ReaderItem 'Line 2')
            }
            Send-NavigationButton Back -Target $readerWindow
            $null = Wait-Until 'the full entry returns to the same log location' {
                (Find-ReaderItem 'View full entry') -and (Find-ReaderItem 'Back to previous log location').Current.IsEnabled
            }
            Send-NavigationButton Back -Target $readerWindow
            $null = Wait-Until 'reader Back restores the SFTP page containing line 70' {
                (Read-DisplayedHealthLog $readerWindow) -match '(?<!\d)70  ' -and
                    (Find-ReaderItem 'Forward to next log location').Current.IsEnabled
            }
        } finally {
            $reader.GetCurrentPattern([System.Windows.Automation.WindowPattern]::Pattern).Close()
        }
        $null = Wait-Until 'leave the log in the Files drawer' {
            (Find-Element 'Close files' $button) -and !(Find-Element 'Close log' $button)
        }
        Write-Output 'Verified SFTP log history between lines 2 and 70 before and after moving to a separate reader.'
    }
    Write-Output 'Verified SFTP navigation, the selection after Up, independent filters and selected entries on Back and Forward.'
}

function Test-LiveSourcePosition {
    $edit = [System.Windows.Automation.ControlType]::Edit
    $value = [System.Windows.Automation.ValuePattern]::Pattern
    Run-Palette ('Preview SFTP file' + [char]0x2026)
    $path = Wait-Until 'editable SFTP preview path' { Find-Element 'Remote file path' $edit }
    $path.GetCurrentPattern($value).SetValue('/etc/services:11:2')
    Invoke-HealthButton 'Use line 11:2'
    $null = Wait-Until 'separate file and position fields' {
        (Find-Element 'Remote file path' $edit).GetCurrentPattern($value).Current.Value -ceq '/etc/services' -and
            (Find-Element 'Open at line' $edit).GetCurrentPattern($value).Current.Value -ceq '11:2'
    }
    Invoke-HealthButton 'Preview file'
    $box = Wait-Until 'reported source position over SFTP' {
        if (Find-Element ('Source line 11 ' + [char]0xb7 + ' Column 2')) { Find-Element 'Find in preview' $edit }
    } 25
    foreach ($jump in @(':3:4','')) {
        $box.GetCurrentPattern($value).SetValue($jump)
        $line, $column = if ($jump) { 3, 4 } else { 11, 2 }
        $null = Wait-Until "source position $line and $column" {
            Find-Element ("Source line $line " + [char]0xb7 + " Column $column")
        }
        if ($env:W11TERM_TEST_COPY_FILE) {
            Invoke-HealthButton 'Copy source location'
            $null = Wait-Until 'only the selected source position was copied' {
                (Read-ClipboardFixture) -ceq ("/etc/services:{0}:{1}" -f $line, $column)
            }
        }
    }
    Invoke-HealthButton 'Pin source location'
    $null = Wait-Until 'pin the visible source position to the temporary profile' { Find-Element 'Pinned 11:2 to profile' }
    (Find-Element 'Find in preview' $edit).GetCurrentPattern($value).SetValue(':3:4')
    $null = Wait-Until 'move past the saved position' { Find-Element ('Source line 3 ' + [char]0xb7 + ' Column 4') }
    Invoke-HealthButton 'Close preview'
    $null = Wait-Until 'close the source preview' { !(Find-Element 'Close preview' $button) }
    Invoke-HealthButton 'Close files'
    $null = Wait-Until 'leave Files after pinning' { !(Find-Element 'Close files' $button) }
    Run-Palette ('Find recent SFTP file' + [char]0x2026) -Enter
    $null = Wait-PickerEditor 'Search recent SFTP files' 'check source location in the temporary profile'
    $null = Wait-Until 'pin recorded' { Find-Element 'Unpin file' $button }
    Invoke-HealthButton 'Resume last position'
    $null = Wait-Until 'resume reading independently of the pin' {
        Find-Element ('Source line 3 ' + [char]0xb7 + ' Column 4')
    } 25
    Invoke-HealthButton 'Close preview'
    $null = Wait-Until 'close resumed source' { !(Find-Element 'Close preview' $button) }
    Invoke-HealthButton 'Close files'
    $null = Wait-Until 'close resumed listing' { !(Find-Element 'Close files' $button) }
    Write-Output 'Verified resuming a different source position without moving the pin.'
    Run-Palette ('Find recent SFTP file' + [char]0x2026) -Enter
    $null = Wait-PickerEditor 'Search recent SFTP files' 'open the pinned result'
    Press-Key 13
    $null = Wait-Until 'restore pinned line and column over SFTP' {
        Find-Element ('Source line 11 ' + [char]0xb7 + ' Column 2')
    } 25
    Invoke-HealthButton 'Close preview'
    $null = Wait-Until 'close the pinned preview' { !(Find-Element 'Close preview' $button) }
    Invoke-HealthButton 'Close files'
    $null = Wait-Until 'leave Files before opening Health' { !(Find-Element 'Close files' $button) }
    Write-Output 'Verified a pinned SFTP file reopens at the saved line and column.'
    Write-Output 'Verified a pasted SFTP source location, line and column jump, and original position after clearing Find.'
}

function Assert-LiveShellDirectory([int]$Pane, [string]$Directory) {
    $null = Control @('wait-ssh-connected','--pane',"$Pane",'--timeout','15')
    $command = 'printf "w11term-dir=%s\n" "$PWD"' + [char]13
    $bytes = [Convert]::ToBase64String([Text.Encoding]::UTF8.GetBytes($command))
    $null = Control @('send-text','--pane',"$Pane",'--no-paste','--base64',$bytes)
    Wait-Text $Pane "w11term-dir=$Directory"
}

function Test-LiveArguments {
    Invoke-HealthButton "Inspect PID $worker"
    $null = Wait-Until 'complete arguments from the disposable Python worker' {
        (Find-Element 'two words') -and (Find-Element 'Empty argument') -and
        (Find-Element '/etc/services') -and (Find-Element 'Argument 6 actions' $button)
    } 25
    if ($env:W11TERM_TEST_COPY_FILE) {
        foreach ($index in 4,5) {
            $trigger = "Copy argument $index"
            $seek = @{scroll = $null}
            $reveal = { Move-NativeControlIntoView (Find-Element $trigger $button) $seek -HalfPage }
            Invoke-Button (Get-NativeMenuAction $trigger 'Copy for shell' -Reveal $reveal -VisibleItem)
            $expected = if ($index -eq 4) { "'two words'" } else { "''" }
            $null = Wait-Until "worker argument $index copied as a single shell word" {
                if (Find-Element "Copied argument $index for a POSIX shell") {
                    if ((Read-ClipboardFixture) -cne $expected) { throw 'The argument on the clipboard differed from the snapshot.' }
                }
                (Read-ClipboardFixture) -ceq $expected
            }
        }
    }
    $argEdit = [System.Windows.Automation.ControlType]::Edit
    $pattern = [System.Windows.Automation.ValuePattern]::Pattern
    $query = Wait-Until 'argument filter on a real process' { Find-Element 'Filter command arguments' $argEdit }
    $query.GetCurrentPattern($pattern).SetValue('^--demo')
    $null = Wait-Until 'the filter spans pages without renumbering arguments' {
        (Find-Element '--demo=one') -and (Find-Element '--demo=two') -and
        (Find-Element 'Copy argument 8' $button) -and !(Find-Element 'Argument 6 actions' $button)
    }
    (Find-Element 'Filter command arguments' $argEdit).GetCurrentPattern($pattern).SetValue('#6')
    $null = Wait-Until 'one path by its original argument index' {
        (Find-Element 'Argument 6 actions' $button) -and !(Find-Element 'Copy argument 8' $button)
    }
    $pathScroll = @{scroll = $null}
    $pathReveal = { Move-NativeControlIntoView (Find-Element 'Argument 6 actions' $button) $pathScroll -HalfPage }
    Invoke-Button (Get-NativeMenuAction 'Argument 6 actions' 'Show path in SSH Files' -Reveal $pathReveal -VisibleItem)
    $null = Wait-Until 'the named file is selected in the server directory' {
        (Find-Element '/etc') -and (Find-Element 'services' $button) -and
            (Find-Element 'Selected entry actions' $button).Current.IsEnabled
    } 25
    Invoke-HealthButton 'Go back in active view'
    $null = Wait-Until 'Back from an argument restores the inspected worker' {
        (Find-Element 'Argument 6 actions' $button -Visible) -and ((Get-NativeTextLabels) -match "PID $worker$")
    } 25
    $query = Find-Element 'Filter command arguments' $argEdit
    if ($query.GetCurrentPattern($pattern).Current.Value -cne '#6') { throw 'Back lost the local argument filter' }
    foreach ($choice in 'Preview file', 'Open as log') {
        $pathScroll = @{scroll = $null}
        Invoke-Button (Get-NativeMenuAction 'Argument 6 actions' $choice -Reveal $pathReveal -VisibleItem)
        $isLog = $choice -eq 'Open as log'
        $viewer = if ($isLog) { 'Log lines' } else { 'File contents' }
        $close = if ($isLog) { 'Close log' } else { 'Close preview' }
        $null = Wait-Until "the system services file in $viewer" {
            $text = Read-NativeDocumentText (Find-Element $viewer)
            $text -and $text.Contains('/tcp') -and (!$isLog -or (Find-Element 'Follow log' $button))
        } 25
        Invoke-HealthButton $close
        $null = Wait-Until 'the services directory after closing the document' {
            (Find-Element 'services' $button) -and !(Find-Element $close $button)
        } 25
        Invoke-HealthButton 'Go back in active view'
        $query = Wait-Until 'Back keeps the argument filter and original worker' {
            $field = Find-Element 'Filter command arguments' $argEdit
            if ($field -and $field.GetCurrentPattern($pattern).Current.Value -ceq '#6' -and
                (Find-Element 'Argument 6 actions' $button -Visible) -and ((Get-NativeTextLabels) -match "PID $worker$")) { $field }
        } 25
    }
    Write-Output 'Verified file preview and a paused log view for the same argument.'
    $source = Sessions | Where-Object id -eq $remote
    $pathScroll = @{scroll = $null}
    Invoke-Button (Get-NativeMenuAction 'Argument 6 actions' 'Split below source pane' -Submenu 'Shell in containing folder' -Reveal $pathReveal -VisibleItem)
    $etcShell = Wait-DirectoryChild $source 2 'below'
    Assert-LiveShellDirectory $etcShell.id '/etc'
    $null = Control @('close-pane','--pane',"$($etcShell.id)")
    Wait-Focus $remote
    Write-Output 'Verified an argument shell opens in /etc for the inspected /etc/services.'
    $shellMenu = 'Working directory shell options'
    $seek = @{scroll = $null}
    $reveal = { Move-NativeControlIntoView (Find-Element $shellMenu $button) $seek -HalfPage }
    Invoke-Button (Get-NativeMenuAction $shellMenu 'New tab' -Reveal $reveal -VisibleItem)
    $peer = (Wait-DirectoryChild $source 2 'tab').id
    Assert-LiveShellDirectory $peer $workerCwd
    Write-Output 'Verified a new SSH tab starts in the inspected working directory.'
    foreach ($pane in $peer, $remote) {
        if ($pane -eq $remote) { $null = Control @('focus-pane','--pane',"$remote") }
        Wait-Focus $pane
        $query = Wait-Until 'same filtered worker in both shells sharing the login' {
            $field = Find-Element 'Filter command arguments' $argEdit
            if ($field -and $field.GetCurrentPattern($pattern).Current.Value -ceq '#6' -and
                (Find-Element 'Argument 6 actions' $button) -and !(Find-Element 'Copy argument 0' $button) -and
                ((Get-NativeTextLabels) -match "PID $worker$")) { $field }
        } 25
    }
    Write-Output 'Verified argument search across two shells on the same SSH connection.'
    $query.GetCurrentPattern($pattern).SetValue('')
    $null = Wait-Until 'clearing the filter restores the first argument page' {
        (Find-Element 'two words') -and (Find-Element 'Empty argument')
    }
    Invoke-HealthButton 'Open working directory in Files'
    $null = Wait-Until 'SFTP lists the worker directory' {
        (Find-Element $workerCwd) -and (Find-Element "$workerFolder/" $button)
    } 25
    Invoke-HealthButton 'Go back in active view'
    $null = Wait-Until 'Back restores the worker and argument vector' {
        (Find-Element 'two words') -and (Find-Element 'Copy argument 5' $button) -and
        (Find-Element 'Open working directory in Files' $button -Visible) -and
        ((Get-NativeTextLabels) -match "PID $worker$") -and !(Find-Element 'Close files' $button)
    } 25
    Invoke-HealthButton 'Go back in active view'
    $null = Wait-Until 'another Back reveals the original filtered process row' {
        $field = Find-Element 'Filter processes' $argEdit
        $field -and $field.GetCurrentPattern($pattern).Current.Value -ceq "$worker" -and
            (Find-Element "Inspect PID $worker" $button -Visible)
    } 25
    Write-Output 'Verified live process argument boundaries and return from Files to details and the filtered process list.'
}

function Test-LiveRanking {
    Set-NativeExpansion 'CPU' $true
    $seen = @{rows=0; heading=$false}
    try {
        $label = Wait-Until 'the disposable worker to reach Top CPU processes' {
            if ($child.HasExited) { throw 'The disposable worker exited early.' }
            $root = [System.Windows.Automation.AutomationElement]::FromHandle($window)
            $kind = [System.Windows.Automation.PropertyCondition]::new(
                [System.Windows.Automation.AutomationElement]::ControlTypeProperty, $button)
            $rows = @($root.FindAll([System.Windows.Automation.TreeScope]::Descendants, $kind) |
                ForEach-Object { $_.Current.Name } | Where-Object { $_ -like 'Inspect CPU process *' })
            $seen.rows = [Math]::Max($seen.rows, $rows.Count)
            if (!$seen.heading) { $seen.heading = [bool](Find-Element 'Top CPU processes') }
            $rows | Where-Object { $_.EndsWith(" PID $worker") } | Select-Object -First 1
        } 35
    } catch {
        throw "$_ (ranking present $($seen.heading), up to $($seen.rows) rows)"
    }
    if (!$KeepSampling) {
        Invoke-HealthButton 'Pause SSH Health sampling'
        $null = Wait-Until 'the ranked worker on the paused sample' {
            (Find-Element 'Resume SSH Health sampling' $button) -and (Find-Element $label $button)
        }
    }
    Invoke-HealthButton $label
    # Let the worker drop out of subsequent rankings without retiring its PID.
    $child.StandardInput.WriteLine('idle')
    Invoke-HealthButton 'Open working directory in Files'
    $null = Wait-Until 'the ranked worker directory over SFTP' {
        (Find-Element $workerCwd) -and (Find-Element "$workerFolder/" $button)
    } 25
    Invoke-HealthButton 'Go back in active view'
    $null = Wait-Until 'the same process with the directory action visible' {
        (Find-Element 'Open working directory in Files' $button -Visible) -and
            ((Get-NativeTextLabels) -match "PID $worker$") -and (Find-Element 'Back to Health' $button)
    } 25
    Invoke-HealthButton 'Go back in active view'
    try {
        $null = Wait-Until 'the original CPU ranking visible without scrolling' {
            if ($KeepSampling) {
                return (Find-Element 'Pause SSH Health sampling' $button) -and
                    ((Find-Element $label $button -Visible) -or (Find-Element 'Top CPU processes' -Visible))
            }
            (Find-Element $label $button -Visible) -and (Find-Element 'Resume SSH Health sampling' $button)
        }
    } catch {
        $row = Find-Element $label $button
        $heading = Find-Element 'Top CPU processes'
        $paused = [bool](Find-Element 'Resume SSH Health sampling' $button)
        $scroll = if ($row) { (Find-NativeVerticalScroll $row).Current.VerticalScrollPercent }
        throw "$_ (paused $paused, row present $([bool]$row), heading present $([bool]$heading), scroll $scroll)"
    }
    if ($KeepSampling) {
        $reading = { Get-NativeTextLabels | Where-Object { $_ -like 'Last sampled *' } | Select-Object -First 1 }
        $first = Wait-Until 'a live Health reading after Back' $reading
        $null = Wait-Until 'another live Health reading after Back' {
            $next = & $reading
            $next -and $next -ne $first -and (Find-Element 'Pause SSH Health sampling' $button)
        } 25
        Write-Output 'Verified live sampling continues after Back.'
    }
    Write-Output 'Verified Back from the working directory to the process and its visible CPU ranking.'
}

function Test-LiveMemory {
    $window = Wait-InputWindow
    $remote = (Sessions | Where-Object label -eq 'measurement').id
    if (!$remote) { throw 'The temporary SSH session did not open.' }
    Wait-Focus $remote
    $generation = (Control @('wait-ssh-connected','--pane',"$remote",'--timeout','30')).connection_generation
    if ($InspectOnly) { Test-LiveSourcePosition }
    Invoke-NativeMenuAction 'Tab menu' 'SSH Health'
    if ($RankingOnly) { Test-LiveRanking; return }
    Invoke-HealthButton 'Processes'
    Set-WorkerFilter $worker $true
    if ($InspectOnly) { Test-LiveArguments; return }
    Select-NativeComboItem 'Process order' 'Newest first' -Close
    Wait-ProcessLabel 'the age of the worker' "^Age for PID $worker .*Age [0-9]"
    Invoke-HealthButton 'Pause SSH Health sampling'
    $null = Wait-Until 'sampling to pause' { Find-Element 'Resume SSH Health sampling' $button }
    Select-NativeComboItem 'Process order' 'RSS change' -Close
    foreach ($step in 1, 2) {
        Invoke-HealthButton 'Pin current RSS baseline'
        $null = Wait-Until 'the RSS pin to take effect' { Find-Element 'Clear RSS baseline' $button }
        if ($step -eq 1) {
            Set-WorkerFilter "pid:$worker rss-change:>=6MiB" $false
            Invoke-HealthButton 'Resume SSH Health sampling'
            Invoke-HealthButton 'Pause on next process match'
            $null = Wait-Until 'the RSS growth watch to start' { Find-Element 'Cancel process match watch' $button }
        } else {
            Set-WorkerFilter "pid:$worker rss-change:<=-6MiB" $false
        }
        $child.StandardInput.WriteLine("$step")
        if ((Read-WorkerLine) -ne "$step") { throw "Unexpected response to worker step $step." }
        if ($step -eq 1) {
            $null = Wait-Until 'RSS growth to pause on the worker' {
                (Find-Element 'Paused on 1 matching process') -and (Find-Element 'Resume SSH Health sampling' $button)
            } 25
        } else {
            Invoke-HealthButton 'Refresh processes'
        }
        # Allow small differences in interpreter overhead and RSS accounting.
        $sign = if ($step -eq 1) { '\+' } else { [char]0x2212 }
        Wait-ProcessLabel "signed RSS change after step $step" "^RSS change for PID $worker .*RSS $sign[78]\.\d MiB$"
        Invoke-HealthButton 'Clear RSS baseline'
        $null = Wait-Until 'the RSS pin to clear' { Find-Element 'Pin current RSS baseline' $button }
        Set-WorkerFilter $worker $true
    }
    Select-NativeComboItem 'Process order' 'Process changes' -Close
    Invoke-HealthButton 'Pin current process baseline'
    $null = Wait-Until 'the process baseline to be pinned' { Find-Element 'Clear process baseline' $button }
    Set-WorkerFilter "ppid:$worker change:new" $false
    $child.StandardInput.WriteLine('spawn')
    $helper = Read-WorkerLine
    if ($helper -notmatch '^[1-9][0-9]*$') { throw 'The child worker did not return a PID.' }
    Invoke-HealthButton 'Refresh processes'
    Wait-ProcessLabel 'the new child since the pin' "^Process change for PID $helper .*Newly listed$"
    Set-WorkerFilter "pid:$worker change:same" $true
    Wait-ProcessLabel 'the continuing parent since the pin' "^Process change for PID $worker .*Continuing$"
    Invoke-HealthButton "Inspect PID $worker"
    Set-NativeExpansion 'Child processes' $true
    Invoke-HealthButton "Inspect child PID $helper"
    $null = Wait-Until 'the child inspected from its parent outside the live filter' {
        (Find-Element "Back to PID $worker" $button) -and (Find-Element 'Parent PID') -and
            ((Get-NativeTextLabels) -match "PID $helper$")
    } 25
    Invoke-HealthButton 'Go back in active view'
    $null = Wait-Until 'Back keeps the expanded parent' {
        (Find-Element 'Back to processes' $button) -and (Find-Element "Inspect child PID $helper" $button)
    }
    $null = Wait-Until 'the child snapshot in forward history' {
        Find-Element "Forward to PID $helper" $button
    }
    Send-NavigationButton Forward
    $null = Wait-Until 'Forward to the same child inspection' {
        (Find-Element 'Jump back to process' $button) -and (Find-Element 'Parent PID') -and
            ((Get-NativeTextLabels) -match "PID $helper$")
    } 25
    $origin = Get-ScrollableMenuAction 'Jump back to process' 'Back to processes' -VisibleItem
    Invoke-Button $origin
    $null = Wait-Until 'the parent filter and baseline survived child navigation' {
        (Find-Element 'Clear process baseline' $button) -and (Find-Element "Inspect PID $worker" $button) -and
            !(Find-Element "Inspect PID $helper" $button)
    }
    Invoke-HealthButton 'Clear process baseline'
    $null = Wait-Until 'the process pin to clear' { Find-Element 'Pin current process baseline' $button }
    Invoke-HealthButton 'Pin current process baseline'
    $null = Wait-Until 'the second baseline to include the child' { Find-Element 'Clear process baseline' $button }
    Invoke-HealthButton 'Refresh processes'
    Set-NativeExpansion 'No longer listed' $true
    $null = Wait-Until 'filtering previous rows to the running child' {
        $field = Find-Element 'Filter earlier processes' ([System.Windows.Automation.ControlType]::Edit)
        if (!$field) { return }
        $edit = $field.GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern)
        if ($edit.Current.Value -cne $helper) { $edit.SetValue($helper); return }
        $true
    } 25
    $null = Wait-Until 'the running child is still present' { Find-Element 'No earlier processes match' }
    Invoke-HealthButton 'Resume SSH Health sampling'
    Invoke-HealthButton 'Pause on next earlier process match'
    $null = Wait-Until 'the earlier process watch is armed' {
        Find-Element 'Cancel earlier process watch' $button
    }
    $child.StandardInput.WriteLine('retire')
    if ((Read-WorkerLine) -ne '0') { throw 'The child worker did not exit cleanly.' }
    $null = Wait-Until 'the child leaving the list pauses SSH Health' {
        (Find-Element 'Paused on 1 earlier process') -and
            (Find-Element 'Resume SSH Health sampling' $button)
    } 35
    Wait-ProcessLabel 'the retired Python process in the baseline only' "^Earlier PID $helper .*python"
    if (Find-Element "Inspect PID $helper" $button) { throw 'The retired PID exposed a live action' }
    Set-NativeExpansion 'No longer listed' $false
    Invoke-HealthButton 'Clear process baseline'
    Set-WorkerFilter $worker $true
    Invoke-HealthButton 'Resume SSH Health sampling'
    $null = Wait-Until 'sampling to resume' { Find-Element 'Pause SSH Health sampling' $button }
    Select-NativeComboItem 'Process order' 'Threads' -Close
    Wait-ProcessLabel 'the single-threaded worker' "^Threads for PID $worker .*1 thread$"
    Set-WorkerFilter "pid:$worker threads:>=2" $false
    Invoke-HealthButton 'Pause on next process match'
    $null = Wait-Until 'the PID and thread threshold watch to start' {
        Find-Element 'Cancel process match watch' $button
    }
    $child.StandardInput.WriteLine('3')
    if ((Read-WorkerLine) -ne '3') { throw 'The Linux worker did not start its second thread.' }
    $null = Wait-Until 'a fresh sample to pause when the worker starts a second thread' {
        (Find-Element 'Paused on 1 matching process') -and
            (Find-Element 'Resume SSH Health sampling' $button) -and
            (Find-Element "Inspect PID $worker" $button)
    } 25
    Wait-ProcessLabel 'the second thread on the held sample' "^Threads for PID $worker .*2 threads$"
    # The worker is now waiting on stdin. Only a pair of readable, comparable
    # process I/O readings can establish a measured zero.
    Select-NativeComboItem 'Process order' 'Name' -Close
    Set-WorkerFilter "pid:$worker io:0" $false
    Invoke-HealthButton 'Resume SSH Health sampling'
    Invoke-HealthButton 'Pause on next process match'
    $null = Wait-Until 'pause on measured idle storage under name order' {
        (Find-Element 'Paused on 1 matching process') -and
            (Find-Element 'Resume SSH Health sampling' $button) -and
            (Find-Element "Inspect PID $worker" $button)
    } 35
    Wait-ProcessLabel 'both measured zero rates for the worker' "^Storage I/O for PID $worker .*Read 0 B/s .*Write 0 B/s$"
    $events = @((Control @('events','--pane',"$remote",'--kind','ssh-process-match','--timeout','0')).journal.events)
    if ($events.Count -ne 4 -or ($events | Where-Object {
        $_.kind -cne 'ssh-process-match' -or $_.data.count -ne 1 -or $_.data.connection -ne $generation
    })) { throw 'Expected one match event per armed watch on this login' }
    Invoke-HealthButton ('Review process page with OpenRouter' + [char]0x2026)
    $draft = Wait-Until 'the held measurements to appear in a local preview' {
        $field = Find-Element 'OpenRouter request preview' ([System.Windows.Automation.ControlType]::Edit)
        if (!$field) { return }
        $text = $field.GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern).Current.Value
        if ($text -and $text.Contains('[row:1]')) { $text }
    } 25
    if (!$draft.Contains('Read B/s | Write B/s') -or !$draft.TrimEnd().EndsWith(' | 0 | 0') -or
            $draft -match 'python|pid:|io:0|\[row:2\]' -or $draft.Contains($Server)) {
        throw 'Expected only the held measurement, including both measured zero rates.'
    }
    Invoke-HealthButton 'Go back in active view'
    $null = Wait-Until 'the original held worker after review' {
        (Find-Element 'Paused on 1 matching process') -and
            (Find-Element 'Resume SSH Health sampling' $button) -and
            (Find-Element "Inspect PID $worker" $button)
    }
    Wait-ProcessLabel 'the reviewed rates on return' "^Storage I/O for PID $worker .*Read 0 B/s .*Write 0 B/s$"
    Invoke-HealthButton 'Return to process review'
    $null = Wait-Until 'the exact original draft on the return trip' {
        $field = Find-Element 'OpenRouter request preview' ([System.Windows.Automation.ControlType]::Edit)
        $field -and $field.GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern).Current.Value -ceq $draft
    }
    Set-NativeExpansion 'Local process key' $true
    Invoke-HealthButton 'Inspect process for [row:1]'
    $null = Wait-Until 'live worker inspected directly from its local row' {
        (Find-Element 'Back to processes' $button) -and (Find-Element 'Parent PID') -and
            ((Get-NativeTextLabels) -match "PID $worker$")
    } 25
    Invoke-HealthButton 'Show executable in Files'
    $null = Wait-Until 'the worker binary selected in its SFTP directory' {
        $actions = Find-Element 'Selected entry actions' $button
        (Find-Element "$workerCwd/$workerFolder") -and (Find-Element $workerBinary $button) -and
            $actions -and $actions.Current.IsEnabled
    } 25
    Invoke-HealthButton 'Go back in active view'
    $null = Wait-Until 'the same live PID after revealing the binary' {
        (Find-Element 'Back to processes' $button) -and (Find-Element 'Show executable in Files' $button) -and
            ((Get-NativeTextLabels) -match "PID $worker$") -and !(Find-Element 'Close files' $button)
    } 25
    Invoke-HealthButton 'Open working directory in Files'
    $null = Wait-Until 'SFTP lists the worker directory and the Python binary folder' {
        (Find-Element $workerCwd) -and (Find-Element "$workerFolder/" $button) -and
            (Find-Element 'Close files' $button)
    } 25
    Invoke-HealthButton 'Go back in active view'
    $null = Wait-Until 'Back from Files restores the same live process inspector' {
        (Find-Element 'Back to processes' $button) -and
            (Find-Element 'Open working directory in Files' $button) -and
            (Find-Element $workerCwd) -and ((Get-NativeTextLabels) -match "PID $worker$") -and
            !(Find-Element 'Close files' $button)
    } 25
    Invoke-HealthButton 'Go back in active view'
    $null = Wait-Until 'the paused worker remains available after inspecting it' {
        (Find-Element 'Return to process review' $button) -and
            (Find-Element 'Resume SSH Health sampling' $button) -and
            (Find-Element "Inspect PID $worker" $button)
    }
    # Let only our disposable worker exit while the original page stays paused.
    $child.StandardInput.WriteLine('4')
    if (!$child.WaitForExit(7000) -or $child.ExitCode -ne 0) {
        throw 'The temporary worker did not finish cleanly before the second inspection.'
    }
    Invoke-HealthButton 'Return to process review'
    Set-NativeExpansion 'Local process key' $true
    Invoke-HealthButton 'Inspect process for [row:1]'
    Wait-ProcessLabel 'a stale process warning after the worker exits' '(no longer visible|belongs to a different process)'
    if (Find-Element 'Parent PID') { throw 'Stale details were shown for the retired worker' }
    Write-Output 'Verified process age, pinned RSS and identity changes, child inspection and jump to the original list, a child leaving the list, the second thread, measured idle storage, four one-shot match events, review navigation, Back from the SFTP executable and working directory and inspection before and after the Linux worker exited.'
}

$originalData = $env:W11TERM_DATA_DIR
$originalSettings = $env:W11TERM_SETTINGS_PATH
$base = (Resolve-Path -LiteralPath ([IO.Path]::GetTempPath())).ProviderPath
$State = Join-Path $base ('w11term-health-' + [guid]::NewGuid().ToString('N'))
$null = New-Item -ItemType Directory -Path $State
try {
    . (Join-Path $PSScriptRoot '../tests/support/mixed-tab-layout.ps1')
    . (Join-Path $PSScriptRoot '../tests/support/directory-actions.ps1')
    . (Join-Path $PSScriptRoot '../tests/support/service-details.ps1')
    $profileData = @{ host = $Server; user = $User; port = $Port; auth = 'identity'; identity = $key }
    $json = @{profiles = @{measurement = $profileData}} | ConvertTo-Json -Depth 5
    [IO.File]::WriteAllText($profiles, $json)
    $arguments = @('--profiles', ('"' + $profiles + '"'), '--profile', 'measurement', '--cols', '160')
    if ($InspectOnly -or $RankingOnly) { $arguments += @('--rows', '24') }
    if ($FilesOnly -or $ServiceUnit -or $SharedJournal -or $IntervalJournal) {
        . (Join-Path $PSScriptRoot '../tests/support/ssh-log-follow.ps1')
        $app = Start-Process -FilePath $Gui -ArgumentList $arguments -WindowStyle Hidden -PassThru -WorkingDirectory $State
        try {
            if ($IntervalJournal) {
                Test-IntervalJournal
            } elseif ($SharedJournal) {
                Test-SharedJournal
            } elseif ($ServiceUnit) { Test-LiveService } else { Test-LiveFolderHistory }
        }
        finally { Close-FixtureApp $app }
        return
    }
    $child = Start-MemoryWorker
    try {
        $worker = Read-WorkerLine
        if ($worker -notmatch '^[1-9][0-9]*$') { throw 'The worker did not return a PID.' }
        $workerCwd = Read-WorkerLine
        $workerFolder = Read-WorkerLine
        $workerBinary = Read-WorkerLine
        if (!$workerCwd.StartsWith('/') -or !$workerFolder -or $workerFolder.Contains('/') -or
            !$workerBinary -or $workerBinary.Contains('/')) {
            throw 'Expected Python in a bin directory under a readable prefix.'
        }
        $app = Start-Process -FilePath $Gui -ArgumentList $arguments -WindowStyle Hidden -PassThru -WorkingDirectory $State
        try { Test-LiveMemory }
        finally { Close-FixtureApp $app }
    } finally {
        try {
            $child.StandardInput.Close()
            if (!$child.WaitForExit(7000)) {
                $child.Kill()
                throw 'The test SSH channel did not close normally.'
            }
        } finally { $child.Dispose() }
    }
} finally {
    $env:W11TERM_DATA_DIR = $originalData
    $env:W11TERM_SETTINGS_PATH = $originalSettings
    $actual = (Resolve-Path -LiteralPath $State).ProviderPath
    if ($actual -ine $State -or [IO.Path]::GetFileName($actual) -notmatch '^w11term-health-[a-f0-9]{32}$' -or
        (Get-Item -LiteralPath $actual).Attributes.HasFlag([IO.FileAttributes]::ReparsePoint)) {
        throw 'Unexpected scratch directory.'
    }
    Remove-Item -LiteralPath $actual -Recurse -Force
}
