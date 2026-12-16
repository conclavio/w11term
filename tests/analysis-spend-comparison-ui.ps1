param([Parameter(Mandatory)][string]$Gui, [Parameter(Mandatory)][string]$Cli,
      [Parameter(Mandatory)][string]$State)
. (Join-Path $PSScriptRoot 'support/mixed-tab-layout.ps1')
. (Join-Path $PSScriptRoot 'support/analysis.ps1')
$edit = [System.Windows.Automation.ControlType]::Edit
$value = [System.Windows.Automation.ValuePattern]::Pattern
$command = 'Draft a Bash command with OpenRouter'
$launch = @('--profiles', ('"' + $profiles + '"'), '--demo', '--cols', '130', '--rows', '36')
$ledger = Join-Path $env:W11TERM_DATA_DIR 'analysis-usage.dpapi'
$before = [Convert]::ToBase64String([IO.File]::ReadAllBytes($ledger))

$report = (& $Cli analysis-usage --period last-7-days --compare | ConvertFrom-Json).result
$router, $direct = $report.spend_changes
if ($LASTEXITCODE -or $report.spend_changes.Count -ne 2 -or
    $router.provider -cne 'OpenRouter' -or $router.basis -cne 'charged' -or
    $router.previous_replies -ne 1 -or $router.selected_replies -ne 2 -or
    $router.change_usd -cne '0.100000000' -or $router.reply_count_effect_usd -cne '0.400000000' -or
    $router.average_cost_effect_usd -cne '-0.300000000' -or
    $direct.provider -cne 'OpenAI' -or $direct.basis -cne 'estimated' -or
    $direct.previous_replies -ne 2 -or $direct.selected_replies -ne 1 -or
    $direct.change_usd -cne '0.050000000' -or $direct.reply_count_effect_usd -cne '-0.100000000' -or
    $direct.average_cost_effect_usd -cne '0.150000000') {
    throw 'Offline provider change components do not reconcile'
}
$filtered = (& $Cli analysis-usage --period last-7-days --provider openrouter --compare --daily | ConvertFrom-Json).result
if ($LASTEXITCODE -or $filtered.spend_changes.Count -ne 1 -or $filtered.spend_changes[0].provider -cne 'OpenRouter') {
    throw 'Comparison ignored the provider filter'
}
if ($filtered.previous.totals.charged_per_million_tokens_usd -cne '3333.333333333' -or
    $filtered.totals.charged_per_million_tokens_usd -cne '2500.000000000' -or
    $report.providers[1].estimated_per_million_tokens_usd -cne '2500.000000000' -or
    @($filtered.daily | Where-Object charged_per_million_tokens_usd -CEQ '2500.000000000').Count -ne 1 -or
    $null -ne $report.previous.totals.charged_per_million_tokens_usd -or
    $null -ne $report.previous.totals.estimated_per_million_tokens_usd) {
    throw 'Effective costs must weight all tokens, include free usage and separate providers'
}
if ($null -ne $report.totals.average_tokens -or
    $report.previous.totals.average_tokens -cne '76.67' -or
    $filtered.previous.totals.average_input_tokens -cne '100.00' -or
    $filtered.totals.average_tokens -cne '100.00' -or
    $filtered.totals.average_input_tokens -cne '80.00' -or
    $filtered.totals.average_output_tokens -cne '20.00' -or
    $filtered.providers[0].average_input_tokens -cne '80.00' -or
    @($filtered.daily | Where-Object average_tokens -CEQ '100.00').Count -ne 1) {
    throw 'Per-reply counts must use complete periods and the selected provider'
}

$app = Start-Process -FilePath $Gui -ArgumentList $launch -WindowStyle Hidden -PassThru -RedirectStandardError (Join-Path $State 'gui.log')
try {
    $window = Wait-AnalysisWindow
    Press-Key 0x76
    Set-Field 'Search commands' $command
    Invoke-PaletteResult $command
    Click 'Usage on this device'
    Select-NativeComboItem 'Usage period' 'Last 7 days' -Close
    Set-NativeExpansion 'Compare with previous 7 days' $true
    $less = [char]0x2212
    $charge = 'OpenRouter charges +$0.10*previous average +$0.40*average cost ' + $less + '$0.30'
    $estimate = 'OpenAI estimates +$0.05*previous average ' + $less + '$0.10*average cost +$0.15'
    $null = Wait-Until 'charges and estimates have independent explanations' {
        $labels = Get-NativeTextLabels
        ($labels -like $charge) -and ($labels -like $estimate) -and ($labels -contains 'Unpriced replies') -and
            ($labels -contains 'OpenRouter per 1M tokens') -and ($labels -contains 'OpenAI est. per 1M tokens') -and
            ($labels -contains ($less + '$833.333333333')) -and ($labels -contains '+$681.818181818')
    }
    Select-NativeComboItem 'Usage provider' 'OpenRouter' -Close
    Set-NativeExpansion 'Compare with previous 7 days' $true
    $null = Wait-Until 'the selected provider has the same explanation' {
        $labels = Get-NativeTextLabels
        ($labels -like $charge) -and !($labels -like $estimate) -and !($labels -contains 'Unpriced replies') -and
            ($labels -contains 'OpenRouter per 1M tokens') -and !($labels -contains 'OpenAI est. per 1M tokens') -and
            ($labels -contains 'Tokens per reply') -and ($labels -contains 'Input per reply') -and
            ($labels -contains 'Output per reply') -and ($labels -contains '80.00') -and
            ($labels -contains ($less + '20.00'))
    }
    if ([Convert]::ToBase64String([IO.File]::ReadAllBytes($ledger)) -cne $before) {
        throw 'Comparing spend changed the ledger'
    }
} finally { Close-FixtureApp $app }
