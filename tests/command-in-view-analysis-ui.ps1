param([Parameter(Mandatory)][string]$Gui, [Parameter(Mandatory)][string]$Cli,
      [Parameter(Mandatory)][string]$State)
. (Join-Path $PSScriptRoot 'support/mixed-tab-layout.ps1')
. (Join-Path $PSScriptRoot 'support/analysis.ps1')
$keymap.shortcuts.explain_command_in_view = 'F13'
$keymap.shortcuts.collect_command_in_view = 'F14'
[IO.File]::WriteAllText($env:W11TERM_SETTINGS_PATH, ($keymap | ConvertTo-Json))
$edit = [System.Windows.Automation.ControlType]::Edit
$value = [System.Windows.Automation.ValuePattern]::Pattern
$env:W11TERM_OPENROUTER_FIXTURE_PORT = [IO.File]::ReadAllText((Join-Path $State 'port'))
$env:W11TERM_TEST_COPY_FILE = Join-Path $State 'clipboard-write'
$providerKey = 'sk-or-v1-w11term-fixture'
$preview = 'OpenRouter request preview'
$question = 'Question or context (optional)'
$app = Start-Process -FilePath $Gui -ArgumentList @('--profiles',('"' + $profiles + '"'),'--profile','palette-ssh','--cols','120','--rows','30') -WindowStyle Hidden -PassThru -RedirectStandardError (Join-Path $State 'gui.log')
try {
    $window = Wait-AnalysisWindow
    $null = Wait-Until 'control pipe' { Test-Path -LiteralPath (Get-ControlManifestPath $app.Id) }
    $pane = (Sessions | Where-Object label -eq 'palette-ssh').id
    Wait-Focus $pane
    Wait-Text $pane 'ssh-live-tail'
    Set-NativeTerminalScroll 'palette-ssh' 0 'private-outside-command'
    Press-Key 0x7d # F14 collects the command under the viewport.
    $null = Wait-CheckBox 'Collect shell command 3' On
    $null = Wait-CheckBox 'Collect shell command 2' Off
    $null = Wait-CheckBox 'Collect shell command 1' Off
    $null = Wait-CheckBox 'Include command lines' Off
    Click 'Add to scratchpad'
    Click 'Edit scratchpad result 1'
    $null = Wait-Until 'only the chosen command and offscreen lines are in the local reading' {
        $reading = Read-AnalysisField 'Scratchpad result 1'
        $reading.Contains('exit 23') -and $reading.Contains('older offscreen detail') -and
            $reading -notmatch 'private-|hidden-secret|retry detail|newest success' -and
            !(Find-Element 'Review scratchpad check 1 again' $button) -and !(Find-Element 'Send reviewed request' $button)
    }
    Set-Field 'Scratchpad result 1' 'scrubbed result'
    Click 'Go back in active view'
    Wait-Focus $pane
    $action = 'Add command output in view to SSH scratchpad'
    $field = Open-Palette $action
    $field.GetCurrentPattern($value).SetValue($action)
    Invoke-PaletteResult "$action    F14"
    $null = Wait-Until 'the palette follows the same command and preserves the edit' {
        (Read-AnalysisField 'Scratchpad result 1') -ceq 'scrubbed result' -and
            !(Find-Element 'Edit scratchpad result 2' $button) -and !(Find-Element 'Add to scratchpad' $button)
    }
    Click 'Remove scratchpad result 1'
    $null = Wait-Until 'the result is gone' { !(Find-Element 'Edit scratchpad result 1' $button) }
    Click 'Back to SSH pane'
    Wait-Focus $pane
    Run-Palette 'Explain visible pane with OpenRouter' -Enter
    $null = Wait-Until 'the viewport includes the surrounding text' {
        $body = Read-AnalysisField $preview
        $body.Contains('private-outside-command') -and !$body.Contains('older offscreen detail')
    }
    Set-MaskedKey
    Click 'Save OpenRouter key'
    $null = Wait-Until 'saved fixture key' { Find-Element 'OpenRouter API key saved' }
    Set-Field 'OpenRouter model ID' 'fixture/model'
    Set-Field $preview 'viewport edit'
    Set-Field $question 'Which step failed?'
    Click 'Command in view'
    $null = Wait-Until 'the earlier captured command includes offscreen lines and no surrounding text or arguments' {
        $body = Read-AnalysisField $preview
        $body.Contains('exit 23') -and $body.Contains('older failure') -and
            $body.Contains('older offscreen detail') -and $body -notmatch 'private-|hidden-secret|newest success|viewport edit'
    }
    Click 'Include command line'
    $null = Wait-Until 'the optional command line belongs to the earlier capture' {
        (Read-AnalysisField $preview).Contains('build --private-argument')
    }
    Click 'Remove command line'
    $null = Wait-Until 'removed private arguments' { !(Read-AnalysisField $preview).Contains('private-argument') }
    $earlier = (Read-AnalysisField $preview).Replace('older failure', 'earlier [edited]')
    Set-Field $preview $earlier
    Click 'Last command output'
    $null = Wait-Until 'the last command is still a distinct option' {
        $body = Read-AnalysisField $preview
        $body.Contains('newest success') -and $body.Contains('exit 0') -and $body -notmatch 'earlier|older|private-'
    }
    Set-Field $preview 'latest edit'
    Click 'Review OpenRouter request'
    $null = Wait-Until 'the latest draft has been reviewed' { Find-Element 'Send reviewed request' $button }
    Click 'Visible pane'
    $null = Wait-Until 'switching restores the screen draft and revokes approval' {
        !(Find-Element 'Send reviewed request' $button) -and (Read-AnalysisField $preview) -ceq 'viewport edit'
    }
    Click 'Command in view'
    $null = Wait-Until 'the edited failure and question return together' {
        (Read-AnalysisField $preview) -ceq $earlier -and (Read-AnalysisField $question) -ceq 'Which step failed?'
    }
    Click 'Review OpenRouter request'
    $null = Wait-Until 'earlier command approval available' { Find-Element 'Send reviewed request' $button }
    [IO.File]::WriteAllText((Join-Path $State 'approved-0'), '')
    Click 'Send reviewed request'
    $null = Wait-Until 'only the earlier command was submitted' {
        (Find-Element 'Earlier command received') -and !(Find-Element 'Command in view' $button)
    }
    Set-Field 'Ask a follow-up' 'What happened on the retry?'
    Click 'Review follow-up'
    $null = Wait-Until 'existing approval before attaching more output' { Find-Element 'Send reviewed request' $button }
    Click "Go to source pane $pane"
    Wait-Focus $pane
    Set-NativeTerminalScroll 'palette-ssh' 70 'retry row'
    Run-Palette 'Attach command in view to OpenRouter follow-up' -Enter
    $null = Wait-Until 'the scrolled retry preserves the question and revokes prior approval' {
        $body = Read-AnalysisField $preview
        $body.Contains('exit 7') -and $body.Contains('retry detail') -and
            $body -notmatch 'private-|hidden-secret|older failure|newest success' -and
            (Read-AnalysisField 'Ask a follow-up') -ceq 'What happened on the retry?' -and
            !(Find-Element 'Send reviewed request' $button)
    }
    Click 'Include command line'
    $null = Wait-Until 'the command belongs to the retry' {
        (Read-AnalysisField $preview).Contains('retry --private-argument')
    }
    Click 'Remove command line'
    $null = Wait-Until 'retry arguments removed' { !(Read-AnalysisField $preview).Contains('private-argument') }
    Click 'Review follow-up'
    $null = Wait-Until 'reviewed the attached command' { Find-Element 'Send reviewed request' $button }
    [IO.File]::WriteAllText((Join-Path $State 'approved-1'), '')
    Click 'Send reviewed request'
    $null = Wait-Until 'received a reply in the original conversation' { Find-Element 'Retry received' }
    Click "Go to source pane $pane"
    Wait-Focus $pane
    Set-NativeTerminalScroll 'palette-ssh' 0 'private-outside-command'
    Press-Key 0x7c # F13 opens a fresh draft for the visible command.
    $null = Wait-Until 'shortcut previews only the scrolled capture, without previous edits or approval' {
        $body = Read-AnalysisField $preview
        $body.Contains('older failure') -and $body.Contains('older offscreen detail') -and
            $body -notmatch 'earlier \[edited\]|private-|newest success' -and
            !(Find-Element 'Send reviewed request' $button)
    }
    Click 'Last command output'
    $null = Wait-Until 'latest still opens from the direct shortcut' {
        (Read-AnalysisField $preview).Contains('newest success')
    }
    Click 'Command in view'
    $null = Wait-Until 'the earlier capture returns' { (Read-AnalysisField $preview).Contains('older failure') }
    Click 'Refresh analysis preview'
    $null = Wait-Until 'refresh keeps the earlier ID and exit status' {
        $body = Read-AnalysisField $preview
        $body.Contains('exit 23') -and $body.Contains('older offscreen detail') -and !$body.Contains('newest success')
    }
    Press-Key 0x77 # F8 returns to the same SSH pane.
    Wait-Focus $pane
    $field = Open-Palette 'Explain command in view with OpenRouter'
    $field.GetCurrentPattern($value).SetValue('Explain command in view with OpenRouter')
    Invoke-PaletteResult 'Explain command in view with OpenRouter    F13'
    $null = Wait-Until 'palette opens the same scrolled capture' {
        (Read-AnalysisField $preview).Contains('older offscreen detail')
    }
    if (Test-Path -LiteralPath $env:W11TERM_TEST_COPY_FILE) { throw 'Review wrote to clipboard' }
} finally { Close-FixtureApp $app }
