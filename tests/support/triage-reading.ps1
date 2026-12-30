# Compare actual header/value pairs while allowing alignment padding.
function Test-TriageReading([string]$Header, [string]$Values, [string]$Clock = '', [switch]$Wrapped) {
    $root = [System.Windows.Automation.AutomationElement]::FromHandle($window)
    $id = [System.Windows.Automation.PropertyCondition]::new(
        [System.Windows.Automation.AutomationElement]::AutomationIdProperty, 'triage-reading')
    foreach ($reading in $root.FindAll([System.Windows.Automation.TreeScope]::Descendants, $id)) {
        $rows = $reading.Current.Name -split '\r?\n'
        if ($Clock) {
            if ($rows.Count -lt 3 -or $rows[0] -cne "Time  $Clock") { continue }
            $rows = $rows[1..($rows.Count - 1)]
        }
        # Check every block as a header/value pair. The number of blocks
        # depends on panel width, including for rows with a separate clock.
        if ($rows.Count % 3 -ne 2) { continue }
        $names = @()
        $data = @()
        for ($n = 0; $n -lt $rows.Count; $n += 3) {
            if ($n -and $rows[$n - 1]) { return $false }
            if (!$rows[$n].Trim() -or !$rows[$n + 1].Trim()) { return $false }
            $names += $rows[$n]
            $data += $rows[$n + 1]
        }
        $rows = @(($names -join ' '), ($data -join ' '))
        if (($rows[-2].Trim() -replace '\s+', ' ') -ceq $Header -and
            ($rows[-1].Trim() -replace '\s+', ' ') -ceq $Values) { return $true }
    }
    return $false
}

# Compare the actual padding and line breaks, before normalizing whitespace.
function Test-PairedTriageHeaders {
    $root = [System.Windows.Automation.AutomationElement]::FromHandle($window)
    $id = [System.Windows.Automation.PropertyCondition]::new(
        [System.Windows.Automation.AutomationElement]::AutomationIdProperty, 'triage-reading')
    $pair = $root.FindAll([System.Windows.Automation.TreeScope]::Descendants, $id)
    if ($pair.Count -ne 2) { return $false }
    $headers = foreach ($reading in $pair) {
        $rows = $reading.Current.Name -split '\r?\n'
        $first = [int]$rows[0].StartsWith('Time  ')
        $blocks = for ($i = $first; $i -lt $rows.Count; $i += 3) {
            $rows[$i]
        }
        $blocks -join '|'
    }
    return $headers.Count -eq 2 -and $headers[0] -ceq $headers[1]
}
