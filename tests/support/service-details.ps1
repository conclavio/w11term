function Get-ServiceDetails([string]$Section, [string]$Scope = 'systemd') {
    $root = [System.Windows.Automation.AutomationElement]::FromHandle($window)
    $id = [System.Windows.Automation.PropertyCondition]::new(
        [System.Windows.Automation.AutomationElement]::AutomationIdProperty, "$Scope-details-$Section")
    $element = $root.FindFirst([System.Windows.Automation.TreeScope]::Descendants, $id)
    if ($element) { $element.Current.Name }
}
