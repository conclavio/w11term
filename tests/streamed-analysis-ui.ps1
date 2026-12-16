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
$command = 'Draft a Bash command with OpenRouter'

function Assert-DeviceUsage([int]$Replies) {
    Click 'Usage on this device'
    $prefix = "OpenRouter $([char]0xb7) $Replies replies"
    $null = Wait-Until "one charge per completed reply across $Replies replies" {
        foreach ($label in Get-NativeTextLabels) {
            if ($label.Contains($prefix) -and $label.Contains('$0.022345')) { return $true }
        }
    }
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
        if (!(Find-Element 'Charged $0.012345')) { return $false }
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
        Find-Element "$label $bytes bytes of 1024 KiB"
    }
    Set-Field 'Ask a follow-up' ('why ' + [char]0x96ea + '?')
    $null = Wait-Until 'context tracks UTF-8 draft bytes before review' {
        (Find-Element "$label $($bytes + 8) bytes of 1024 KiB") -and
            (Find-Element 'Review follow-up' $button).Current.IsEnabled
    }
    foreach ($index in 2..13) {
        Set-Field 'Ask a follow-up' "check $index"
        Click 'Review follow-up'
        Click 'Send reviewed request'
        $null = Wait-Until "reply $index received" { Find-Element "answer $index" }
        if ($index -eq 2) {
            $null = Wait-Until 'conversation cost includes both completed replies' {
                (Get-NativeTextLabels) -like 'Current conversation*2 replies*100 tokens*Charged $0.022345'
            }
            Click 'Model settings'
            Assert-DeviceUsage 2
            Click 'Hide model settings'
        } elseif ($index -eq 3) {
            $null = Wait-Until 'an explicitly free reply shows zero cost' { Find-Element 'Charged $0.00' }
        }
    }
    Set-Field 'Ask a follow-up' 'next check'
    $null = Wait-Until 'full context explains why review is unavailable' {
        (Find-Element 'Too many replies. Choose fewer replies to continue.') -and
            !(Find-Element 'Review follow-up' $button).Current.IsEnabled
    }
    Click ('Choose replies' + [char]0x2026)
    $null = Wait-CheckBox 'Keep reply 1' Off
    $null = Wait-CheckBox 'Keep reply 2' On
    $null = Wait-CheckBox 'Keep reply 13' On
    Click 'Keep selected replies'
    $null = Wait-Until 'the shorter path excludes the first charge without rewriting local usage' {
        (Get-NativeTextLabels) -like 'Current conversation*12 replies*Charged $0.01 *10 unpriced'
    }
    $null = Wait-Until 'the draft survived fitting the recent replies' {
        (Find-Element 'Ask a follow-up' $edit).GetCurrentPattern($value).Current.Value -ceq 'next check' -and
            !(Find-Element 'Send reviewed request' $button)
    }
    Click 'Review follow-up'
    $null = Wait-Until 'the shorter history awaits approval' { Find-Element 'Send reviewed request' $button }
    [IO.File]::WriteAllText((Join-Path $State 'latest-approved'), '')
    Click 'Send reviewed request'
    $null = Wait-Until 'the recent history was explicitly sent' { Find-Element 'answer 14' }
} finally { Close-FixtureApp $app }

# Dropping the first reply from the context must leave its charge on disk.
$app = Start-Process -FilePath $Gui -ArgumentList $launch -WindowStyle Hidden -PassThru -RedirectStandardError (Join-Path $State 'reopen.log')
try {
    $window = Wait-AnalysisWindow
    Press-Key 0x76
    Set-Field 'Search commands' $command
    Invoke-PaletteResult $command
    Assert-DeviceUsage 14
} finally { Close-FixtureApp $app }
