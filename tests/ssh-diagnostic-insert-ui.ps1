param([Parameter(Mandatory)][string]$Gui, [Parameter(Mandatory)][string]$Cli,
      [Parameter(Mandatory)][string]$State)
. (Join-Path $PSScriptRoot 'support/mixed-tab-layout.ps1')
. (Join-Path $PSScriptRoot 'support/analysis.ps1')
$fixture = [IO.File]::ReadAllText((Join-Path $State 'fixture-root'))
$env:W11TERM_TEST_COPY_FILE = Join-Path $State 'clipboard-write'
$edit = [System.Windows.Automation.ControlType]::Edit
$value = [System.Windows.Automation.ValuePattern]::Pattern
$sysstat = 'Insert apt-get install sysstat at SSH prompt'
$perf = 'Insert perf install command at SSH prompt'
$bracketed = "$([char]27)[200~apt-get install sysstat$([char]27)[201~"
$plain = 'apt-get install linux-tools-common "linux-tools-$(uname -r)"'

function Check-Insertion([string]$Action, [string]$Expected, [string]$Feedback) {
    Click $Action
    try {
        $null = Wait-Until "$Action reports '$Feedback' and the shell receives only the expected bytes" {
            $received = [Text.Encoding]::UTF8.GetString((Read-PeerTrace $reader))
            $received -ceq $Expected -and ((Get-NativeTextLabels) -like "*$Feedback*")
        }
    } catch {
        $labels = (Get-NativeTextLabels | Where-Object { $_ -match 'prompt|insert|Enter' }) -join ' / '
        $count = (Read-PeerTrace $reader).Length
        throw "$_ Received $count bytes. Foreground $([FixtureMessages]::GetForegroundWindow()), window $window. $labels"
    }
    Wait-Focus $remote
    if (Test-Path -LiteralPath $env:W11TERM_TEST_COPY_FILE) { throw 'Insert changed the clipboard' }
}

$launch = @('--profiles', ('"' + $profiles + '"'), '--profile', '"Palette PowerShell"')
$app = Start-Process -FilePath $Gui -ArgumentList $launch -WindowStyle Hidden -PassThru -RedirectStandardError (Join-Path $State 'gui.log')
try {
    $window = Wait-AnalysisWindow
    $reader = Open-PeerTraceReader (Join-Path $fixture 'keyboard-input.bin')
    $neighbor = (Sessions)[0].id
    $remote = (Control @('open','--profile','palette-ssh','--activate')).pane
    Wait-Focus $remote
    Wait-Text $remote 'ready'

    Run-Palette 'Diagnostics overview'
    Invoke-Button (Wait-Until 'diagnostic tool check' { Find-Element 'Check SSH tools' })
    Check-Insertion $sysstat '' 'fresh SSH prompt'
    [IO.File]::Delete((Join-Path $fixture 'hold-shell-output'))
    Wait-Text $remote 'tools$'
    Check-Insertion $sysstat $bracketed 'without Enter'
    # A second click must not concatenate a second command at the same prompt.
    Check-Insertion $sysstat $bracketed 'fresh SSH prompt'
    Click 'Close diagnostics overview'

    [IO.File]::WriteAllText((Join-Path $fixture 'missing-diagnostic-tool'), 'perf')
    Run-Palette 'CPU flame graph'
    Click 'Capture from SSH'
    Set-Field 'Duration in seconds' '2'
    Set-Field 'Linux process ID' '42'
    Click 'Review CPU profile'
    Check-Insertion $perf $bracketed 'fresh SSH prompt'
    $null = Control @('focus-pane','--pane',"$neighbor")
    Wait-Focus $neighbor
    $null = Wait-Until 'the local shell cannot insert the remote command' { !(Find-Element $perf $button) }
    $null = Control @('focus-pane','--pane',"$remote")
    Wait-Focus $remote
    [IO.File]::Delete((Join-Path $fixture 'hold-shell-output-start'))
    Wait-Text $remote 'cpu$'
    Check-Insertion $perf ($bracketed + $plain) 'without Enter'
    if ((Control @('get-text','--pane',"$neighbor")).text.Contains('apt-get install')) {
        throw 'Diagnostic input leaked to the local shell'
    }
} finally {
    if ($reader) { $reader.Dispose() }
    Close-FixtureApp $app
}
