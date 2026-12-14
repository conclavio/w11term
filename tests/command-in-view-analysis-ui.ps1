param([Parameter(Mandatory)][string]$Gui, [Parameter(Mandatory)][string]$Cli,
      [Parameter(Mandatory)][string]$State)
. (Join-Path $PSScriptRoot 'support/mixed-tab-layout.ps1')
. (Join-Path $PSScriptRoot 'support/analysis.ps1')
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
    $document = Wait-Until 'SSH document' {
        Find-Element ('Terminal ' + [char]0xb7 + ' palette-ssh') ([System.Windows.Automation.ControlType]::Document)
    }
    $scroll = $document.GetCurrentPattern([System.Windows.Automation.ScrollPattern]::Pattern)
    $scroll.SetScrollPercent(-1, 0)
    $null = Wait-Until 'viewport starts above the earlier failure' {
        $document.GetCurrentPattern([System.Windows.Automation.TextPattern]::Pattern).GetVisibleRanges()[0].GetText(-1).Contains('private-outside-command')
    }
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
    if (Test-Path -LiteralPath $env:W11TERM_TEST_COPY_FILE) { throw 'Review wrote to clipboard' }
} finally { Close-FixtureApp $app }
