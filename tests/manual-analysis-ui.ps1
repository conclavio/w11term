param([Parameter(Mandatory)][string]$Gui, [Parameter(Mandatory)][string]$Cli,
      [Parameter(Mandatory)][string]$State)
. (Join-Path $PSScriptRoot 'support/mixed-tab-layout.ps1')
. (Join-Path $PSScriptRoot 'support/analysis.ps1')
$edit = [System.Windows.Automation.ControlType]::Edit
$value = [System.Windows.Automation.ValuePattern]::Pattern
$env:W11TERM_OPENROUTER_FIXTURE_PORT = [IO.File]::ReadAllText((Join-Path $State 'port'))
$env:W11TERM_TEST_COPY_FILE = Join-Path $State 'clipboard-write'
$providerKey = 'sk-or-v1-w11term-fixture'
$pages = Join-Path $env:W11TERM_DATA_DIR 'command-reference/pages/windows'
$null = [IO.Directory]::CreateDirectory($pages)
[IO.File]::WriteAllText((Join-Path $pages 'private-page.md'), @'
# Private process notes
> local-only
- Find a running task
`Get-Process -Name original`
- Other example
`Write-Output neighbor-example`
'@)
function Read-Edit([string]$Label) {
    (Find-Element $Label $edit).GetCurrentPattern($value).Current.Value.Replace("`r`n","`n").Replace("`r","`n")
}
$preview = 'OpenRouter request preview'
$line = 'Get-Process -Name secret-name'
$app = Start-Process -FilePath $Gui -ArgumentList @('--profiles', ('"' + $profiles + '"'), '--demo', '--cols', '120', '--rows', '32') -WindowStyle Hidden -PassThru -RedirectStandardError (Join-Path $State 'gui.log')
try {
    $window = Wait-AnalysisWindow
    Invoke-TabMenuAction 'Command reference'
    Set-Field 'Search command reference' 'private-page'
    $null = Wait-Until 'private manual loaded' { Find-Element 'Private process notes' }
    Click 'Edit example 1'
    Set-Field 'Edit command example' $line
    Click 'Ask about example'
    $null = Wait-Until 'only the current line and platform are prepared in a detached analysis' {
        (Read-Edit $preview) -ceq "Windows manual example`n$line" -and
            !(Find-Element 'Send reviewed request' $button) -and !(Find-Element 'Search command reference' $edit)
    }
    Set-MaskedKey
    Click 'Save OpenRouter key'
    $null = Wait-Until 'saved fixture key' { Find-Element 'OpenRouter API key saved' }
    Set-Field 'OpenRouter model ID' 'fixture/model'
    Click ('Redact text' + [char]0x2026)
    Set-Field 'Text to redact' 'secret-name'
    Click 'Replace all'
    $null = Wait-Until 'only the analysis copy is redacted' { (Read-Edit $preview).EndsWith('Get-Process -Name [redacted]') }
    Click 'Done redacting'
    Set-Field 'Question or context (optional)' 'How is the name matched?'
    Click 'Review OpenRouter request'
    $null = Wait-Until 'review explains the source' {
        ((Get-NativeTextLabels) -like '*unexecuted command*') -and (Find-Element 'Send reviewed request' $button)
    }
    [IO.File]::WriteAllText((Join-Path $State 'approved-0'), '')
    Click 'Send reviewed request'
    $null = Wait-Until 'manual reply leaves the shell unlinked' {
        (Find-Element 'Manual explanation received') -and (Find-Element 'Link SSH pane' $button)
    }
    Invoke-TabMenuAction 'Command reference'
    $null = Wait-Until 'opening the manual again preserves the original example edit' {
        (Read-Edit 'Edit command example') -ceq $line
    }
    if (Test-Path -LiteralPath $env:W11TERM_TEST_COPY_FILE) { throw 'Manual review wrote to the clipboard' }
} finally {
    Close-FixtureApp $app
}
