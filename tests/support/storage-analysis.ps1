. (Join-Path $PSScriptRoot 'analysis.ps1')
$env:W11TERM_OPENROUTER_FIXTURE_PORT = [IO.File]::ReadAllText((Join-Path $State 'port'))

function Submit-StorageReview([int]$ExpectedLinks) {
    $edit = [System.Windows.Automation.ControlType]::Edit
    $value = [System.Windows.Automation.ValuePattern]::Pattern
    Set-MaskedKey -Key 'sk-or-v1-w11term-fixture'
    Click 'Save OpenRouter key'
    $null = Wait-Until 'saved fixture key' { Find-Element 'OpenRouter API key saved' }
    Set-Field 'OpenRouter model ID' 'fixture/model'
    Set-Field 'Question or context (optional)' 'Which intervals need investigation?'
    Click 'Review OpenRouter request'
    $null = Wait-Until 'storage review ready' { Find-Element 'Send reviewed request' $button }
    [IO.File]::WriteAllText((Join-Path $State 'approved-0'), '')
    Click 'Send reviewed request'
    $null = Wait-Until 'distinct, measured storage citations' {
        Find-Element "Cited evidence${dot}$ExpectedLinks"
    }
    Set-NativeExpansion 'Cited evidence' $true
    Set-Field 'Ask a follow-up' 'Keep this draft'
}

function Assert-StorageCitation([string]$Label, [string]$Rates, [string]$LocalTime) {
    Click "Inspect $Label"
    $null = Wait-Until "inline evidence for $Label keeps the draft" {
        (Find-Element "$Rates${dot}Elapsed 5 s") -and
            ((Get-NativeTextLabels) -like "*$LocalTime*") -and
            (Read-AnalysisField 'Ask a follow-up') -ceq 'Keep this draft' -and
            !(Find-Element 'Send reviewed request' $button)
    }
}
