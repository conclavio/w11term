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
function Assert-Idle([int]$Next) {
    if (Test-Path -LiteralPath (Join-Path $State "received-$Next")) {
        throw "Request $Next arrived without explicit selection"
    }
}
$app = Start-Process -FilePath $Gui -ArgumentList @('--profiles', ('"' + $profiles + '"'), '--profile', '"Palette PowerShell"', '--cols', '120', '--rows', '32') -WindowStyle Hidden -PassThru -RedirectStandardError (Join-Path $State 'gui.log')
try {
    $window = Wait-AnalysisWindow
    Press-Key 0x76
    $command = 'Draft a Bash command with OpenRouter'
    Set-Field 'Search commands' $command
    Invoke-PaletteResult $command
    Set-MaskedKey
    Click 'Save OpenRouter key'
    $null = Wait-Until 'saved provider key' { Find-Element 'OpenRouter API key saved' }
    Set-Field 'OpenRouter model ID' 'fixture/model'
    Set-Field $preview 'unrelated-evidence'
    Click 'Review OpenRouter request'
    $null = Wait-Until 'first approval' { Find-Element 'Send reviewed request' $button }
    Click $history
    Set-Field 'Open WebUI connection name' 'Lab'
    Set-Field 'Open WebUI server URL' "http://127.0.0.1:$env:W11TERM_OPENROUTER_FIXTURE_PORT/local"
    Set-MaskedKey 'Open WebUI API key' 'webui-test-7'
    Click 'Save Open WebUI connection'
    try {
        $null = Wait-Until 'saved separate connection' { Find-Element 'Browse chats' $button }
    } catch {
        $labels = (Get-NativeTextLabels | Select-Object -First 12) -join ' / '
        throw "$_ $labels"
    }
    $path = Join-Path $env:W11TERM_DATA_DIR 'open-webui.dpapi'
    if ([Text.Encoding]::ASCII.GetString([IO.File]::ReadAllBytes($path)).Contains('webui-test-7')) {
        throw 'Open WebUI key was written in plaintext'
    }
    Assert-Idle 0
    Click 'Back to analysis'
    $null = Wait-Until 'browsing revoked the original approval and preserved the draft' {
        !(Find-Element 'Send reviewed request' $button) -and (Find-Element $preview $edit).GetCurrentPattern($value).Current.Value -ceq 'unrelated-evidence'
    }
    Click 'Saved analyses'
    Click $history
    Click 'Browse chats'
    $null = Wait-Until 'titles appear before any chat is downloaded' { Find-Element 'Open chat Unrelated history' $button }
    Set-Field 'Search Open WebUI chats' 'cpu & disk'
    Assert-Idle 1
    Click 'Search chats'
    $null = Wait-Until 'only filtered titles' { Find-Element 'Open chat Secret title' $button }
    Assert-Idle 2
    Click 'Open chat Secret title'
    $null = Wait-Until 'selected branch only' { (Find-Element 'private-question') -and !(Find-Element 'discarded-branch') }
    $box = Wait-CheckBox 'Include chat message 1' 'On'
    $box.Toggle()
    $null = Wait-CheckBox 'Include chat message 1' 'Off'
    Click 'Draft with selected messages'
    $null = Wait-Until 'only checked text and no prior approval' {
        $field = Find-Element $preview $edit
        if ($field) {
            $draft = $field.GetCurrentPattern($value).Current.Value
            $draft.Contains('Check the queue') -and !$draft.Contains('private-question') -and
                !(Find-Element 'Send reviewed request' $button) -and !(Find-Element 'Attach latest command output' $button)
        }
    }
    Set-Field 'Question or context (optional)' 'Which metric first?'
    Click 'Review OpenRouter request'
    $null = Wait-Until 'destination review' { Find-Element 'Send reviewed request' $button }
    Assert-Idle 3
    Click 'Send reviewed request'
    $null = Wait-Until 'reviewed excerpt submitted' { Find-Element 'Selected excerpt reviewed' }
    Click 'Model settings'
    Click $history
    Click ('Forget connection' + [char]0x2026)
    Click 'Remove connection'
    $null = Wait-Until 'only the Open WebUI connection was forgotten' {
        !(Test-Path -LiteralPath $path) -and (Test-Path -LiteralPath (Join-Path $env:W11TERM_DATA_DIR 'openrouter-key.dpapi'))
    }
} finally {
    Close-FixtureApp $app
}
