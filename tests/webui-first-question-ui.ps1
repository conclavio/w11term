param([Parameter(Mandatory)][string]$Gui, [Parameter(Mandatory)][string]$Cli,
      [Parameter(Mandatory)][string]$State)
. (Join-Path $PSScriptRoot 'support/mixed-tab-layout.ps1')
. (Join-Path $PSScriptRoot 'support/analysis.ps1')
$edit = [System.Windows.Automation.ControlType]::Edit
$value = [System.Windows.Automation.ValuePattern]::Pattern
$env:W11TERM_OPENROUTER_FIXTURE_PORT = [IO.File]::ReadAllText((Join-Path $State 'port'))
$providerKey = 'sk-or-v1-w11term-fixture'
$history = 'Open WebUI history' + [char]0x2026
$preview = 'OpenRouter request preview'
$question = 'Question or context (optional)'
function Read-Preview {
    (Find-Element $preview $edit).GetCurrentPattern($value).Current.Value
}
function Mask-Value([string]$Text) {
    Click ('Redact text' + [char]0x2026)
    Set-Field 'Text to redact' $Text
    Click 'Replace all'
    $null = Wait-Until 'masked preview' { (Read-Preview).Contains('[redacted]') }
    Click 'Done redacting'
}
$app = Start-Process -FilePath $Gui -ArgumentList @('--profiles', ('"' + $profiles + '"'), '--demo', '--cols', '120', '--rows', '32') -WindowStyle Hidden -PassThru -RedirectStandardError (Join-Path $State 'gui.log')
try {
    $window = Wait-AnalysisWindow
    Press-Key 0x76
    $command = 'Explain visible pane with OpenRouter'
    Set-Field 'Search commands' $command
    Invoke-PaletteResult $command
    Set-MaskedKey
    Click 'Save OpenRouter key'
    $null = Wait-Until 'saved provider key' { Find-Element 'OpenRouter API key saved' }
    Set-Field 'OpenRouter model ID' 'fixture/model'
    Set-Field $preview 'current private-host'
    Set-Field $question 'Does it still apply?'
    Click $history
    Set-Field 'Open WebUI connection name' 'Lab'
    Set-Field 'Open WebUI server URL' "http://127.0.0.1:$env:W11TERM_OPENROUTER_FIXTURE_PORT/local"
    Set-MaskedKey 'Open WebUI API key' 'webui-test-7'
    Click 'Save Open WebUI connection'
    Click 'Browse chats'
    Click 'Open chat Private title'
    (Wait-CheckBox 'Include chat message 14' On).Toggle()
    $null = Wait-CheckBox 'Include chat message 14' Off
    Click 'Attach to first question'
    $null = Wait-Until 'only the checked message appears beside the original question' {
        (Read-Preview).Contains('Check the queue') -and !(Read-Preview).Contains('private-question') -and
            (Find-Element $question $edit).GetCurrentPattern($value).Current.Value -ceq 'Does it still apply?'
    }
    Mask-Value 'queue'
    Click 'Edit terminal text'
    $null = Wait-Until 'untouched pane text' { (Read-Preview) -ceq 'current private-host' }
    Mask-Value 'private-host'
    Click 'Review OpenRouter request'
    $null = Wait-Until 'both previews are ready' { Find-Element 'Send reviewed request' $button }
    Click 'Edit excerpt'
    $null = Wait-Until 'switch invalidates approval and preserves the chat mask' {
        (Read-Preview).Contains('Check the [redacted]') -and !(Find-Element 'Send reviewed request' $button)
    }
    Click 'Review OpenRouter request'
    $null = Wait-Until 'new approval' { Find-Element 'Send reviewed request' $button }
    [IO.File]::WriteAllText((Join-Path $State 'approved'), '')
    Click 'Send reviewed request'
    $null = Wait-Until 'first reply with both sources' {
        (Find-Element 'Checked both sources') -and (Find-Element 'Ask a follow-up' $edit) -and
            !(Find-Element 'Edit terminal text' $button)
    }
} finally {
    Close-FixtureApp $app
}
