function Get-DockerEventHistory {
    $root = [System.Windows.Automation.AutomationElement]::FromHandle($window)
    $id = [System.Windows.Automation.PropertyCondition]::new(
        [System.Windows.Automation.AutomationElement]::AutomationIdProperty, 'docker-container-events')
    Read-NativeDocumentText ($root.FindFirst([System.Windows.Automation.TreeScope]::Descendants, $id))
}

function Click-Docker([string]$Name) {
    $viewport = @{}
    Invoke-Button (Wait-Until "enabled '$Name'" {
        $item = Find-Element $Name $button -Visible
        if ($item -and $item.Current.IsEnabled) { return $item }
        # Deep inspectors can take more small scroll steps than the poll budget
        # allows at high DPI. Overlap pages so short rows stay reachable.
        Move-NativeControlIntoView (Find-Element $Name $button) $viewport -HalfPage
    })
}
