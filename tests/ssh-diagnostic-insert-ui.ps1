param([Parameter(Mandatory)][string]$Gui, [Parameter(Mandatory)][string]$Cli,
      [Parameter(Mandatory)][string]$State)
. (Join-Path $PSScriptRoot 'support/mixed-tab-layout.ps1')
. (Join-Path $PSScriptRoot 'support/analysis.ps1')
$fixture = [IO.File]::ReadAllText((Join-Path $State 'fixture-root'))
$env:W11TERM_TEST_COPY_FILE = Join-Path $State 'clipboard-write'
$edit = [System.Windows.Automation.ControlType]::Edit
$value = [System.Windows.Automation.ValuePattern]::Pattern
$combined = 'Insert apt-get install strace sysstat at SSH prompt'
$perf = 'Insert perf install command at SSH prompt'
$history = 'View install command in history'
$bracketed = "$([char]27)[200~apt-get install strace sysstat$([char]27)[201~"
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
    $setup = 'Set up shell integration'
    Check-Insertion $combined '' 'Insert needs shell integration'
    Invoke-Button (Wait-Until 'show setup when the shell has no markers' { Find-Element $setup })
    $null = Wait-Until 'setup opens on the checked shell' {
        (Find-Element 'No command markers yet') -and (Find-Element 'Review shell integration' $button)
    }
    Click 'Return to pane'
    Wait-Focus $remote
    if ((Read-PeerTrace $reader).Length -or (Test-Path -LiteralPath $env:W11TERM_TEST_COPY_FILE)) {
        throw 'Opening shell setup sent input or changed the clipboard'
    }
    [IO.File]::Delete((Join-Path $fixture 'hold-shell-output'))
    Wait-Text $remote 'tools$'
    $null = Wait-Until 'the original suggestion is ready without repeating the probe' {
        (Find-Element $combined $button) -and !(Find-Element $setup)
    }
    Check-Insertion $combined $bracketed "Inserted without Enter in pane $remote."
    # A second click must not concatenate a second command at the same prompt.
    Check-Insertion $combined $bracketed 'Return to a fresh SSH prompt'
    if (Find-Element $setup) { throw 'A busy integrated prompt incorrectly offered shell setup' }
    [IO.File]::Delete((Join-Path $fixture 'hold-shell-output-start'))
    Wait-Text $remote 'cpu$'
    $null = Wait-Until 'the edited combined install line is not attributed to the original insertion' {
        $labels = Get-NativeTextLabels
        ($labels -like '*Could not match the inserted command*') -and
            !($labels -like '*Return to a fresh SSH prompt*') -and
            !(Find-Element $history)
    }
    Click 'Close diagnostics overview'

    [IO.File]::WriteAllText((Join-Path $fixture 'missing-diagnostic-tool'), 'perf')
    Run-Palette 'CPU flame graph'
    Click 'Capture from SSH'
    Set-Field 'Duration in seconds' '2'
    Set-Field 'Linux process ID' '42'
    Click 'Review CPU profile'
    $null = Wait-Until 'the original SSH pane offers the perf command' { Find-Element $perf $button }
    $null = Control @('focus-pane','--pane',"$neighbor")
    Wait-Focus $neighbor
    $null = Wait-Until 'the local shell cannot insert the remote command' { !(Find-Element $perf $button) }
    $null = Control @('focus-pane','--pane',"$remote")
    Wait-Focus $remote
    Check-Insertion $perf ($bracketed + $plain) "Inserted without Enter in pane $remote."
    if (Find-Element $history) { throw 'Unsubmitted command unexpectedly linked to history' }
    # The test operator submits the staged line. The peer is an SSH fixture
    # returning OSC 133 markers and never executes the package manager.
    $null = Control @('send-text','--pane',"$remote",'--no-paste','--base64','DQ==')
    $null = Wait-Until 'the exact inserted command starts and has no completed result yet' {
        ((Get-NativeTextLabels) -like '*Waiting for the shell to finish*') -and
            !(Find-Element $history)
    }
    [IO.File]::Delete((Join-Path $fixture 'hold-shell-output-finish'))
    Wait-Text $remote 'done$'
    Invoke-Button (Wait-Until 'the first exit code survives a later success with the same command' {
        if ((Get-NativeTextLabels) -like '*Install command exited with code 100*') {
            Find-Element $history
        }
    })
    $null = Wait-Until 'history selects the failed command and shows its output, not the later run' {
        $labels = Get-NativeTextLabels
        (Find-Element "Selected, $plain $([char]0xb7) exit 100" $button) -and
            (Find-Element "$plain $([char]0xb7) exit 0" $button) -and
            ($labels -like '*fixture-install-failed*') -and !($labels -like '*fixture-install-success*')
    }
    # Following the result link must not overwrite an unfinished save for a different run.
    Click "$plain $([char]0xb7) exit 0"
    $null = Wait-Until 'the newer command is selected' { Find-Element "Selected, $plain $([char]0xb7) exit 0" $button }
    Click ('Save as command' + [char]0x2026)
    Set-Field 'Saved command name' 'Keep this draft'
    $null = Control @('focus-pane','--pane',"$remote")
    Wait-Focus $remote
    Invoke-Button (Wait-Until 'the result link offers to resume saving first' {
        Find-Element 'Finish saving in command history first'
    })
    if ((Read-AnalysisField 'Saved command name') -cne 'Keep this draft') { throw 'Lost the pending command name' }
    Click 'Cancel saving command'
    $null = Control @('focus-pane','--pane',"$remote")
    Wait-Focus $remote
    Invoke-Button (Wait-Until 'the result link is available again' { Find-Element $history })
    $null = Wait-Until 'the result link still selects the failed attempt' {
        Find-Element "Selected, $plain $([char]0xb7) exit 100" $button
    }
    if (Test-Path -LiteralPath $env:W11TERM_TEST_COPY_FILE) { throw 'Command tracking changed the clipboard' }
    if ((Control @('get-text','--pane',"$neighbor")).text.Contains('apt-get install')) {
        throw 'Diagnostic input leaked to the local shell'
    }
} finally {
    if ($reader) { $reader.Dispose() }
    Close-FixtureApp $app
}
