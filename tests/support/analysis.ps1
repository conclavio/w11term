function Click([string]$Name) {
    Invoke-Button (Wait-Until "enabled '$Name' button" {
        $element = Find-Element $Name $button
        if ($element -and $element.Current.IsEnabled) { $element }
    })
}

# Replacing a panel can retire its UIA provider between queries. Wait for
# a real value, including an intentionally empty string, before comparing it.
function Read-AnalysisField([string]$Label) {
    $result = Wait-Until "readable '$Label' field" {
        try {
            $control = Find-Element $Label ([System.Windows.Automation.ControlType]::Edit)
            $pattern = $null
            if ($control -and $control.TryGetCurrentPattern(
                    [System.Windows.Automation.ValuePattern]::Pattern, [ref]$pattern) -and $pattern) {
                $text = $pattern.Current.Value
                if ($null -ne $text) { return @{ Text = $text } }
            }
        } catch {
            if (!(Test-RetiredNativeProvider $_)) { throw }
        }
    }
    $result.Text
}

function Set-Field([string]$Name, [string]$Text) {
    $field = Wait-Until "enabled '$Name' field" {
        $element = Find-Element $Name $edit
        if ($element -and $element.Current.IsEnabled) { $element }
    }
    $field.GetCurrentPattern($value).SetValue($Text)
    $null = Wait-Until "'$Name' contains edited text" {
        $element = Find-Element $Name $edit
        $element -and $element.GetCurrentPattern($value).Current.Value -ceq $Text
    }
}

function Set-MaskedKey([string]$Name = 'OpenRouter API key', [string]$Key = $providerKey) {
    $field = Wait-Until "masked $Name field" {
        $element = Find-Element $Name $edit
        if ($element -and $element.Current.IsPassword -and $element.Current.IsEnabled) { $element }
    }
    $field.SetFocus()
    $target = Wait-Until 'focused key field and its native input window' {
        $focused = [FixtureMessages]::FocusedWindow($window, $app.Id)
        if ($field.Current.HasKeyboardFocus -and $focused -ne [IntPtr]::Zero) { $focused }
    }
    foreach ($character in $Key.ToCharArray()) {
        if (![FixtureMessages]::PostKey($target, 0x102, [uint32]$character)) {
            throw 'Could not enter the fixture key'
        }
    }
}

function Wait-AnalysisWindow {
    $window = Wait-InputWindow
    # The HWND title can be set before WinUI finishes its first layout. Wait
    # for the live toolbar instead of forcing a minimize during activation.
    if ([FixtureMessages]::IsIconic($window)) {
        $null = [FixtureMessages]::ShowWindowAsync($window, 9)
    }
    $null = Wait-Until 'OpenRouter fixture toolbar to finish loading' {
        Find-Element 'New tab' ([System.Windows.Automation.ControlType]::Button) -Visible
    }
    if (![FixtureMessages]::HasForegroundInput($window)) {
        $null = [FixtureMessages]::SetForegroundWindow($window)
    }
    $null = Wait-Until 'OpenRouter fixture window to receive keyboard input' {
        if ([FixtureMessages]::IsIconic($window)) { return $false }
        if ([FixtureMessages]::HasForegroundInput($window)) { return $true }
        # Windows can decline background activation. Focus a real UIA child
        # in this fixture, re-resolving it if startup remounts the toolbar.
        try {
            $control = Find-Element 'New tab' ([System.Windows.Automation.ControlType]::Button) -Visible
            if ($control -and $control.Current.IsEnabled) { $control.SetFocus() }
        } catch [System.Windows.Automation.ElementNotAvailableException] {
            return $false
        }
        if ([FixtureMessages]::HasForegroundInput($window)) { return $true }
        # A private test desktop can have no system foreground window. The
        # fixture posts to its own HWND, so verify this input queue directly.
        if ([FixtureMessages]::GetForegroundWindow() -eq [IntPtr]::Zero) {
            $focused = [FixtureMessages]::FocusedWindow($window, $app.Id)
            return $focused -ne [IntPtr]::Zero -and [FixtureMessages]::WindowRoot($focused) -eq $window
        }
        $false
    }
    return $window
}
