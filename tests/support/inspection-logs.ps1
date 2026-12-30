# Derive the only command the loopback SSH peer will accept from the two
# timestamps actually displayed by the native comparison.
function Get-InspectionWindow {
    $format = 'yyyy-MM-dd HH:mm:ss zzz'
    $culture = [Globalization.CultureInfo]::InvariantCulture
    $stamp = Get-NativeTextLabels | Where-Object { $_.StartsWith("Before$dot") } | Select-Object -First 1
    $lines = $stamp -split '\r?\n'
    if (!$stamp -or !$lines[1].StartsWith("After$dot")) { throw 'Missing inspection times' }
    $from = [DateTimeOffset]::ParseExact($lines[0].Substring("Before$dot".Length), $format, $culture)
    $last = [DateTimeOffset]::ParseExact($lines[1].Substring("After$dot".Length), $format, $culture)
    $before = $last.AddSeconds(1).ToLocalTime().ToString($format, $culture)
    @{ From = $from; Last = $last; Caption = "From $($from.ToString($format, $culture))$($dot)Before $before" }
}

function Test-InspectionLog([string]$Kind, [string]$Target, [scriptblock]$Review) {
    $span = Get-InspectionWindow
    $from = $span.From
    $last = $span.Last
    $culture = [Globalization.CultureInfo]::InvariantCulture
    $start = $from.UtcDateTime.ToString('yyyy-MM-ddTHH:mm:ssZ', $culture)
    $end = $last.UtcDateTime.ToString('yyyy-MM-ddTHH:mm:ss', $culture)
    $marker = 'inspection interval entry'
    $traceFile = Join-Path $fixture 'log-history-trace'
    [IO.File]::WriteAllText($traceFile, '')
    $modeFile = Join-Path $fixture 'log-history-mode'
    if ($Kind -eq 'service') {
        $label = 'Service journal between inspections'
        $windowFlags = "--since=@$($from.ToUnixTimeSeconds()) --until=@$($last.ToUnixTimeSeconds()).999999 --unit='$Target'"
        [IO.File]::WriteAllText($modeFile, 'journal-windows')
        [IO.File]::WriteAllText((Join-Path $fixture 'log-history-journal-windows'), $windowFlags)
        [IO.File]::WriteAllText((Join-Path $fixture 'log-history-journal-window-0'), "$start worker: $marker`n${end}.999Z worker: latest entry")
    } else {
        $label = 'Container logs between inspections'
        $command = "LC_ALL=C docker container logs --timestamps --since=$start --until=$end.999999999Z -- $Target"
        [IO.File]::WriteAllText($modeFile, 'docker-windows')
        [IO.File]::WriteAllText((Join-Path $fixture 'log-history-docker-windows'), $command)
        [IO.File]::WriteAllText((Join-Path $fixture 'log-history-docker-0-stdout'), "$start $marker`n${end}.999Z latest entry")
        [IO.File]::WriteAllText((Join-Path $fixture 'log-history-docker-0-stderr'), '')
    }
    Click $label
    $back = "Back to $Kind details"
    $null = Wait-Until "exact $Kind inspection interval for $Target" {
        $root = [System.Windows.Automation.AutomationElement]::FromHandle($window)
        $id = [System.Windows.Automation.PropertyCondition]::new(
            [System.Windows.Automation.AutomationElement]::AutomationIdProperty, 'ssh-inventory-log')
        $log = $root.FindFirst([System.Windows.Automation.TreeScope]::Descendants, $id)
        $log -and ([string](Read-NativeDocumentText $log)).Contains($marker) -and
            (Find-Element $span.Caption) -and (Find-Element $back $button)
    }
    $nearest = 'Find nearest log entry' + [char]0x2026
    foreach ($side in 'After','Before') {
        $time = if ($side -eq 'Before') { $from } else { $last }
        $line = if ($side -eq 'Before') { 1 } else { 2 }
        $choice = "$side$dot" + $time.ToString('yyyy-MM-dd HH:mm:ss zzz', $culture)
        Invoke-Button (Get-ScrollableMenuAction $nearest $choice -VisibleItem)
        $null = Wait-Until "local seek to the $side inspection in $Kind logs" {
            # For two readings within one second either entry may be nearest.
            (($last -eq $from) -or (Find-Element "Showing line $line")) -and
                (Get-NativeTextLabels | Where-Object { $_ -like '*first reading*second reading*' })
        }
    }
    if ([IO.File]::ReadAllLines($traceFile).Length -ne 1) { throw 'Expected one bounded log request' }
    if ($Review) {
        & $Review
        if ([IO.File]::ReadAllLines($traceFile).Length -ne 1) { throw 'Review must not run another SSH query' }
    } elseif (Find-Element 'Attach log line 1 to comparison review' $button) {
        throw 'A different or unanswered comparison cannot receive this log'
    }
    Click $back
    $null = Wait-Until "return to $Kind comparison" { Find-Element $label $button }
}
