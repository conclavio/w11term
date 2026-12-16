param([Parameter(Mandatory)][string]$Gui, [Parameter(Mandatory)][string]$Cli,
      [Parameter(Mandatory)][string]$State)
. (Join-Path $PSScriptRoot 'support/mixed-tab-layout.ps1')
. (Join-Path $PSScriptRoot 'support/analysis.ps1')
$edit = [System.Windows.Automation.ControlType]::Edit
$value = [System.Windows.Automation.ValuePattern]::Pattern
$providerKey = 'sk-or-v1-w11term-fixture'
$env:W11TERM_OPENROUTER_FIXTURE_PORT = [IO.File]::ReadAllText((Join-Path $State 'port'))
$env:LOCALAPPDATA = Join-Path $State 'LocalAppData'
$env:W11TERM_DATA_DIR = Join-Path $env:LOCALAPPDATA 'w11term'
$null = [IO.Directory]::CreateDirectory($env:W11TERM_DATA_DIR)
$launch = @('--profiles', ('"' + $profiles + '"'), '--demo', '--cols', '130', '--rows', '36')
$command = 'Explain visible pane with OpenRouter'
$question = 'Question or context (optional)'
$preview = 'OpenRouter request preview'

function Assert-LimitedUsage([int]$Count, [int]$CompletionTokens, [int]$CostNanos) {
    if ($env:W11TERM_DATA_DIR -ne (Join-Path $State 'LocalAppData\w11term') -or
        ![IO.File]::Exists((Join-Path $env:W11TERM_DATA_DIR 'analysis-usage.dpapi'))) {
        throw 'Expected a private ledger for this fixture'
    }
    $json = (& $Cli analysis-usage) -join [Environment]::NewLine
    if ($LASTEXITCODE -ne 0) { throw 'Offline analysis-usage failed' }
    $report = ($json | ConvertFrom-Json).result
    $router = @($report.providers | Where-Object provider -ceq 'OpenRouter')
    if ($router.Count -ne 1) { throw 'Expected one OpenRouter usage row' }
    foreach ($row in $report.totals, $router[0]) {
        if ($row.replies -ne $Count -or $row.priced_replies -ne $Count -or
            $row.prompt_tokens -ne (100 * $Count) -or $row.completion_tokens -ne $CompletionTokens -or
            $row.total_tokens -ne (100 * $Count + $CompletionTokens) -or $row.cost_usd_nanos -ne $CostNanos) {
            throw "Usage after $Count completed requests did not match the reported tokens and charges"
        }
    }
}

function Send-LimitedReview([int]$Index) {
    Click 'Review OpenRouter request'
    $null = Wait-Until 'a fresh request is ready for approval' { Find-Element 'Send reviewed request' $button }
    [IO.File]::WriteAllText((Join-Path $State "approved-$Index"), '')
    Click 'Send reviewed request'
}

$app = Start-Process -FilePath $Gui -ArgumentList $launch -WindowStyle Hidden -PassThru -RedirectStandardError (Join-Path $State 'gui.log')
try {
    $window = Wait-AnalysisWindow
    Press-Key 0x76
    Set-Field 'Search commands' $command
    Invoke-PaletteResult $command
    Set-MaskedKey
    Click 'Save OpenRouter key'
    $null = Wait-Until 'fixture key saved' { Find-Element 'OpenRouter API key saved' }
    Set-Field 'OpenRouter model ID' 'fixture/model'
    Set-Field $preview 'load average 2.0'
    Set-Field $question 'What should I check?'
    Send-LimitedReview 0
    $null = Wait-Until 'the completed response reports a charge without an answer' {
        $labels = (Get-NativeTextLabels) -join ' '
        $labels.Contains('Output limit reached before any answer text.') -and
            $labels.Contains('Usage recorded') -and $labels.Contains('$0.012345') -and
            $labels.Contains('4096 output (4096 reasoning)') -and
            !$labels.Contains('private reasoning') -and !(Find-Element 'Copy response' $button) -and
            !(Find-Element 'Ask a follow-up' $edit) -and !(Find-Element 'Send reviewed request' $button)
    }
    if ((Read-AnalysisField $question) -cne 'What should I check?' -or
        (Read-AnalysisField $preview) -cne 'load average 2.0') {
        throw 'The empty reply consumed the original draft'
    }
    Assert-LimitedUsage 1 4096 12345000
    Click 'Review OpenRouter request'
    $null = Wait-Until 'retry awaits approval at the original reply limit' {
        Find-Element 'Send reviewed request' $button
    }
    $null = Select-NativeComboItem 'Reply limit for this analysis' '8,192 tokens' -Close
    $null = Wait-Until 'raising the reply limit retires the review and keeps the original draft' {
        !(Find-Element 'Send reviewed request' $button) -and
            (Find-Element 'Review OpenRouter request' $button) -and
            (Read-AnalysisField $preview) -ceq 'load average 2.0' -and
            (Read-AnalysisField $question) -ceq 'What should I check?'
    }
    Assert-LimitedUsage 1 4096 12345000
    Send-LimitedReview 1
    $null = Wait-Until 'a normal finish without text records usage without blaming the reply limit' {
        $labels = (Get-NativeTextLabels) -join ' '
        $labels.Contains('Provider finished without any answer text.') -and
            $labels.Contains('Usage recorded') -and $labels.Contains('$0.0005') -and
            !$labels.Contains('Output limit reached') -and !$labels.Contains('hidden thoughts') -and
            !(Find-Element 'Copy response' $button) -and !(Find-Element 'Send reviewed request' $button) -and
            (Read-AnalysisField $preview) -ceq 'load average 2.0' -and
            (Read-AnalysisField $question) -ceq 'What should I check?'
    }
    Assert-LimitedUsage 2 4098 12845000
    Send-LimitedReview 2
    $null = Wait-Until 'only the retry created a conversation turn' {
        $labels = Get-NativeTextLabels
        ($labels -like 'Context with original input * 1 of 12 prior replies *') -and
            (Find-Element 'Copy response' $button) -and (Find-Element 'Charged $0.002') -and
            (Find-Element ('Tokens 100 input ' + [char]0xb7 + ' 4 output (2 reasoning) ' + [char]0xb7 + ' 104 total'))
    }
    Assert-LimitedUsage 3 4102 14845000
    Click 'Review continuation'
    $null = Wait-Until 'a continuation requires its own approval' { Find-Element 'Send reviewed request' $button }
    [IO.File]::WriteAllText((Join-Path $State 'approved-3'), '')
    Click 'Send reviewed request'
    $null = Wait-Until 'the next reply has its own model and cost' {
        (Find-Element 'Response from fixture/continued') -and (Find-Element 'Charged $0.001')
    }
    Set-NativeExpansion 'Earlier replies' $true
    $dot = ' ' + [char]0xb7 + ' '
    $null = Wait-Until 'the earlier warning precedes the snippet and retains its own model and usage' {
        $root = [System.Windows.Automation.AutomationElement]::FromHandle($window)
        $names = @($root.FindAll([System.Windows.Automation.TreeScope]::Descendants, [System.Windows.Automation.Condition]::TrueCondition) |
            ForEach-Object { $_.Current.Name })
        $start = [Array]::IndexOf($names, ('Reply 1' + $dot + 'Response from fixture/limited'))
        $end = [Array]::IndexOf($names, 'Branch from reply 1')
        if ($start -lt 0 -or $end -le $start) { return $false }
        $reply = $names[$start..$end]
        $warning = [Array]::IndexOf($reply, 'Reply limit reached. Commands in this answer may be incomplete.')
        $warning -ge 0 -and [Array]::IndexOf($reply, "printf 'unfin") -gt $warning -and
            $reply -ccontains ('Tokens 100 input' + $dot + '4 output (2 reasoning)' + $dot + '104 total') -and
            $reply -ccontains 'Charged $0.002' -and $reply -ccontains 'Copy code block 1' -and
            $reply -cnotcontains 'Run in scratchpad' -and $reply -cnotcontains 'Review command' -and
            $reply -cnotcontains 'Look up printf manual'
    }
    Assert-LimitedUsage 4 4108 15845000
} finally {
    Close-FixtureApp $app
}
