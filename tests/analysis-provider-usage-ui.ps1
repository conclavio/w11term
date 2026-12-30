param([Parameter(Mandatory)][string]$Gui, [Parameter(Mandatory)][string]$Cli,
      [Parameter(Mandatory)][string]$State)
. (Join-Path $PSScriptRoot 'support/mixed-tab-layout.ps1')
. (Join-Path $PSScriptRoot 'support/analysis.ps1')
$edit = [System.Windows.Automation.ControlType]::Edit
$value = [System.Windows.Automation.ValuePattern]::Pattern
$command = 'Draft a Bash command with OpenRouter'
$reset = 'Reset usage' + [char]0x2026
$launch = @('--profiles', ('"' + $profiles + '"'), '--demo', '--cols', '130', '--rows', '36')
$ledger = Join-Path $env:W11TERM_DATA_DIR 'analysis-usage.dpapi'
$before = [Convert]::ToBase64String([IO.File]::ReadAllBytes($ledger))
$month = [IO.File]::GetCreationTime($ledger).ToString('yyyy-MM')
$culture = [Globalization.CultureInfo]::InvariantCulture
$report = (& $Cli analysis-usage --budget | ConvertFrom-Json).result
$through = [DateTime]::ParseExact($report.through, 'yyyy-MM-dd', $culture)
$count = [DateTime]::DaysInMonth($through.Year, $through.Month) - $through.Day + 1
$balance = [decimal]::Parse($report.budget.remaining_usd, $culture)
$pace = [decimal]::Floor($balance * 1000000000 / $count) / 1000000000
if ($LASTEXITCODE -or $report.budget.days_remaining -ne $count -or
    $report.budget.remaining_per_day_usd -cne $pace.ToString('0.000000000', $culture)) {
    throw 'Monthly reminder did not divide the balance through the last local day'
}
$paceLabel = if ($count -eq 1) { 'Last day of the month' } else {
    '$' + $pace.ToString('0.00#######', $culture) + "/day over $count days including today"
}

# Read the same protected ledger through the offline CLI. Exercise nonzero
# results as well as a provider that supplied no token or price data.
$direct = (& $Cli analysis-usage --provider openai --period last-7-days --compare --daily | ConvertFrom-Json).result
if ($LASTEXITCODE -or $direct.totals.total_tokens -ne 100 -or $direct.totals.estimated_usd -ne '0.250000000' -or
    $direct.totals.average_estimated_usd -ne '0.250000000' -or $null -ne $direct.totals.average_charged_usd -or
    $null -ne $direct.totals.charged_usd -or $direct.providers.Count -ne 1 -or
    $direct.previous.totals.replies -ne 0 -or ($direct.daily | Measure-Object -Property replies -Sum).Sum -ne 1) {
    throw 'Filtered offline totals did not isolate the direct OpenAI estimate'
}
$router = (& $Cli analysis-usage --provider openrouter | ConvertFrom-Json).result
if ($LASTEXITCODE -or $router.totals.average_charged_usd -ne '0.250000000' -or
    $router.totals.priced_replies -ne 2 -or $null -ne $router.totals.average_estimated_usd) {
    throw 'Reported free usage was excluded from average charge'
}
$web = (& $Cli analysis-usage --provider webui | ConvertFrom-Json).result
if ($LASTEXITCODE -or $web.totals.replies -ne 1 -or $web.totals.unmetered_replies -ne 1 -or
    $web.totals.unpriced_replies -ne 1 -or $null -ne $web.totals.estimated_usd) {
    throw 'Missing WebUI usage was lost or priced'
}

function Wait-AllProviders {
    $null = Wait-Until 'full ledger and reset action' {
        $labels = Get-NativeTextLabels
        ($labels -like 'All providers*4 replies*310 known tokens*Charged $0.50*Estimated $0.25*1 unpriced') -and
            ($labels -like 'OpenRouter*2 replies*Charged $0.50*Average $0.25 across 2 priced replies') -and
            (Find-Element $reset $button)
    }
}

$app = Start-Process -FilePath $Gui -ArgumentList $launch -WindowStyle Hidden -PassThru -RedirectStandardError (Join-Path $State 'gui.log')
try {
    $window = Wait-AnalysisWindow
    Press-Key 0x76
    Set-Field 'Search commands' $command
    Invoke-PaletteResult $command
    Click 'Usage on this device'
    Wait-AllProviders
    Select-NativeComboItem 'Usage provider' 'OpenAI' -Close
    $null = Wait-Until 'one estimate, global reminder and no provider reset' {
        $labels = Get-NativeTextLabels
        # A local month boundary can move the seed replies into last month.
        $budget = ($month -ne [DateTime]::Today.ToString('yyyy-MM')) -or
            ($labels -like 'Monthly budget remaining*$0.25 of $1.00*$0.50 charged*$0.25 estimated*1 unpriced excluded*')
        $pacing = ($through.Date -ne [DateTime]::Today) -or ($labels -like "Monthly budget remaining*$paceLabel*")
        $budget -and $pacing -and ($labels -like 'OpenAI*1 reply*100 tokens (70 input, 30 output)*Estimated $0.25') -and
            !($labels -like 'All providers*4 replies*') -and !(Find-Element $reset $button)
    }
    Select-NativeComboItem 'Usage period' 'Last 7 days' -Close
    Set-NativeExpansion 'Compare with previous 7 days' $true
    $null = Wait-Until 'unmetered WebUI reply no longer obscures the OpenAI comparison' {
        $labels = Get-NativeTextLabels
        ($labels -contains 'Input tokens') -and ($labels -contains '70') -and
            ($labels -contains 'Output tokens') -and ($labels -contains '30') -and
            ($labels -contains 'OpenAI estimated') -and ($labels -contains 'OpenAI est. per reply') -and
            !($labels -contains 'OpenRouter charged') -and !($labels -contains 'OpenRouter per reply')
    }
    Set-NativeExpansion 'Compare with previous 7 days' $false
    Set-NativeExpansion 'Daily usage' $true
    $null = Wait-Until 'selected provider alone determines daily amounts and token counts' {
        $labels = Get-NativeTextLabels
        ($labels -like 'Day*1 reply*100 tokens (70 input, 30 output)*Estimated $0.25') -and
            ($labels -like 'OpenAI estimates*Daily peak $0.25') -and !($labels -like 'OpenRouter charges*Daily peak*')
    }
    # Move off the charged day first, so the test cannot pass by reading the
    # initial selection. The date comes from the independent CLI projection.
    $peak = ($direct.daily | Where-Object replies -eq 1).date
    Select-NativeComboItem 'Usage date' $direct.daily[0].date -Close
    $null = Wait-Until 'an empty day clears the provider table' {
        (Get-NativeTextLabels) -contains 'No replies recorded'
    }
    Invoke-Button (Wait-Until 'OpenAI daily peak date link' {
        Find-Element "Show OpenAI estimates peak on $peak"
    })
    $null = Wait-Until 'peak link returns to the estimated day and its provider table' {
        $labels = Get-NativeTextLabels
        ($labels -like 'Day*1 reply*100 tokens (70 input, 30 output)*Estimated $0.25') -and
            ($labels -contains 'Provider') -and ($labels -contains 'OpenAI') -and
            !($labels -contains 'No replies recorded')
    }
    Set-NativeExpansion 'Daily usage' $false
    Select-NativeComboItem 'Usage provider' 'OpenAI compatible' -Close
    $null = Wait-Until 'no usage for the compatible endpoint' {
        ((Get-NativeTextLabels) -like 'OpenAI compatible*0 replies*') -and !(Find-Element 'Daily usage')
    }
    Select-NativeComboItem 'Usage period' 'Since reset' -Close
    Select-NativeComboItem 'Usage provider' 'All providers' -Close
    Wait-AllProviders
    if ([Convert]::ToBase64String([IO.File]::ReadAllBytes($ledger)) -cne $before) { throw 'Filtering changed stored usage' }
} finally { Close-FixtureApp $app }
