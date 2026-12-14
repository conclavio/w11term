function Click([string]$Name) {
    Invoke-Button (Wait-Until "enabled '$Name' button" {
        $element = Find-Element $Name $button
        if ($element -and $element.Current.IsEnabled) { $element }
    })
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
    if (![FixtureMessages]::HasForegroundInput($window) -and
        ![FixtureMessages]::SetForegroundWindow($window)) {
        # Restore the fixture on its GUI thread if Windows declines background activation.
        $null = [FixtureMessages]::ShowWindowAsync($window, 7)
        $null = Wait-Until 'OpenRouter fixture window to minimize' { [FixtureMessages]::IsIconic($window) }
        $null = [FixtureMessages]::ShowWindowAsync($window, 9)
    }
    $null = Wait-Until 'OpenRouter fixture window to receive keyboard input' {
        # A WinUI input host can own focus under the same top-level window.
        [FixtureMessages]::HasForegroundInput($window) -and ![FixtureMessages]::IsIconic($window)
    }
    return $window
}
