param([Parameter(Mandatory)][string]$Gui, [Parameter(Mandatory)][string]$Cli,
      [Parameter(Mandatory)][string]$State)
. (Join-Path $PSScriptRoot 'support/mixed-tab-layout.ps1')
. (Join-Path $PSScriptRoot 'support/analysis.ps1')
$edit = [System.Windows.Automation.ControlType]::Edit
$value = [System.Windows.Automation.ValuePattern]::Pattern
$providerKey = 'sk-or-v1-w11term-fixture'
$env:W11TERM_OPENROUTER_FIXTURE_PORT = [IO.File]::ReadAllText((Join-Path $State 'port'))
$app = Start-Process -FilePath $Gui -ArgumentList @('--profiles', ('"' + $profiles + '"'), '--demo', '--cols', '130', '--rows', '36') -WindowStyle Hidden -PassThru -RedirectStandardError (Join-Path $State 'gui.log')
try {
    $window = Wait-AnalysisWindow
    Press-Key 0x76
    $command = 'Draft a Bash command with OpenRouter'
    Set-Field 'Search commands' $command
    Invoke-PaletteResult $command
    Set-MaskedKey
    Click 'Save OpenRouter key'
    $null = Wait-Until 'fixture key saved' { Find-Element 'OpenRouter API key saved' }
    Set-Field 'OpenRouter model ID' 'fixture/model'
    Set-Field 'OpenRouter request preview' 'show the uptime'
    Click 'Review OpenRouter request'
    Click 'Send reviewed request'
    $null = Wait-Until 'partial reply appears before the server sends the ending' { Find-Element 'Discard this' }
    if ((Find-Element 'Copy response' $button) -or (Find-Element 'private thoughts')) {
        throw 'Preview exposed private reasoning or a completed response action'
    }
    Click 'Stop waiting'
    $null = Wait-Until 'cancel drops the preview' {
        (Find-Element 'Stopped waiting for OpenRouter.') -and !(Find-Element 'Discard this')
    }
    [IO.File]::WriteAllText((Join-Path $State 'cancelled'), '')
    Click 'Review OpenRouter request'
    Click 'Send reviewed request'
    $null = Wait-Until 'only the second request is visible' {
        (Find-Element '## New answer') -and !(Find-Element 'Discard this')
    }
    [IO.File]::WriteAllText((Join-Path $State 'received'), '')
    $null = Wait-Until 'preview becomes Markdown with final usage' {
        if (!(Find-Element 'Tokens 78 total') -or !(Find-Element 'Copy response' $button)) { return $false }
        # The native Markdown renderer includes paragraph breaks in accessible names.
        $root = [System.Windows.Automation.AutomationElement]::FromHandle($window)
        $names = $root.FindAll([System.Windows.Automation.TreeScope]::Descendants, [System.Windows.Automation.Condition]::TrueCondition) |
            ForEach-Object { ([string]$_.Current.Name).TrimEnd() }
        $names -contains 'New answer' -and $names -contains 'Complete text' -and
            $names -notcontains 'Stop waiting' -and $names -notcontains 'Discard this'
    }
    $sep = [char]0xb7
    $label = "Context with original input $sep 1 of 12 prior replies $sep"
    $bytes = [Text.Encoding]::UTF8.GetByteCount("show the uptime## New answer`n`nComplete text")
    $null = Wait-Until 'discarded preview is excluded from context' {
        Find-Element "$label $bytes bytes of 64 KiB"
    }
    Set-Field 'Ask a follow-up' ('why ' + [char]0x96ea + '?')
    $null = Wait-Until 'context tracks UTF-8 draft bytes before review' {
        (Find-Element "$label $($bytes + 8) bytes of 64 KiB") -and
            (Find-Element 'Review follow-up' $button).Current.IsEnabled
    }
} finally { Close-FixtureApp $app }
