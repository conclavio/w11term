# Compare actual header/value pairs while allowing alignment padding.
function Test-TriageReading([string]$Header, [string]$Values, [string]$Clock = '', [switch]$Wrapped) {
    $root = [System.Windows.Automation.AutomationElement]::FromHandle($window)
    $id = [System.Windows.Automation.PropertyCondition]::new(
        [System.Windows.Automation.AutomationElement]::AutomationIdProperty, 'triage-reading')
    foreach ($reading in $root.FindAll([System.Windows.Automation.TreeScope]::Descendants, $id)) {
        $rows = $reading.Current.Name -split '\r?\n'
        if ($Clock) {
            if ($rows.Count -ne 3 -or $rows[0] -cne "Time  $Clock") { continue }
        } elseif ($Wrapped) {
            # The renderer breaks wide tables between columns. Each block
            # supplies its own header and values, with a blank line between.
            if ($rows.Count % 3 -ne 2) { continue }
            $names = @()
            $data = @()
            for ($n = 0; $n -lt $rows.Count; $n += 3) {
                $names += $rows[$n]
                $data += $rows[$n + 1]
            }
            $rows = @(($names -join ' '), ($data -join ' '))
        } elseif ($rows.Count -ne 2) { continue }
        if (($rows[-2].Trim() -replace '\s+', ' ') -ceq $Header -and
            ($rows[-1].Trim() -replace '\s+', ' ') -ceq $Values) { return $true }
    }
    return $false
}
