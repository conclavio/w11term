function Wait-ProfileControl([string]$Name, [System.Windows.Automation.ControlType]$Type, [switch]$Invoke) {
    $search = @{ scroll = $null; position = 0.0 }
    Wait-Until "visible profile control '$Name'" {
        try {
            $control = Find-Element $Name $Type
            if (!$control -or !$control.Current.IsEnabled) { return }
            if (!$control.Current.IsOffscreen) {
                if (!$Invoke) { return $control }
                Invoke-Button $control
                return $true
            }
            if (!$search.scroll) {
                $search.scroll = Find-NativeVerticalScroll $control
                $search.position = 0.0
            }
            if ($search.scroll) {
                # Search in overlapping half pages, including the final viewport.
                $search.scroll.SetScrollPercent(-1, $search.position)
                $view = $search.scroll.Current.VerticalViewSize
                if ($view -gt 0 -and $view -lt 100) {
                    $step = 50.0 * $view / (100.0 - $view)
                    $search.position = [Math]::Min(100.0, $search.position + $step)
                }
            }
        } catch {
            if (!(Test-RetiredNativeProvider $_) -and
                $_.Exception.GetBaseException() -isnot [System.InvalidOperationException]) { throw }
            $search.scroll = $null
        }
    }
}
