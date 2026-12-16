param([Parameter(Mandatory)][string]$Gui, [Parameter(Mandatory)][string]$Cli,
      [Parameter(Mandatory)][string]$State)
. (Join-Path $PSScriptRoot 'support/mixed-tab-layout.ps1')
. (Join-Path $PSScriptRoot 'support/analysis.ps1')
$edit = [System.Windows.Automation.ControlType]::Edit
$value = [System.Windows.Automation.ValuePattern]::Pattern
$env:W11TERM_OPENROUTER_FIXTURE_PORT = [IO.File]::ReadAllText((Join-Path $State 'port'))
$base = "http://127.0.0.1:$env:W11TERM_OPENROUTER_FIXTURE_PORT/lab"
$history = 'Open WebUI history' + [char]0x2026
$preview = 'OpenRouter request preview'
$send = 'Send to Open WebUI'
function Resume-Analysis([string]$Provider) {
    Click 'Recent analyses'
    $rowName = Wait-Until "recent conversation reopening with $Provider" {
        $root = [System.Windows.Automation.AutomationElement]::FromHandle($window)
        $buttons = [System.Windows.Automation.PropertyCondition]::new([System.Windows.Automation.AutomationElement]::ControlTypeProperty, $button)
        foreach ($row in $root.FindAll([System.Windows.Automation.TreeScope]::Descendants, $buttons)) {
            if ($row.Current.Name -like "#*Reopens with $Provider*2 replies") {
                return $row.Current.Name
            }
        }
    }
    Click $rowName
}
function Send-ToFixture([int]$Number) {
    $null = Wait-Until "destination, privacy and a separate send action $Number" {
        (Find-Element "Destination $base/api/chat/completions") -and
            ((Get-NativeTextLabels) -like 'Open WebUI*retention*') -and
            (Find-Element $send $button) -and !(Find-Element 'Send reviewed request' $button)
    }
    [IO.File]::WriteAllText((Join-Path $State "approved-$Number"), '')
    Click $send
}
$app = Start-Process -FilePath $Gui -ArgumentList @('--profiles', ('"' + $profiles + '"'), '--demo', '--cols', '120', '--rows', '32') -WindowStyle Hidden -PassThru -RedirectStandardError (Join-Path $State 'gui.log')
try {
    $window = Wait-AnalysisWindow
    Press-Key 0x76
    $command = 'Draft a Bash command with OpenRouter'
    Set-Field 'Search commands' $command
    Invoke-PaletteResult $command
    Set-Field 'OpenRouter model ID' 'unused/router'
    Set-Field $preview 'Show disk usage'
    Click 'Use Open WebUI'
    $null = Wait-Until 'first use opens the model connection setup' {
        (Find-Element 'Set up Open WebUI') -and (Find-Element 'Save and use Open WebUI' $button)
    }
    Click 'Back to analysis'
    $null = Wait-Until 'cancelling leaves the original route and draft intact' {
        (Find-Element $preview $edit).GetCurrentPattern($value).Current.Value -ceq 'Show disk usage' -and
            (Find-Element 'OpenRouter model ID' $edit).GetCurrentPattern($value).Current.Value -ceq 'unused/router'
    }
    Click 'Use Open WebUI'
    Set-Field 'Open WebUI connection name' 'Local models'
    Set-Field 'Open WebUI server URL' $base
    Set-MaskedKey 'Open WebUI API key' 'model-only-key'
    Click 'Save and use Open WebUI'
    $null = Wait-Until 'setup selects the saved connection in this tab' {
        (Find-Element 'Open WebUI model ID' $edit) -and !(Find-Element 'Open WebUI history')
    }
    $modelField = 'Open WebUI model ID'
    $remember = 'Set as preferred Open WebUI model'
    $forget = 'Forget preferred Open WebUI model'
    Set-Field $modelField 'starter:latest'
    Click $remember
    $null = Wait-Until 'the selected model is saved locally' { Find-Element $forget $button }
    Click 'Use OpenRouter'
    Click $history
    Click 'Use for analysis'
    $null = Wait-Until 'selecting the connection in history restores the preferred model' {
        (Find-Element $modelField $edit).GetCurrentPattern($value).Current.Value -ceq 'starter:latest' -and
            (Find-Element $forget $button)
    }
    Set-Field $modelField 'other'
    Click 'Use preferred Open WebUI model'
    $null = Wait-Until 'restore returns to the stored model' {
        (Find-Element $modelField $edit).GetCurrentPattern($value).Current.Value -ceq 'starter:latest'
    }
    Click $forget
    $null = Wait-Until 'forgetting a model leaves the current selection intact' {
        (Find-Element 'Cleared the preferred Open WebUI model') -and
            (Find-Element $modelField $edit).GetCurrentPattern($value).Current.Value -ceq 'starter:latest'
    }
    Click 'Use OpenRouter'
    Click 'Use Open WebUI'
    $null = Wait-Until 'the forgotten model stays forgotten' {
        (Find-Element $modelField $edit).GetCurrentPattern($value).Current.Value -ceq ''
    }
    $preview = 'Open WebUI request preview'
    $null = Wait-Until 'model settings and draft survive without an OpenRouter credential' {
        (Find-Element $preview $edit).GetCurrentPattern($value).Current.Value -ceq 'Show disk usage' -and
            (Find-Element 'Open WebUI model ID' $edit) -and !(Find-Element 'OpenRouter model ID' $edit) -and
            !(Find-Element 'Require Zero Data Retention routing') -and !(Find-Element $send $button)
    }
    Set-Field 'Open WebUI model ID' 'unselected'
    Click 'Review Open WebUI request'
    $null = Wait-Until 'the selected endpoint requires confirmation' { Find-Element $send $button }
    [IO.File]::WriteAllText((Join-Path $State 'catalog-approved'), '')
    Click 'Refresh Open WebUI models'
    $null = Wait-Until 'the picker excludes hidden models' { Find-Element 'Loaded 3 Open WebUI models' }
    Set-Field 'Filter Open WebUI models' '^local: !reviewer'
    $null = Wait-Until 'filtering keeps the approval and contacts no other server' {
        (Find-Element '1 of 3 models') -and (Find-Element $send $button) -and
            !(Find-Element 'Filter OpenRouter models' $edit)
    }
    Select-NativeComboItem 'Open WebUI model catalog' ('Lab Assistant ' + [char]0xb7 + ' local:latest') -Close
    $null = Wait-Until 'model change cancels approval' { !(Find-Element $send $button) }
    Click 'Review Open WebUI request'
    Click $remember
    $null = Wait-Until 'saving the reviewed model keeps the same destination and approval' {
        (Find-Element $forget $button) -and (Find-Element $send $button)
    }
    Send-ToFixture 0
    $null = Wait-Until 'rendered streamed answer with no retrieval metadata' {
        (Find-Element 'Disk summary') -and ((Get-NativeTextLabels) -like 'Response from Open WebUI*local:latest') -and
            !((Get-NativeTextLabels) -like '*private-source*')
    }
    Set-Field 'Ask a follow-up' 'Which mount?'
    Click 'Review follow-up'
    Send-ToFixture 1
    $dot = ' ' + [char]0xb7 + ' '
    $tokens = @('Tokens 12 input', '5 output', '17 total', '3 cached') -join $dot
    $conversation = @('Current conversation', '2 replies', '17 tokens', '3 cached', '1 without token counts', '2 unpriced') -join $dot
    $null = Wait-Until 'the JSON follow-up counts cached input once and leaves both replies unpriced' {
        (Find-Element 'Original answer') -and (Find-Element $tokens) -and (Find-Element $conversation)
    }
    Set-Field 'Ask a follow-up' 'private draft'
    Click 'Get a second opinion'
    $null = Wait-Until 'second opinion starts with the whole cached catalog' {
        (Find-Element '3 of 3 models') -and !(Find-Element 'Filter Open WebUI models' $edit).GetCurrentPattern($value).Current.Value
    }
    Select-NativeComboItem 'Open WebUI model catalog' ('Local Reviewer ' + [char]0xb7 + ' reviewer') -Close
    $null = Wait-Until 'second opinion gets its own selection' {
        (Find-Element 'Second opinion model ID' $edit).GetCurrentPattern($value).Current.Value -ceq 'reviewer'
    }
    Click 'Review second opinion'
    Send-ToFixture 2
    Click 'Use second answer'
    $null = Wait-Until 'comparison keeps the question and uses the same server' {
        (Find-Element 'Review from another model') -and !(Find-Element $conversation) -and
            (Find-Element 'Ask a follow-up' $edit).GetCurrentPattern($value).Current.Value -ceq 'private draft'
    }
    Click 'Model settings'
    Click 'Use OpenRouter'
    Resume-Analysis 'Open WebUI'
    $null = Wait-Until 'the original conversation resumes on the original server and primary model' {
        (Find-Element 'Original answer') -and (Find-Element 'Model local:latest') -and (Find-Element $conversation) -and
            !(Find-Element $send $button) -and !(Find-Element 'Send reviewed request' $button)
    }
    Resume-Analysis 'OpenRouter'
    $null = Wait-Until 'the alternate conversation restores the router draft and missing credential' {
        (Find-Element 'Review from another model') -and
            (Find-Element 'OpenRouter model ID' $edit).GetCurrentPattern($value).Current.Value -ceq 'unused/router' -and
            (Find-Element 'Ask a follow-up' $edit).GetCurrentPattern($value).Current.Value -ceq 'private draft' -and
            !(Find-Element 'Send reviewed request' $button)
    }
    Click 'Use Open WebUI'
    $null = Wait-Until 'the saved server preference also applies after a resume' {
        (Find-Element $modelField $edit).GetCurrentPattern($value).Current.Value -ceq 'local:latest'
    }
    Click 'Hide model settings'
    Set-Field 'Ask a follow-up' 'One more question'
    Click 'Review follow-up'
    Send-ToFixture 3
    $null = Wait-Until 'a redirect cannot forward credentials or evidence' {
        Find-Element 'Open WebUI redirected the request. Configure the final server URL.'
    }
    Click 'Review follow-up'
    $null = Wait-Until 'new approval for the original endpoint' { Find-Element $send $button }
    # Simulate another instance forgetting the credential after review.
    Rename-Item -LiteralPath (Join-Path $State 'data\open-webui.dpapi') -NewName 'previous-fixture.dpapi'
    Click $send
    $null = Wait-Until 'missing credential cancels the request without falling back' {
        Find-Element 'The Open WebUI connection changed. Close and reopen history to refresh it.'
    }
    Click 'Model settings'
    Click 'Use OpenRouter'
    $null = Wait-Until 'the original model is intact and the missing key is still required' {
        (Find-Element 'OpenRouter model ID' $edit).GetCurrentPattern($value).Current.Value -ceq 'unused/router' -and
            !(Find-Element $send $button) -and !(Find-Element 'Send reviewed request' $button) -and
            !(Find-Element 'Filter Open WebUI models' $edit) -and !(Find-Element 'Filter OpenRouter models' $edit) -and
            !(Test-Path -LiteralPath (Join-Path $env:W11TERM_DATA_DIR 'openrouter-key.dpapi'))
    }
    [IO.File]::WriteAllText((Join-Path $State 'done'), '')
} finally {
    Close-FixtureApp $app
}
