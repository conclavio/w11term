param([Parameter(Mandatory)][string]$Gui, [Parameter(Mandatory)][string]$Cli,
      [Parameter(Mandatory)][string]$State)
. (Join-Path $PSScriptRoot 'support/mixed-tab-layout.ps1')
. (Join-Path $PSScriptRoot 'support/analysis.ps1')
$edit = [System.Windows.Automation.ControlType]::Edit
$value = [System.Windows.Automation.ValuePattern]::Pattern
$providerKey = 'sk-or-v1-w11term-fixture'
$env:W11TERM_OPENROUTER_FIXTURE_PORT = [IO.File]::ReadAllText((Join-Path $State 'port'))
$dot = ' ' + [char]0xb7 + ' '
$selector = 'SSH Health history interval'
$preview = 'OpenRouter request preview'
$review = 'Review interval with OpenRouter' + [char]0x2026
$comparison = 'Review interval comparison with OpenRouter' + [char]0x2026
function Local-Stamp([string]$Time) {
    $culture = [Globalization.CultureInfo]::InvariantCulture
    [DateTimeOffset]::Parse($Time, $culture).ToLocalTime().ToString('yyyy-MM-dd HH:mm:ss zzz', $culture)
}
function Get-Draft {
    $field = Find-Element $preview $edit
    if ($field) { $field.GetCurrentPattern($value).Current.Value }
}

$app = Start-Process -FilePath $Gui -ArgumentList @('--profiles', ('"' + $profiles + '"'), '--demo', '--cols', '130', '--rows', '36') -WindowStyle Hidden -PassThru -RedirectStandardError (Join-Path $State 'gui.log')
try {
    $window = Wait-AnalysisWindow
    $windowId = ((Control @('list-windows')).windows | Select-Object -First 1).window_id
    $null = Control @('open-diagnostic','--window',"$windowId",'--kind','health-history','--file',(Join-Path $State 'private-health.json'))
    Set-NativeExpansion 'Inspect interval' $true
    Click 'Show CPU cores'
    Click 'Previous CPU group'
    $null = Wait-Until 'a low ranked core is selected' {
        Find-Element "CPU core history${dot}CPU 0${dot}2%${dot}Host 85%"
    }
    Click $review
    $null = Wait-Until 'single interval, anonymized devices and no terminal attachment' {
        $text = Get-Draft
        $text -and $text.Contains("Total CPU${dot}85%") -and $text.Contains('Interface 1') -and
            $text.Contains("CPU 0${dot}2%${dot}On chart") -and $text.Contains('8 of 10 shown') -and
            $text -notmatch 'Pinned baseline|private|2026-01' -and (Find-Element 'CPU and RAM interval history')
    }
    Select-NativeComboItem 'Timeline CPU' 'CPU 1' -Close
    $null = Wait-Until 'switching cores leaves the original draft untouched' {
        (Find-Element "CPU core history${dot}CPU 1${dot}49%${dot}Host 85%") -and
            (Get-Draft).Contains("CPU 0${dot}2%${dot}On chart")
    }
    Set-MaskedKey
    Click 'Save OpenRouter key'
    $null = Wait-Until 'protected provider key saved' { Find-Element 'OpenRouter API key saved' }
    Set-Field 'OpenRouter model ID' 'fixture/model'
    Click 'Review OpenRouter request'
    $null = Wait-Until 'first review ready' { Find-Element 'Send reviewed request' $button }
    Select-NativeComboItem $selector ("5 s before latest" + $dot + 'No sample') -Close
    $null = Wait-Until 'a gap disables new review without changing the frozen draft' {
        $item = Find-Element $review $button
        $item -and !$item.Current.IsEnabled -and (Get-Draft).Contains("Total CPU${dot}85%")
    }
    Select-NativeComboItem $selector ("10 s before latest" + $dot + (Local-Stamp '2026-01-01T00:07:30Z')) -Close
    Click 'Use interval as baseline'
    Select-NativeComboItem $selector ('Latest' + $dot + (Local-Stamp '2026-01-01T00:07:40Z')) -Close
    (Wait-CheckBox 'Changes only' Off).Toggle()
    $null = Wait-CheckBox 'Changes only' On
    Click $comparison
    $null = Wait-Until 'the comparison replaces the review and honors the filter' {
        $text = Get-Draft
        $text -and $text.Contains("CPU 1${dot}Before 0%${dot}After 49%${dot}Change +49 pp${dot}On chart") -and
            $text.Contains('Change +85 pp') -and $text -notmatch 'RAM used|Interface|private' -and
            !(Find-Element 'Send reviewed request' $button)
    }
    Set-Field 'Question or context (optional)' 'What else should I measure?'
    Click 'Review OpenRouter request'
    $null = Wait-Until 'filtered review ready' { Find-Element 'Send reviewed request' $button }
    [IO.File]::WriteAllText((Join-Path $State 'approved'), 'yes')
    Click 'Send reviewed request'
    $null = Wait-Until 'answered without acquiring a live shell' {
        (Find-Element 'Interval comparison received') -and !(Find-Element 'Attach latest command output' $button)
    }
} finally { Close-FixtureApp $app }
