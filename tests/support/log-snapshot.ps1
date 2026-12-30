Add-Type -Path (Join-Path $PSScriptRoot 'log-snapshot-pixels.cs') -ReferencedAssemblies System.Drawing

function Wait-LogSnapshot([string]$Title, [string]$ExpectedText) {
    $byProcess = [System.Windows.Automation.PropertyCondition]::new(
        [System.Windows.Automation.AutomationElement]::ProcessIdProperty, $app.Id)
    Wait-Until "detached $Title snapshot containing '$ExpectedText'" {
        $windows = [System.Windows.Automation.AutomationElement]::RootElement.FindAll(
            [System.Windows.Automation.TreeScope]::Children, $byProcess)
        foreach ($view in $windows) {
            try {
                if ($view.Current.Name -notlike "w11term *$Title*Snapshot") { continue }
                $hwnd = [IntPtr]$view.Current.NativeWindowHandle
                if ($hwnd -ne $window -and (Read-DisplayedHealthLog $hwnd) -like "*$ExpectedText*") { return $view }
            } catch {
                if (!(Test-RetiredNativeProvider $_)) { throw }
            }
        }
    }
}

function Get-ReaderBounds($Element) {
    $rect = $Element.Current.BoundingRectangle
    [Drawing.Rectangle]::new($rect.Left, $rect.Top, $rect.Width, $rect.Height)
}

function Assert-ReaderContrast($Reader, [switch]$CheckSearchHighlight) {
    $descendants = [System.Windows.Automation.TreeScope]::Descendants
    $text = [System.Windows.Automation.PropertyCondition]::new(
        [System.Windows.Automation.AutomationElement]::ControlTypeProperty, [System.Windows.Automation.ControlType]::Text)
    $log = [System.Windows.Automation.PropertyCondition]::new(
        [System.Windows.Automation.AutomationElement]::AutomationIdProperty, 'ssh-inventory-log')
    $handle = [IntPtr]$Reader.Current.NativeWindowHandle
    $last = @{ reason = 'Waiting for summary and log' }
    try {
        $null = Wait-Until 'snapshot contrast after compositor paint' {
            $caption = $Reader.FindAll($descendants, $text) |
                Where-Object { $_.Current.Name -like '*retained line*' } | Select-Object -First 1
            $body = $Reader.FindFirst($descendants, $log)
            if (!$caption -or !$body) { return }
            $last.reason = [LogSnapshotPixels]::Inspect($handle, (Get-ReaderBounds $caption),
                (Get-ReaderBounds $body), $env:W11TERM_LOG_TEST_IMAGE, $CheckSearchHighlight.IsPresent)
            !$last.reason
        } 6
    } catch { throw "$_ Last frame: $($last.reason)" }
}

function Find-ReaderItem([string]$Name) {
    $named = [System.Windows.Automation.PropertyCondition]::new(
        [System.Windows.Automation.AutomationElement]::NameProperty, $Name)
    $reader.FindFirst([System.Windows.Automation.TreeScope]::Descendants, $named)
}

function Set-ReaderFilter([string]$Query) {
    $null = Wait-Until 'editable filter in detached log snapshot' {
        try {
            $field = Find-ReaderItem 'Filter log snapshot'
            if (!$field) { return }
            $field.GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern).SetValue($Query)
            $true
        } catch {
            if (!(Test-RetiredNativeProvider $_)) { throw }
        }
    }
}
