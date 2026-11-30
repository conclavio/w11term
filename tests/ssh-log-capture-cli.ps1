[CmdletBinding()]
param([Parameter(Mandatory)][string]$Gui, [Parameter(Mandatory)][string]$Cli,
      [Parameter(Mandatory)][string]$State)
. (Join-Path $PSScriptRoot 'support/mixed-tab-layout.ps1')
. (Join-Path $PSScriptRoot 'support/ssh-log-follow.ps1')

function Capture([string]$Path, [string[]]$Options) {
    $reply = Control (@('ssh-health-log','--pane',"$remote",'--connection-generation',"$generation",
        '--output-file',$Path) + $Options)
    if ($reply.pane -ne $remote -or $reply.connection_generation -ne $generation -or
        $reply.snapshot_path -ne $Path -or $reply.endpoint -notlike '*@*') {
        throw "Wrong capture receipt: $($reply | ConvertTo-Json -Compress)"
    }
    $reply
}

function Expect-CaptureFailure([string]$Path, [long]$Generation, [string]$Message) {
    $reply = & $Cli --pid $app.Id ssh-health-log --pane $remote --connection-generation $Generation --output-file $Path | ConvertFrom-Json
    if ($LASTEXITCODE -ne 1 -or $reply.ok -or $reply.error -notlike "*$Message*") {
        throw "Expected '$Message', got $($reply | ConvertTo-Json -Compress)"
    }
}

$app = Start-Process -FilePath $Gui -ArgumentList @('--profiles',('"' + $profiles + '"'),'--profile','palette-ssh') -WindowStyle Hidden -PassThru -RedirectStandardError (Join-Path $State 'gui.log')
try {
    $window = Wait-InputWindow
    $null = Wait-Until 'control pipe' { Test-Path -LiteralPath (Get-ControlManifestPath $app.Id) }
    $remote = (Control @('list')).sessions[0].id
    $generation = (Control @('wait-ssh-connected','--pane',"$remote",'--timeout','15')).connection_generation
    $journal = Join-Path $State 'journal snapshot.txt'
    $null = Capture $journal @('--journal','--severity','warning')
    $saved = [IO.File]::ReadAllText($journal)
    $expected = @(
        'w11term SSH log snapshot'
        'System journal'
        'Recent entries'
        'Log timestamps in Windows local time'
        "$(Local-LogTimestamp '2026-01-01T00:05:00Z') winter warning"
        "$(Local-LogTimestamp '2026-07-01T00:05:00Z') summer warning"
        "$(Local-LogTimestamp '2026-11-01T08:30:00Z') first 01:30 Pacific"
        "$(Local-LogTimestamp '2026-11-01T09:30:00Z') second 01:30 Pacific"
    )
    foreach ($entry in $expected) {
        if (($saved -split '\r?\n') -cnotcontains $entry) { throw "Missing journal line '$entry'" }
    }

    $stale = Join-Path $State 'stale.txt'
    Expect-CaptureFailure $stale ($generation + 1) 'no longer has that authenticated SSH connection'
    Expect-CaptureFailure $journal $generation 'destination already exists'
    if ((Test-Path -LiteralPath $stale) -or [IO.File]::ReadAllText($journal) -cne $saved) {
        throw 'Failed captures changed the output files'
    }

    $service = Join-Path $State 'service.txt'
    $null = Capture $service @('--service','worker@demo.service',
        '--from','2026-11-01 01:30:00 -07:00','--before','2026-11-01 01:30:00 -08:00',
        '--original-timestamps')
    $serviceText = [IO.File]::ReadAllText($service)
    $dot = ' ' + [char]0xb7 + ' '
    $from = Local-LogTimestamp '2026-11-01T08:30:00Z'
    $before = Local-LogTimestamp '2026-11-01T09:30:00Z'
    foreach ($entry in 'Systemd journal for worker@demo.service', "From $from${dot}Before $before",
        'Original log timestamps','2026-11-01T08:50:00+0000 historical service event') {
        if (($serviceText -split '\r?\n') -cnotcontains $entry) { throw "Missing service line '$entry'" }
    }

    $docker = Join-Path $State 'docker.txt'
    $id = 'a' * 64
    $invariant = [Globalization.CultureInfo]::InvariantCulture
    $localFrom = [DateTimeOffset]::Parse('2026-01-01T00:05:00Z', $invariant).ToLocalTime().ToString('yyyy-MM-dd HH:mm:ss', $invariant)
    $localBefore = [DateTimeOffset]::Parse('2026-01-01T00:10:00Z', $invariant).ToLocalTime().ToString('yyyy-MM-dd HH:mm:ss', $invariant)
    $null = Capture $docker @('--container',$id,'--from',$localFrom,'--before',$localBefore)
    $dockerLines = [IO.File]::ReadAllLines($docker)
    foreach ($entry in "Container ID $id",
        "$(Local-LogTimestamp '2026-01-01T00:05:00Z' '.000000000') historical docker stdout",
        "$(Local-LogTimestamp '2026-01-01T00:09:59Z' '.999999999') historical docker stderr") {
        if ($dockerLines -cnotcontains $entry) { throw "Missing Docker line '$entry'" }
    }
    if (Find-Element 'Back to Health' -Visible) { throw 'Capturing logs opened the inventory sidebar' }
    $null = Control @('send-text','--pane',"$remote",'--no-paste','cli-log-capture-shell-still-live')
    $null = Control @('wait-for-text','--pane',"$remote",'--timeout','4','cli-log-capture-shell-still-live')
} finally {
    Close-FixtureApp $app
}
