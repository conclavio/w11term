[CmdletBinding()]
param([Parameter(Mandatory)][string]$Gui, [Parameter(Mandatory)][string]$Cli,
      [Parameter(Mandatory)][string]$State)
. (Join-Path $PSScriptRoot 'support/mixed-tab-layout.ps1')

$config = [IO.File]::ReadAllText($profiles) | ConvertFrom-Json
$beforeEndpoint = 'test@127.0.0.1:' + $config.profiles.'baseline-ssh'.port
$afterEndpoint = 'test@127.0.0.1:' + $config.profiles.'peer-ssh'.port
$peerRoot = [IO.File]::ReadAllText((Join-Path $State 'peer-fixture-root'))
$baselineUnit = 'worker@canonical.service'
$peerUnit = 'worker@peer.service'
$invocation = '0123456789abcdef0123456789abcdef'
$dot = ' ' + [char]0xb7 + ' '

function Assert-Comparison([string]$Path, [string]$AfterUnit, [string[]]$ExtraOptions) {
    $receipt = Control ($options + @('--output-file',$Path) + $ExtraOptions)
    if ($receipt.pane -ne $baseline -or $receipt.after_pane -ne $peer -or
        $receipt.connection_generation -ne $baselineGeneration -or
        $receipt.after_connection_generation -ne $peerGeneration -or $receipt.path -ne $Path -or
        $receipt.unit -cne $baselineUnit -or $receipt.after_unit -cne $AfterUnit -or
        $receipt.before -cne $invocation -or $receipt.after -cne $invocation -or $receipt.severity -cne 'warning') {
        throw "Incorrect cross-host capture receipt: $($receipt | ConvertTo-Json -Compress)"
    }
    $archive = & $Cli compare-ssh-logs $Path --category all | ConvertFrom-Json
    if ($LASTEXITCODE -ne 0 -or $archive.metadata.before.ssh_endpoint -cne $beforeEndpoint -or
        $archive.metadata.after.ssh_endpoint -cne $afterEndpoint -or
        $archive.metadata.before.source -cne "Systemd journal for $baselineUnit${dot}Invocation $invocation" -or
        $archive.metadata.after.source -cne "Systemd journal for $AfterUnit${dot}Invocation $invocation" -or
        $archive.metadata.before.journal_minimum_severity -cne 'warning' -or
        $archive.metadata.after.journal_minimum_severity -cne 'warning' -or $archive.rows.Count -ne 2 -or
        ($archive.rows | Where-Object category -CEQ 'missing').message -cne 'baseline invocation warning' -or
        ($archive.rows | Where-Object category -CEQ 'new').message -cne 'peer invocation warning') {
        throw "The bundle lost a source endpoint, service, or journal record: $($archive | ConvertTo-Json -Depth 8 -Compress)"
    }
}

$app = Start-Process -FilePath $Gui -ArgumentList @('--profiles',('"' + $profiles + '"'),'--profile','baseline-ssh') `
    -WindowStyle Hidden -PassThru -RedirectStandardError (Join-Path $State 'gui.log')
try {
    $window = Wait-InputWindow
    $null = Wait-Until 'control pipe' { Test-Path -LiteralPath (Get-ControlManifestPath $app.Id) }
    $baseline = (Control @('list')).sessions[0].id
    $baselineGeneration = (Control @('wait-ssh-connected','--pane',"$baseline",'--timeout','15')).connection_generation
    $peer = (Control @('open','--profile','peer-ssh')).pane
    $originalPeer = (Control @('wait-ssh-connected','--pane',"$peer",'--timeout','15')).connection_generation
    $local = (Control @('open','--profile','Palette PowerShell','--activate')).pane
    $null = Control @('wait-for-text','--pane',"$local",'--timeout','15','PS ')

    $null = Control @('disconnect-ssh-shell','--pane',"$peer",'--connection-generation',"$originalPeer")
    $exitToken = Wait-Until 'the peer shell exits' { (Control @('events','--pane',"$peer")).restart_token }
    $null = Control @('restart','--pane',"$peer",'--exit-token',"$exitToken")
    $peerGeneration = (Control @('wait-ssh-connected','--pane',"$peer",'--after-generation',"$originalPeer",'--timeout','15')).connection_generation
    if ($peerGeneration -eq $baselineGeneration) { throw 'The fixture did not establish distinct live connection generations' }

    $options = @('compare-ssh-service-runs','--pane',"$baseline",'--service',$baselineUnit,
        '--before',$invocation,'--after',$invocation.ToUpperInvariant(),'--after-pane',"$peer",
        '--connection-generation',"$baselineGeneration",'--severity','warning')
    $stalePath = Join-Path $State 'stale peer.w11log'
    $stale = & $Cli --pid $app.Id @options --after-connection-generation $originalPeer --output-file $stalePath | ConvertFrom-Json
    if ($LASTEXITCODE -ne 1 -or $stale.ok -or $stale.error -notlike '*Selecting the After SSH pane*' -or
        $stale.error -notlike '*no longer has that authenticated SSH connection*' -or (Test-Path -LiteralPath $stalePath)) {
        throw "A retired After connection was used: $($stale | ConvertTo-Json -Compress)"
    }
    Assert-Comparison (Join-Path $State 'same unit.w11log') $baselineUnit @()

    [IO.File]::WriteAllText((Join-Path $peerRoot 'invocation-journal-unit'), $peerUnit)
    Assert-Comparison (Join-Path $State 'different units.w11log') $peerUnit @(
        '--after-service',$peerUnit,'--after-connection-generation',"$peerGeneration")
    if (((Control @('list')).sessions | Where-Object active).id -ne $local) {
        throw 'Capturing both journals moved focus from PowerShell'
    }
} finally {
    Close-FixtureApp $app
}
