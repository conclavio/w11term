param([Parameter(Mandatory)][string]$Gui, [Parameter(Mandatory)][string]$Cli,
      [Parameter(Mandatory)][string]$State)
. (Join-Path $PSScriptRoot 'support/mixed-tab-layout.ps1')
. (Join-Path $PSScriptRoot 'support/analysis.ps1')
$edit = [System.Windows.Automation.ControlType]::Edit
$value = [System.Windows.Automation.ValuePattern]::Pattern
$providerKey = 'sk-or-v1-w11term-fixture'
$env:W11TERM_OPENROUTER_FIXTURE_PORT = [IO.File]::ReadAllText((Join-Path $State 'port'))
$peer = [IO.File]::ReadAllText((Join-Path $State 'peer'))
$preview = 'OpenRouter request preview'
$followUp = 'Ask a follow-up'
$question = 'Why did the retry fail?'
$send = 'Send reviewed request'
$app = Start-Process -FilePath $Gui -ArgumentList @('--profiles',('"' + $profiles + '"'),'--profile','palette-ssh','--cols','120','--rows','30') -WindowStyle Hidden -PassThru -RedirectStandardError (Join-Path $State 'gui.log')
try {
    $window = Wait-AnalysisWindow
    $null = Wait-Until 'control pipe' { Test-Path -LiteralPath (Get-ControlManifestPath $app.Id) }
    $pane = (Sessions | Where-Object label -eq 'palette-ssh').id
    Wait-Focus $pane
    Wait-Text $pane 'tracked start'
    Run-Palette 'Explain last command output with OpenRouter' -Enter
    $null = Wait-Until 'only the completed baseline is selected' {
        $text = Read-AnalysisField $preview
        $text.Contains('baseline detail') -and !$text.Contains('tracked start')
    }
    Set-MaskedKey
    Click 'Save OpenRouter key'
    $null = Wait-Until 'protected fixture key saved' { Find-Element 'OpenRouter API key saved' }
    Set-Field 'OpenRouter model ID' 'fixture/model'
    Set-Field 'Question or context (optional)' 'What is the baseline?'
    Click 'Review OpenRouter request'
    $null = Wait-Until 'baseline review ready' { Find-Element $send $button }
    [IO.File]::WriteAllText((Join-Path $State 'approved-0'), '')
    Click $send
    $null = Wait-Until 'baseline reviewed' { Find-Element 'Baseline received' }

    Set-Field $followUp $question
    Click 'Track running command'
    Click 'Stop tracking command'
    $null = Wait-Until 'cancelling preserves the draft without attaching anything' {
        (Find-Element 'Track running command' $button) -and !(Find-Element $preview $edit) -and
            (Read-AnalysisField $followUp) -ceq $question
    }
    Click 'Review follow-up'
    $null = Wait-Until 'question-only review before tracking again' { Find-Element $send $button }
    Click 'Track running command'
    $null = Wait-Until 'tracking the active capture again' { Find-Element 'Stop tracking command' $button }
    [IO.File]::Delete((Join-Path $peer 'hold-shell-output'))
    Wait-Text $pane 'newer success'
    $null = Wait-Until 'completion in the hidden SSH tab offers an explicit attachment' {
        $attach = Find-Element 'Attach tracked result' $button
        $attach -and $attach.Current.IsEnabled -and !(Find-Element $preview $edit) -and
            (Find-Element $send $button)
    }
    Click 'Attach tracked result'
    $null = Wait-Until 'only the tracked command is staged alongside the original question' {
        $text = Read-AnalysisField $preview
        $text.Contains('exit 17') -and $text.Contains('tracked start') -and $text.Contains('tracked end') -and
            $text -notmatch 'baseline detail|newer success|hidden-secret|private-argument' -and
            (Read-AnalysisField $followUp) -ceq $question -and !(Find-Element $send $button)
    }
    Click 'Review follow-up'
    $null = Wait-Until 'follow-up review ready' { Find-Element $send $button }
    [IO.File]::WriteAllText((Join-Path $State 'approved-1'), '')
    Click $send
    $null = Wait-Until 'the approved follow-up was received' { Find-Element 'Tracked result received' }
} finally { Close-FixtureApp $app }
