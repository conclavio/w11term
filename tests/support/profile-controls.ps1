function Wait-ProfileControl([string]$Name, [System.Windows.Automation.ControlType]$Type, [switch]$Invoke) {
    $search = @{ scroll = $null; position = 0.0; triedItem = $false }
    Wait-Until "visible profile control '$Name'" -TimeoutSeconds 35 -Probe {
        try {
            $control = Find-Element $Name $Type
            if (!$control -or !$control.Current.IsEnabled) { return }
            if (!$control.Current.IsOffscreen) {
                if (!$Invoke) { return $control }
                Invoke-Button $control
                return $true
            }
            if (!$search.triedItem) {
                $search.triedItem = $true
                $item = $null
                if ($control.TryGetCurrentPattern([System.Windows.Automation.ScrollItemPattern]::Pattern, [ref]$item)) {
                    $item.ScrollIntoView()
                    return
                }
            }
            if (!$search.scroll -or !$search.scroll.Current.VerticallyScrollable) {
                $search.scroll = Find-NativeVerticalScroll $control
                $search.position = 0.0
            }
            if ($search.scroll) {
                # Search in overlapping half pages, including the final viewport.
                $search.scroll.SetScrollPercent(-1, $search.position)
                $view = $search.scroll.Current.VerticalViewSize
                if ($view -gt 0 -and $view -lt 100) {
                    $step = 50.0 * $view / (100.0 - $view)
                    # Re-scan after reaching the end if expansion or text wrapping
                    # changed the scroll extent during the previous pass.
                    $search.position = if ($search.position -ge 100.0) {
                        0.0
                    } else {
                        [Math]::Min(100.0, $search.position + $step)
                    }
                }
            }
        } catch {
            if (!(Test-RetiredNativeProvider $_) -and
                $_.Exception.GetBaseException() -isnot [System.InvalidOperationException]) { throw }
            $search.scroll = $null
        }
    }
}
