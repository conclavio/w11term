param([Parameter(Mandatory)][string]$Gui, [Parameter(Mandatory)][string]$Cli,
      [Parameter(Mandatory)][string]$State)
. (Join-Path $PSScriptRoot 'support/mixed-tab-layout.ps1')
. (Join-Path $PSScriptRoot 'support/analysis.ps1')
$edit = [System.Windows.Automation.ControlType]::Edit
$value = [System.Windows.Automation.ValuePattern]::Pattern
$providerKey = 'sk-or-v1-w11term-fixture'
$env:W11TERM_OPENROUTER_FIXTURE_PORT = [IO.File]::ReadAllText((Join-Path $State 'port'))
$preview = 'OpenRouter request preview'
$attach = 'Attach CPU section to follow-up'
$question = 'How do these readings relate?'
$dot = ' ' + [char]0xb7 + ' '
$report = Join-Path $State 'private-health.json'
$launch = @('--profiles', ('"' + $profiles + '"'), '--open-health-snapshot', ('"' + $report + '"'))
$app = Start-Process -FilePath $Gui -ArgumentList $launch -WindowStyle Hidden -PassThru -RedirectStandardError (Join-Path $State 'gui.log')
try {
    $window = Wait-InputWindow
    Set-NativeExpansion 'Memory' $true
    Click 'Review Memory section'
    $null = Wait-Until 'the draft includes only the saved Memory section' {
        $text = Read-AnalysisField $preview
        $text.Contains('6.0 MiB available of 8.0 MiB') -and $text -notmatch 'CPU 0|private-'
    }
    Set-MaskedKey
    Click 'Save OpenRouter key'
    $null = Wait-Until 'local test key saved' { Find-Element 'OpenRouter API key saved' }
    Set-Field 'OpenRouter model ID' 'fixture/model'
    Set-Field 'Question or context (optional)' 'How much memory is available?'
    Click 'Review OpenRouter request'
    $null = Wait-Until 'initial review ready' { Find-Element 'Send reviewed request' $button }
    [IO.File]::WriteAllText((Join-Path $State 'approved-0'), 'yes')
    Click 'Send reviewed request'
    $null = Wait-Until 'reply alongside the saved snapshot' {
        (Find-Element 'Memory received') -and (Find-Element 'Saved SSH Health snapshot')
    }
    Set-Field 'Ask a follow-up' $question
    Click 'Review follow-up'
    $null = Wait-Until 'plain question reviewed' { Find-Element 'Send reviewed request' $button }
    Set-NativeExpansion 'CPU' $true
    Click $attach
    $null = Wait-Until 'CPU is staged without replacing the question or keeping the previous approval' {
        $offer = Find-Element $attach $button
        $text = Read-AnalysisField $preview
        (Find-Element 'Attached SSH Health section') -and $offer -and !$offer.Current.IsEnabled -and
            $text.Contains("CPU 0${dot}97%") -and $text.Contains("CPU 1${dot}27%") -and
            $text -notmatch 'Memory|MiB|private-' -and (Read-AnalysisField 'Ask a follow-up') -ceq $question -and
            !(Find-Element 'Send reviewed request' $button)
    }
    Set-Field $preview 'discarded edit'
    Click 'Remove Health section'
    $null = Wait-Until 'removal makes the original section available again' {
        $offer = Find-Element $attach $button
        $offer -and $offer.Current.IsEnabled -and !(Find-Element 'Attached SSH Health section')
    }
    Click $attach
    $null = Wait-Until 'reattaching starts from the saved data' {
        (Read-AnalysisField $preview).Contains("CPU 1${dot}27%")
    }
    Set-Field $preview 'CPU 0 at 97% after editing'
    Click 'Review follow-up'
    $null = Wait-Until 'edited CPU evidence reviewed' { Find-Element 'Send reviewed request' $button }
    [IO.File]::WriteAllText((Join-Path $State 'approved-1'), 'yes')
    Click 'Send reviewed request'
    $null = Wait-Until 'the edited follow-up was accepted' { Find-Element 'Edited CPU received' }
    if ((Control @('list')).sessions.Count -ne 0) { throw 'Reviewing saved sections started a shell' }
} finally { Close-FixtureApp $app }
