param([Parameter(Mandatory)][string]$Gui, [Parameter(Mandatory)][string]$Cli,
      [Parameter(Mandatory)][string]$State)
. (Join-Path $PSScriptRoot 'support/mixed-tab-layout.ps1')
. (Join-Path $PSScriptRoot 'support/analysis.ps1')
$edit = [System.Windows.Automation.ControlType]::Edit
$value = [System.Windows.Automation.ValuePattern]::Pattern
$env:W11TERM_OPENROUTER_FIXTURE_PORT = [IO.File]::ReadAllText((Join-Path $State 'port'))
$env:W11TERM_TEST_COPY_FILE = Join-Path $State 'clipboard-write'
$providerKey = 'sk-or-v1-w11term-fixture'
$preview = 'OpenRouter request preview'
$app = Start-Process -FilePath $Gui -ArgumentList @('--profiles',('"' + $profiles + '"'),'--demo','--cols','120','--rows','32') -WindowStyle Hidden -PassThru -RedirectStandardError (Join-Path $State 'gui.log')
try {
    $window = Wait-AnalysisWindow
    $null = Wait-Until 'control pipe' { Test-Path -LiteralPath (Get-ControlManifestPath $app.Id) }
    $windowId = ((Control @('list-windows')).windows | Select-Object -First 1).window_id
    $recording = Join-Path $State 'private-history.json'
    $null = Control @('open-diagnostic','--window',"$windowId",'--kind','health-process-memory-history','--file',$recording)
    $null = Wait-Until 'recorded memory analysis starts at the peak' {
        (Find-Element 'Saved SSH process memory history') -and (Find-Element '8.0 MiB')
    }
    $timeline = 'Review memory recording with OpenRouter' + [char]0x2026
    $dot = ' ' + [char]0xb7 + ' '
    Select-NativeComboItem 'Process memory history sample' "+5 s${dot}No reading" -Close
    $null = Wait-Until 'a gap cannot be submitted as the selected measurement' {
        (Find-Element 'No reading was recorded for this sample.') -and !(Find-Element $timeline $button)
    }
    Select-NativeComboItem 'Process memory history sample' "+0 s${dot}RSS 4.0 MiB" -Close
    Click $timeline
    $null = Wait-Until 'selected detail travels with all scheduled rows and the missing interval' {
        $text = Read-AnalysisField $preview
        $text.Contains('Selected sample at +0 s') -and $text.Contains('+5 s | Missing sample') -and
            $text.Contains('+10 s | 8388608 | ? | 0 | G2') -and
            $text.Contains('+0 s | 4194304 | 1572864 | 0 | G1') -and
            $text.Contains('Resident (RSS) = 4194304') -and
            $text -notmatch 'private-|other-host|17773|91827|2025-|test-worker|system.slice|Resident \(RSS\) = 8388608' -and
            !(Find-Element 'Send reviewed request' $button)
    }
    Set-MaskedKey
    Click 'Save OpenRouter key'
    $null = Wait-Until 'saved fixture key' { Find-Element 'OpenRouter API key saved' }
    Set-Field 'OpenRouter model ID' 'fixture/model'
    Set-Field 'Question or context (optional)' 'Was the spike sustained?'
    Click 'Review OpenRouter request'
    $null = Wait-Until 'explicit approval available' { Find-Element 'Send reviewed request' $button }
    [IO.File]::WriteAllText((Join-Path $State 'approved-0'), '')
    Click 'Send reviewed request'
    $null = Wait-Until 'only measured slots have links' { Find-Element "Cited evidence${dot}2" }
    Set-NativeExpansion 'Cited evidence' $true
    Set-Field 'Ask a follow-up' 'Keep this draft'
    Click "Inspect memory sample 3${dot}+10 s"
    $null = Wait-Until 'the cited reading is selected in the same recording' {
        (Find-Element '8.0 MiB') -and !(Find-Element '1.5 MiB') -and
            !(Find-Element "Inspect memory sample 2${dot}+5 s" $button) -and
            (Read-AnalysisField 'Ask a follow-up') -ceq 'Keep this draft'
    }
    Click "Inspect memory sample 1${dot}+0 s"
    $null = Wait-Until 'return to the earlier measured sample' { Find-Element '1.5 MiB' }
    $null = Control @('open-diagnostic','--window',"$windowId",'--kind','health-process-memory-history','--file',$recording)
    $null = Wait-Until 'opening the same recording again invalidates the links' {
        (Find-Element '8.0 MiB') -and !(Find-Element 'Cited evidence') -and
            (Read-AnalysisField 'Ask a follow-up') -ceq 'Keep this draft'
    }
    if (Test-Path -LiteralPath $env:W11TERM_TEST_COPY_FILE) { throw 'Review wrote to clipboard' }
} finally { Close-FixtureApp $app }
