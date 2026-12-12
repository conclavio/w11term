param([Parameter(Mandatory)][string]$Gui, [Parameter(Mandatory)][string]$Cli,
      [Parameter(Mandatory)][string]$State)
. (Join-Path $PSScriptRoot 'support/mixed-tab-layout.ps1')

function Request-FixtureClose {
    $app.Refresh()
    if ($app.MainWindowHandle -ne $window -or
        ![FixtureMessages]::PostMessage($window, 0x10, [UIntPtr]::Zero, [IntPtr]::Zero)) {
        throw 'Could not send WM_CLOSE to the fixture window'
    }
    Wait-Until 'window confirmation for the hidden SFTP draft' {
        Find-Element 'Discard and close' $button -Visible
    }
}

function Wait-Filename {
    $root = [System.Windows.Automation.AutomationElement]::FromHandle($window)
    $byId = [System.Windows.Automation.PropertyCondition]::new(
        [System.Windows.Automation.AutomationElement]::AutomationIdProperty, 'sftp-editor-filename')
    Wait-Until 'new file name editor' {
        $field = $root.FindFirst([System.Windows.Automation.TreeScope]::Descendants, $byId)
        if ($field -and $field.Current.IsEnabled) {
            $field.GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern)
        }
    }
}

$app = Start-Process -FilePath $Gui -ArgumentList @('--profiles',('"' + $profiles + '"'),'--profile','palette-ssh','--cols','145','--rows','36') -WindowStyle Hidden -PassThru -RedirectStandardError (Join-Path $State 'gui.log')
try {
    # Keep the process handle open for the Windows PowerShell exit-code check.
    $null = $app.Handle
    $window = Wait-InputWindow
    $null = Wait-Until 'control pipe' { Test-Path -LiteralPath (Get-ControlManifestPath $app.Id) }
    $ssh = @(Sessions)[0]
    Wait-Text $ssh.id 'src/trace.rs'
    Run-Palette 'Pin tab'
    $null = Wait-Until 'pinned SSH tab' { Find-Element 'Pinned: palette-ssh' ([System.Windows.Automation.ControlType]::TabItem) }
    Run-Palette 'Open files here'
    Invoke-SftpFolderAction ('New text file' + [char]0x2026)
    (Wait-Filename).SetValue('still-editing.txt')
    Invoke-Button (Wait-Until 'stash file' { Find-Element 'Close editor' $button })
    Run-PaletteAfterDialog 'SFTP files'
    $null = Wait-Until 'drawer closed' { !(Find-Element 'Resume draft' $button) }
    $local = (Control @('open','--profile','Palette PowerShell','--activate')).pane
    Wait-Focus $local
    $field = Open-Palette 'hidden SFTP draft'
    $field.GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern).SetValue('still-editing.txt')
    $sep = ' ' + [char]0xb7 + ' '
    Invoke-PaletteResult ("Resume SFTP draft" + $sep + 'still-editing.txt' + $sep + 'palette-ssh' + $sep + "pane $($ssh.id)") -Enter
    Wait-Focus $ssh.id
    if ((Wait-Filename).Current.Value -cne 'still-editing.txt') { throw 'Palette selected the wrong draft' }
    Invoke-Button (Wait-Until 'stash resumed file' { Find-Element 'Close editor' $button })
    Run-PaletteAfterDialog 'SFTP files'
    $null = Wait-Until 'drawer closed after palette resume' { !(Find-Element 'Resume draft' $button) }
    $null = Control @('focus-pane','--pane',"$local")
    Wait-Focus $local
    $null = Request-FixtureClose
    Invoke-Button (Wait-Until 'cancel window close' { Find-Element 'Cancel' $button -Visible })
    $null = Wait-Until 'window still open' { !(Find-Element 'Discard and close' $button) }
    Wait-Focus $local
    # Wait for the modal to finish closing and resume from a non-terminal tab.
    Run-PaletteAfterDialog 'Settings'
    $null = Wait-Until 'Settings selected' { Find-Element 'Settings' ([System.Windows.Automation.ControlType]::TabItem) }
    $null = Request-FixtureClose
    Invoke-Button (Wait-Until 'resume the pinned draft from the close dialog' { Find-Element 'Resume draft' $button -Visible })
    Wait-Focus $ssh.id
    if ((Wait-Filename).Current.Value -cne 'still-editing.txt') { throw 'Window close lost the draft' }
    Invoke-Button (Wait-Until 'stash again' { Find-Element 'Close editor' $button })
    Run-PaletteAfterDialog 'SFTP files'
    $null = Wait-Until 'file drawer closed again' { !(Find-Element 'Resume draft' $button) }
    Invoke-Button (Request-FixtureClose)
    if (!$app.WaitForExit(10000)) { throw 'Confirmed window close did not exit' }
    if ($app.ExitCode -ne 0) { throw "Confirmed window close exited with code [$($app.ExitCode)]" }
} finally {
    Close-FixtureApp $app
}
