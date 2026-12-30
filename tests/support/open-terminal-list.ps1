function Open-TestTerminalList {
    Press-Key 0x76
    $command = 'Draft a Bash command with OpenRouter'
    Set-Field 'Search commands' $command
    Invoke-PaletteResult $command
    Set-MaskedKey 'OpenRouter API key' 'router-only-key'
    Click 'Save OpenRouter key'
    $null = Wait-Until 'router key saved' { Find-Element 'OpenRouter API key saved' }
    Set-Field 'OpenRouter model ID' 'fixture/router'
    Click 'Open Terminal output'
    Set-Field 'Open Terminal URL' $base
    $null = Wait-Until 'terminal address accepted' { (Find-Element 'List commands' $button).Current.IsEnabled }
    Set-Field 'Open Terminal session ID' 'session-123'
    $null = Wait-Until 'session ID accepted' { Find-Element 'Session ID only' }
    $keyField = Wait-Until 'masked terminal credential' {
        $field = Find-Element 'Open Terminal API key' $edit
        if ($field -and $field.Current.IsPassword -and $field.Current.IsEnabled) { $field }
    }
    $keyField.SetFocus()
    $null = Wait-Until 'terminal key has focus' { $keyField.Current.HasKeyboardFocus }
    $keyField.GetCurrentPattern($value).SetValue('terminal-only-key')
    $null = Press-FocusedKey 0x09
    $null = Wait-Until 'terminal credentials ready' { Find-Element 'API key and session ID' }
    [IO.File]::WriteAllText((Join-Path $State 'list'), '')
    Click 'List commands'
    $null = Wait-Until 'the first terminal command' { Find-Element 'Read output for command 1' $button }
}
