function Click-Spike([string]$Name) {
    try {
        Invoke-Button (Wait-Until "enabled $Name" {
            $item = Find-Element $Name $button
            if ($item -and $item.Current.IsEnabled) { $item }
        })
    } catch {
        $labels = (Get-NativeTextLabels | Select-Object -First 16) -join ' / '
        $probes = Get-Content (Join-Path $fixture 'health-trace') -Tail 8
        throw "$_ Health labels: $labels. Latest probes: $probes"
    }
}

function Wait-WatchLimit([string]$Draft, [bool]$Enabled, [switch]$Set, [switch]$Rate, [switch]$Activity) {
    $label = if ($Activity) { 'Health watch activity limit' }
        elseif ($Rate) { 'Health watch rate limit' } else { 'Health watch free limit' }
    $search = @{ scroll = $null }
    $null = Wait-Until "$label '$Draft' with Start enabled=$Enabled" {
        try {
            $field = Find-Element $label ([System.Windows.Automation.ControlType]::Edit)
            if (!$field -or !$field.Current.IsEnabled) { return }
            $entry = $field.GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern)
            if ($Set) {
                if ($field.Current.IsOffscreen) { Move-NativeControlIntoView $field $search; return }
                if (!$field.Current.HasKeyboardFocus) { $field.SetFocus(); return }
                if ($entry.Current.Value -cne $Draft) { $entry.SetValue($Draft); return }
            }
            $start = Find-Element 'Start health watch' $button
            $entry.Current.Value -ceq $Draft -and $start -and $start.Current.IsEnabled -eq $Enabled
        } catch {
            if (!(Test-RetiredNativeProvider $_)) { throw }
        }
    }
}
