param([Parameter(Mandatory)][string]$Gui, [Parameter(Mandatory)][string]$Cli,
      [Parameter(Mandatory)][string]$State)
. (Join-Path $PSScriptRoot 'support/mixed-tab-layout.ps1')
. (Join-Path $PSScriptRoot 'support/analysis.ps1')
$edit = [System.Windows.Automation.ControlType]::Edit
$value = [System.Windows.Automation.ValuePattern]::Pattern
$env:W11TERM_OPENROUTER_FIXTURE_PORT = [IO.File]::ReadAllText((Join-Path $State 'port'))
$base = "http://127.0.0.1:$env:W11TERM_OPENROUTER_FIXTURE_PORT/v1"
$arguments = @('--profiles', ('"' + $profiles + '"'), '--demo', '--cols', '120', '--rows', '32')
$makeDefault = 'Make default for new analyses'
$defaultLabel = 'Default for new analyses'
$send = 'Send reviewed request'

function Invoke-AnalysisLaunch([string]$Log, [scriptblock]$Check) {
    $app = Start-Process -FilePath $Gui -ArgumentList $arguments -WindowStyle Hidden -PassThru -RedirectStandardError (Join-Path $State $Log)
    try {
        $window = Wait-AnalysisWindow
        Press-Key 0x76
        $command = 'Draft a Bash command with OpenRouter'
        Set-Field 'Search commands' $command
        Invoke-PaletteResult $command
        & $Check
    } finally { Close-FixtureApp $app }
}

function Show-ModelSettings {
    $stateButton = Wait-Until 'provider settings have loaded' {
        foreach ($label in 'Model settings','Hide model settings') {
            $control = Find-Element $label $button
            if ($control -and $control.Current.IsEnabled) { return $label }
        }
    }
    if ($stateButton -eq 'Model settings') { Click $stateButton }
}

function Wait-RouterSettings([string]$Marker) {
    $null = Wait-Until "stored router key and model with '$Marker'" {
        (Find-Element $Marker) -and (Find-Element 'OpenRouter API key is stored with Windows protection') -and
            (Find-Element 'OpenRouter model ID' $edit) -and
            (Read-AnalysisField 'OpenRouter model ID') -ceq 'fixture/router' -and
            !(Find-Element 'OpenAI model ID' $edit) -and !(Find-Element 'Reviewed input') -and
            !(Find-Element $send $button)
    }
}

function Wait-DirectStartup {
    Show-ModelSettings
    $null = Wait-Until 'the saved direct endpoint and preferred model are selected on startup' {
        (Find-Element 'OpenAI compatible' ([System.Windows.Automation.ControlType]::TabItem)) -and
        (Find-Element $defaultLabel) -and (Find-Element 'Edit OpenAI connection' $button) -and
            (Read-AnalysisField 'OpenAI model ID') -ceq 'local-reviewer' -and
            (Read-AnalysisField 'OpenAI request preview') -ceq '' -and
            !(Find-Element 'OpenRouter model ID' $edit) -and !(Find-Element $send $button)
    }
}

Invoke-AnalysisLaunch 'gui.log' {
    Show-ModelSettings
    Set-MaskedKey 'OpenRouter API key' 'router-only-key'
    Click 'Save OpenRouter key'
    $null = Wait-Until 'router credential saved' { Find-Element 'OpenRouter API key saved' }
    Set-Field 'OpenRouter model ID' 'fixture/router'
    Click 'Save OpenRouter settings'
    $null = Wait-Until 'router model saved' { Find-Element 'OpenRouter settings saved' }
    Wait-RouterSettings $defaultLabel

    Click 'Use OpenAI'
    Set-Field 'OpenAI API base URL' $base
    Set-Field 'OpenAI model ID' 'local-reviewer'
    Set-MaskedKey 'OpenAI API key' 'direct-only-key'
    Click 'Save and use OpenAI'
    $null = Wait-Until 'saving the direct connection alone does not change the default' {
        (Find-Element 'Edit OpenAI connection' $button) -and (Find-Element $makeDefault $button) -and
            !(Find-Element $defaultLabel)
    }
    Click $makeDefault
    $null = Wait-Until 'the direct provider is now the startup default' {
        (Find-Element $defaultLabel) -and !(Find-Element $makeDefault $button)
    }
}

Invoke-AnalysisLaunch 'reopen.log' {
    Wait-DirectStartup
    Set-Field 'OpenAI request preview' 'Show disk usage'
    Click 'Review OpenAI request'
    $null = Wait-Until 'the restored endpoint and model are reviewable locally' {
        (Find-Element "Destination $base/chat/completions") -and
            (Find-Element 'Model local-reviewer') -and (Find-Element $send $button)
    }
    Click 'Use OpenRouter'
    Wait-RouterSettings $makeDefault
}

# A one-time switch must not replace the saved startup provider.
Invoke-AnalysisLaunch 'temporary-switch.log' { Wait-DirectStartup }

# Both files are inside the temporary directory supplied by this test.
$directKey = Join-Path $State 'data\openai.dpapi'
$offlineKey = Join-Path $State 'offline-openai.dpapi'
[IO.File]::Move($directKey, $offlineKey)
Invoke-AnalysisLaunch 'missing-key.log' {
    $null = Wait-Until 'a missing direct key requires an explicit provider choice' {
        (Find-Element 'Choose provider' ([System.Windows.Automation.ControlType]::TabItem)) -and
        (Find-Element 'Choose an analysis provider') -and (Find-Element 'Use OpenRouter' $button) -and
            (Find-Element 'Use OpenAI' $button) -and (Find-Element 'Use Open WebUI' $button)
    }
    foreach ($name in 'Review OpenRouter request','Review OpenAI request','Review Open WebUI request') {
        $review = Find-Element $name $button
        if ($review -and $review.Current.IsEnabled) { throw "Unexpected '$name' before provider selection" }
    }
    if ((Find-Element 'Reviewed input') -or (Find-Element $send $button)) {
        throw 'An unavailable default restored an approval'
    }
    Click 'Use OpenRouter'
    Wait-RouterSettings $makeDefault
    Click $makeDefault
    Wait-RouterSettings $defaultLabel
}

# Restoring the old endpoint must not override the new explicit choice.
[IO.File]::Move($offlineKey, $directKey)
Invoke-AnalysisLaunch 'router-default.log' {
    Show-ModelSettings
    Wait-RouterSettings $defaultLabel
    Set-Field 'OpenRouter request preview' 'Show disk usage'
    Click 'Review OpenRouter request'
    $null = Wait-Until 'router review uses the saved model and endpoint' {
        (Find-Element "Destination http://127.0.0.1:$env:W11TERM_OPENROUTER_FIXTURE_PORT/api/v1/chat/completions") -and
            (Find-Element 'Model fixture/router') -and (Find-Element $send $button)
    }
}
