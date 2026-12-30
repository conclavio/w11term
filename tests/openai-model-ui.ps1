param([Parameter(Mandatory)][string]$Gui, [Parameter(Mandatory)][string]$Cli,
      [Parameter(Mandatory)][string]$State)
. (Join-Path $PSScriptRoot 'support/mixed-tab-layout.ps1')
. (Join-Path $PSScriptRoot 'support/analysis.ps1')
$edit = [System.Windows.Automation.ControlType]::Edit
$value = [System.Windows.Automation.ValuePattern]::Pattern
$env:W11TERM_OPENROUTER_FIXTURE_PORT = [IO.File]::ReadAllText((Join-Path $State 'port'))
$base = "http://127.0.0.1:$env:W11TERM_OPENROUTER_FIXTURE_PORT/v1"
$routerKey = Join-Path $env:W11TERM_DATA_DIR 'openrouter-key.dpapi'
$routerPrefs = Join-Path $env:W11TERM_DATA_DIR 'openrouter.json'
$directKey = Join-Path $env:W11TERM_DATA_DIR 'openai.dpapi'
$send = 'Send reviewed request'
$draft = 'Show disk usage'

function Get-FixtureDigest([string]$Path) {
    $sha = [Security.Cryptography.SHA256]::Create()
    try { [Convert]::ToBase64String($sha.ComputeHash([IO.File]::ReadAllBytes($Path))) }
    finally { $sha.Dispose() }
}

function Wait-DirectDraft {
    $null = Wait-Until 'direct endpoint and model with the same draft but no prior approval' {
        (Find-Element 'Edit OpenAI connection' $button) -and
            (Read-AnalysisField 'OpenAI model ID') -ceq 'gpt-4.1' -and
            (Read-AnalysisField 'OpenAI request preview') -ceq $draft -and
            !(Find-Element 'OpenRouter model ID' $edit) -and !(Find-Element 'Require Zero Data Retention routing') -and
            !(Find-Element 'Reviewed input') -and !(Find-Element $send $button)
    }
}

function Review-DirectDraft {
    Click 'Review OpenAI request'
    $null = Wait-Until 'review identifies the exact custom destination and model' {
        (Find-Element 'OpenAI compatible' ([System.Windows.Automation.ControlType]::TabItem)) -and
        (Find-Element "Destination $base/chat/completions") -and (Find-Element 'Model gpt-4.1') -and
            ((Get-NativeTextLabels) -like 'OpenAI compatible*') -and (Find-Element $send $button) -and
            !((Get-NativeTextLabels) -like 'OpenRouter catalog*') -and
            !((Get-NativeTextLabels) -like 'OpenAI standard rates*') -and
            !((Get-NativeTextLabels) -like 'Estimated output at the reply limit*')
    }
}

$app = Start-Process -FilePath $Gui -ArgumentList @('--profiles', ('"' + $profiles + '"'), '--demo', '--cols', '120', '--rows', '32') -WindowStyle Hidden -PassThru -RedirectStandardError (Join-Path $State 'gui.log')
try {
    $window = Wait-AnalysisWindow
    Press-Key 0x76
    $command = 'Draft a Bash command with OpenRouter'
    Set-Field 'Search commands' $command
    Invoke-PaletteResult $command
    Set-MaskedKey 'OpenRouter API key' 'router-only-key'
    Click 'Save OpenRouter key'
    $null = Wait-Until 'router credential saved' { Find-Element 'OpenRouter API key saved' }
    [IO.File]::WriteAllText((Join-Path $State 'catalog'), '')
    Click 'Refresh model catalog'
    $null = Wait-Until 'catalog loaded' { Find-Element 'Loaded 3 OpenRouter models' }
    $facts = 'OpenRouter catalog*1,048,576 context tokens*$2.50 input / $10.00 output per 1M tokens*Rates vary by condition'
    Set-Field 'OpenRouter model ID' 'fixture/router'
    $null = Wait-Until 'catalog context and base pricing match the exact ID' { (Get-NativeTextLabels) -like $facts }
    Set-Field 'OpenRouter model ID' 'fixture/other'
    $null = Wait-Until 'missing rates do not inherit a previous price' { !((Get-NativeTextLabels) -like 'OpenRouter catalog*') }
    $null = Select-NativeComboItem 'Minimum model context' '1M+ tokens' -Close
    $null = Wait-Until 'only a reported million-token model remains and the manual ID stays intact' {
        (Find-Element '1 of 3 models') -and (Read-AnalysisField 'OpenRouter model ID') -ceq 'fixture/other' -and
            !((Get-NativeTextLabels) -like 'OpenRouter catalog*')
    }
    Set-Field 'Filter OpenRouter models' 'other'
    $null = Wait-Until 'text search combines with the context filter' { Find-Element '0 of 3 models' }
    $null = Select-NativeComboItem 'Minimum model context' 'Any context' -Close
    $null = Wait-Until 'resetting the floor includes models with unknown sizes' { Find-Element '1 of 3 models' }
    Set-Field 'Filter OpenRouter models' ''
    $null = Select-NativeComboItem 'Sort OpenRouter models' 'Lowest input rate' -Close
    $dot = ' ' + [char]0xb7 + ' '
    $null = Select-NativeComboItem 'OpenRouter model catalog' ('$0.25/1M' + $dot + 'Value' + $dot + 'fixture/value') -Close
    $null = Wait-Until 'the price label is separate from the selected model ID' {
        (Read-AnalysisField 'OpenRouter model ID') -ceq 'fixture/value'
    }
    $null = Select-NativeComboItem 'Sort OpenRouter models' 'Lowest output rate' -Close
    if ((Read-AnalysisField 'OpenRouter model ID') -cne 'fixture/value') { throw 'Sort changed model ID' }
    Set-Field 'Filter OpenRouter models' '^fixture !nightly'
    $null = Select-NativeComboItem 'Minimum model context' '1M+ tokens' -Close
    $null = Wait-Until 'search and context exclude the selected model' { Find-Element '1 of 3 models' }
    [IO.File]::WriteAllText((Join-Path $State 'refresh'), '')
    Click 'Refresh model catalog'
    $null = Wait-Until 'refresh respects the search, token floor and manual model ID' {
        (Find-Element '1 of 4 models') -and
            (Read-AnalysisField 'Filter OpenRouter models') -ceq '^fixture !nightly' -and
            (Read-AnalysisField 'OpenRouter model ID') -ceq 'fixture/value'
    }
    $null = Select-NativeComboItem 'OpenRouter model catalog' ('$10.00/1M' + $dot + 'Lab' + $dot + 'fixture/router') -Close
    $null = Wait-Until 'output rate sort selects the intended model' {
        (Read-AnalysisField 'OpenRouter model ID') -ceq 'fixture/router'
    }
    Click 'Save OpenRouter settings'
    $null = Wait-Until 'router model saved' { Find-Element 'OpenRouter settings saved' }
    $keyHash = Get-FixtureDigest $routerKey
    $prefsHash = Get-FixtureDigest $routerPrefs
    Set-Field 'OpenRouter request preview' $draft
    Click 'Review OpenRouter request'
    $null = Wait-Until 'router review targets the loopback fixture' {
        (Find-Element "Destination http://127.0.0.1:$env:W11TERM_OPENROUTER_FIXTURE_PORT/api/v1/chat/completions") -and
            (Find-Element 'Model fixture/router') -and (Find-Element $send $button) -and
            @((Get-NativeTextLabels) -like $facts).Count -eq 1
    }

    Click 'Use OpenAI'
    if ((Read-AnalysisField 'OpenAI API base URL') -cne 'https://api.openai.com/v1') {
        throw 'First use did not offer the official API base URL'
    }
    # Save a dummy credential for a local review. Never list models or send
    # a request until the destination has been changed to the loopback server.
    Set-Field 'OpenAI model ID' 'gpt-4.1'
    Set-MaskedKey 'OpenAI API key' 'local-review-only'
    Click 'Save and use OpenAI'
    Wait-DirectDraft
    $standard = 'OpenAI standard rates * $2.00 input / $8.00 output per 1M tokens'
    $null = Wait-Until 'manual IDs have local prices before a catalog refresh' {
        (Find-Element 'OpenAI assistance' ([System.Windows.Automation.ControlType]::TabItem)) -and
        (Get-NativeTextLabels) -like $standard
    }
    Click 'Review OpenAI request'
    $null = Wait-Until 'the official destination has the same rates and output estimate' {
        $labels = Get-NativeTextLabels
        (Find-Element 'Destination https://api.openai.com/v1/chat/completions') -and
            @($labels -like $standard).Count -eq 1 -and
            ($labels -like 'Estimated output at the reply limit * $0.032768 *')
    }
    Click 'Edit OpenAI connection'
    Set-Field 'OpenAI API base URL' $base
    # The model name alone must never trigger direct OpenAI pricing.
    Set-Field 'OpenAI model ID' 'gpt-4.1'
    $null = Wait-Until 'the direct API requires its own credential' {
        $save = Find-Element 'Save and use OpenAI' $button
        $save -and !$save.Current.IsEnabled
    }
    Set-MaskedKey 'OpenAI API key' 'direct-only-key'
    Click 'Save and use OpenAI'
    Wait-DirectDraft
    if ([Text.Encoding]::ASCII.GetString([IO.File]::ReadAllBytes($directKey)).Contains('direct-only-key')) {
        throw 'The direct key was written in plaintext'
    }
    Review-DirectDraft
    Click 'Use OpenRouter'
    $null = Wait-Until 'router settings return without restoring either review' {
        (Find-Element 'OpenRouter assistance' ([System.Windows.Automation.ControlType]::TabItem)) -and
        (Find-Element 'OpenRouter API key is stored with Windows protection') -and
            (Read-AnalysisField 'OpenRouter model ID') -ceq 'fixture/router' -and
            (Find-Element 'Require Zero Data Retention routing') -and !(Find-Element 'Reviewed input') -and
            !(Find-Element $send $button)
    }
    Click 'Use OpenAI'
    Wait-DirectDraft
    Review-DirectDraft
    [IO.File]::WriteAllText((Join-Path $State 'approved'), '')
    Click $send
    $null = Wait-Until 'only the reviewed direct request returned an answer' { Find-Element 'Direct answer' }

    Click 'Model settings'
    Click 'Forget OpenAI connection'
    Click 'Confirm forget OpenAI'
    $null = Wait-Until 'forgetting direct credentials leaves the provider unavailable without falling back' {
        !(Test-Path -LiteralPath $directKey) -and (Find-Element 'Use OpenRouter' $button) -and
            (Find-Element 'Use OpenAI' $button) -and !(Find-Element 'OpenRouter model ID' $edit) -and
            !(Find-Element $send $button)
    }
    if ((Get-FixtureDigest $routerKey) -cne $keyHash -or
        (Get-FixtureDigest $routerPrefs) -cne $prefsHash) {
        throw 'Switching providers or forgetting the direct connection changed the router key or preferences'
    }
} finally {
    Close-FixtureApp $app
}
