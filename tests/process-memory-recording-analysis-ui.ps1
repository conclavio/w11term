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
    Click 'Use memory sample as baseline'
    $baseline = "Baseline${dot}+10 s${dot}RSS 8.0 MiB"
    $null = Wait-Until 'a measured sample can be pinned but cannot compare to itself' {
        (Find-Element $baseline) -and !(Find-Element 'Compare memory samples' $button)
    }
    Select-NativeComboItem 'Process memory history sample' "+5 s${dot}No reading" -Close
    $null = Wait-Until 'a gap cannot be submitted as the selected measurement' {
        (Find-Element 'No reading was recorded for this sample.') -and !(Find-Element $timeline $button) -and
            (Find-Element $baseline) -and !(Find-Element 'Compare memory samples' $button)
    }
    Select-NativeComboItem 'Process memory history sample' "+0 s${dot}RSS 4.0 MiB" -Close
    Click 'Compare memory samples'
    $null = Wait-Until 'the pinned peak is Before even though the selected observation is earlier' {
        (Find-Element "Sample 3${dot}+10 s") -and (Find-Element "Sample 1${dot}+0 s") -and
            !(Find-Element ('Journal between memory samples' + [char]0x2026) $button) -and
            ((Get-NativeTextLabels) -like 'Before 8.0 MiB*After 4.0 MiB*') -and
            (Find-Element ('Save reopenable process memory comparison' + [char]0x2026) $button)
    }
    Click 'Swap Before and After memory reports'
    $null = Wait-Until 'swapping a local sample pair reverses the displayed values' {
        (Get-NativeTextLabels) -like 'Before 4.0 MiB*After 8.0 MiB*'
    }
    Click 'Back to memory samples'
    $null = Wait-Until 'swapping leaves the original selection and pin intact' {
        (Find-Element $baseline) -and (Find-Element '1.5 MiB')
    }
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
    $attach = "Attach memory sample 3${dot}+10 s"
    Click $attach
    $null = Wait-Until 'follow-up preview has only the selected details and preserves the question' {
        $text = Read-AnalysisField $preview
        $text.Contains('[sample:3] +10 s') -and $text.Contains('Resident (RSS) = 8388608') -and
            $text -notmatch 'sample:1|4194304|Missing sample|private-|L290aGVy|/other|2025-|91827' -and
            (Read-AnalysisField 'Ask a follow-up') -ceq 'Keep this draft' -and
            !(Find-Element 'Send reviewed request' $button)
    }
    Click 'Remove memory sample'
    $null = Wait-Until 'removing the attachment leaves the question intact' {
        (Find-Element $attach $button) -and (Read-AnalysisField 'Ask a follow-up') -ceq 'Keep this draft'
    }
    Set-Field 'Ask a follow-up' ''
    Click $attach
    $null = Wait-Until 'memory-specific question is available' { Find-Element 'Compare memory samples' $button }
    Set-Field $preview ((Read-AnalysisField $preview).Replace('8388608','[redacted]'))
    Set-Field 'Ask a follow-up' 'Did the group change?'
    Click "Inspect memory sample 1${dot}+0 s"
    Click 'Compare memory samples'
    $null = Wait-Until 'a sample comparison hides the original recording links' {
        (Find-Element 'SSH process memory comparison') -and !(Find-Element 'Cited evidence')
    }
    Click 'Back to memory samples'
    $null = Wait-Until 'the original links reappear on return to the same recording' {
        (Find-Element $baseline) -and (Find-Element 'Cited evidence')
    }
    Click 'Clear memory sample baseline'
    $null = Wait-Until 'return to the earlier measured sample' { Find-Element '1.5 MiB' }
    $null = Wait-Until 'changing the selected reading preserves the staged edit' {
        (Read-AnalysisField $preview).Contains('Resident (RSS) = [redacted]')
    }
    Click 'Review follow-up'
    $null = Wait-Until 'second approval available' { Find-Element 'Send reviewed request' $button }
    [IO.File]::WriteAllText((Join-Path $State 'approved-1'), '')
    Click 'Send reviewed request'
    $null = Wait-Until 'second answer has a link and the original sample is already shared' {
        (Find-Element "Cited evidence${dot}1") -and (Find-Element 'Ask a follow-up' $edit) -and
            !(Find-Element "Attach memory sample 1${dot}+0 s" $button)
    }
    Set-NativeExpansion 'Cited evidence' $true
    Click "Inspect memory sample 3${dot}+10 s"
    $null = Wait-Until 'already shared details cannot be restored from the recording' {
        (Find-Element '8.0 MiB') -and !(Find-Element $attach $button)
    }
    Set-Field 'Ask a follow-up' 'Keep this draft'
    $null = Control @('open-diagnostic','--window',"$windowId",'--kind','health-process-memory-history','--file',$recording)
    $null = Wait-Until 'opening the same recording again invalidates the links' {
        (Find-Element '8.0 MiB') -and !(Find-Element 'Cited evidence') -and
            (Read-AnalysisField 'Ask a follow-up') -ceq 'Keep this draft'
    }
    if (Test-Path -LiteralPath $env:W11TERM_TEST_COPY_FILE) { throw 'Review wrote to clipboard' }
} finally { Close-FixtureApp $app }
