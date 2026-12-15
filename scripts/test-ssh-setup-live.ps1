#Requires -Version 7.3
<#
.SYNOPSIS
Checks two real OpenSSH logins with a disposable, unprivileged Bash 5.1+ account.
.DESCRIPTION
Run on Windows with a dedicated single-profile catalog. Normal login sync writes
the approved Bash starter, Linux tools and PATH hooks into the test account.
Those changes remain on the server. This script never provisions an account.
Use the pinned built-in Bash starter and a Linux essentials or admin manifest
from this checkout. Pre-download the builds into the Windows cache first.
Use -ExpectFreshInstall on a new test account to require the first login to
install both bundles and the PATH hook. The script never resets the home.
Use -CheckWorkspace to open four additional SSH shells in /tmp. Skip
a saved printf command through the UI, CLI and direct launch, then run it normally.
.EXAMPLE
./scripts/test-ssh-setup-live.ps1 -BinaryDirectory target/release -Profiles C:\fixtures\ssh\profiles.json -Profile smoke
#>
[CmdletBinding()]
param(
    [Parameter(Mandatory)][string]$BinaryDirectory,
    [Parameter(Mandatory)][string]$Profiles,
    [Parameter(Mandatory)][Alias('Profile')][ValidatePattern('^[a-zA-Z0-9][a-zA-Z0-9._ -]{0,62}$')][string]$ProfileName,
    [string]$CacheDirectory = "$env:LOCALAPPDATA\w11term\tools\cache\v1",
    [switch]$ExpectFreshInstall,
    [switch]$CheckWorkspace
)
$ErrorActionPreference = 'Stop'
$PSNativeCommandUseErrorActionPreference = $false
if (!$IsWindows -or [Security.Principal.WindowsPrincipal]::new(
        [Security.Principal.WindowsIdentity]::GetCurrent()).IsInRole([Security.Principal.WindowsBuiltInRole]::Administrator)) {
    throw 'Run from unelevated PowerShell 7 on Windows so w11term uses isolated settings.'
}
function Read-FixtureJson([string]$File) {
    try { [IO.File]::ReadAllText($File) | ConvertFrom-Json -AsHashtable }
    catch { throw 'Cannot read the fixture JSON.' }
}
$binary = (Resolve-Path -LiteralPath $BinaryDirectory).ProviderPath
$guiPath = Join-Path $binary 'w11term.exe'
$cli = Join-Path $binary 'w11term-cli.exe'
if (![IO.File]::Exists($guiPath) -or ![IO.File]::Exists($cli)) { throw 'Both w11term binaries are required.' }
$catalog = (Resolve-Path -LiteralPath $Profiles).ProviderPath
$base = [IO.Path]::GetDirectoryName($catalog)
$entries = (Read-FixtureJson $catalog).profiles
if ($entries -isnot [Collections.IDictionary] -or $catalog -ieq "$env:LOCALAPPDATA\w11term\profiles.json" -or $entries.Count -ne 1 -or !$entries.Contains($ProfileName)) {
    throw 'Supply a dedicated one-profile catalog outside the default profiles file.'
}
$ssh = $entries[$ProfileName]
$port = $ssh.port ?? 22
if (($ssh.backend -and $ssh.backend -cne 'ssh') -or $ssh.auth -cne 'identity' -or !$ssh.identity -or
    $ssh.user -cnotmatch '^[a-z_][a-z0-9_-]{0,31}$' -or $ssh.user -ieq 'root' -or !$ssh.host -or
    $ssh.host_key -cnotmatch '^SHA256:[A-Za-z0-9+/]{43}$' -or $ssh.durable -or $ssh.player.rustmush -or
    $ssh.proxy_jump -or $ssh.local_forwards -or $ssh.remote_starting_directory) {
    throw 'Expected a direct, host-key-pinned SSH identity login for a non-root test user.'
}
$dots = $ssh.dotfiles
$tools = $ssh.tool_bundle
foreach ($sync in $dots, $tools) {
    if (!$sync.bundle -or $sync.host -cne $ssh.host -or $sync.user -cne $ssh.user -or $sync.port -ne $port -or
        $sync.fingerprint -cne $ssh.host_key -or $sync.home -cne "/home/$($ssh.user)") {
        throw 'Both sync approvals must match the exact SSH account, host key and test home.'
    }
}
if ($dots.shell -cne 'bash' -or $dots.bundle_sha256 -cnotmatch '^[0-9a-f]{64}$' -or
    $tools.add_to_path.shell -cne 'bash' -or $tools.bin_directory -cne '.local/bin' -or $tools.name -cne 'linux-essentials') {
    throw 'Expected pinned Bash integration and Bash PATH sync for the built-in Linux tools.'
}
$starter = Read-FixtureJson ([IO.Path]::GetFullPath($dots.bundle, $base))
$parts = foreach ($script in 'bash-directory.sh', 'bash-integration.sh') {
    [IO.File]::ReadAllText((Join-Path $PSScriptRoot "../src/app/$script")).Replace("`r`n", "`n")
}
$expected = "# >>> w11term shell setup >>>`n" + ($parts -join "`n").TrimEnd() + "`n# <<< w11term shell setup <<<"
if ($starter.environment -or $starter.bash.Replace("`r`n", "`n") -cne $expected) {
    throw 'Use the unmodified Bash starter from this checkout.'
}
$manifest = Read-FixtureJson ([IO.Path]::GetFullPath($tools.bundle, $base))
$builtins = (Read-FixtureJson (Join-Path $PSScriptRoot '../examples/tool-bundles/essentials.json')).tools +
    @(Read-FixtureJson (Join-Path $PSScriptRoot '../examples/tool-bundles/admin-additions.json'))
if ($manifest.name -cne $tools.name -or $manifest.tools.name -cnotcontains 'rg') {
    throw 'The Linux fixture must include ripgrep.'
}

# All output from the control pipe stays in memory. Never print a screen or
# command capture, including on an error.
function Invoke-SmokeControl([string[]]$Arguments, [switch]$Starting) {
    if ($gui.HasExited) { throw 'The smoke window exited unexpectedly.' }
    $raw = & $cli --pid $gui.Id @Arguments 2>$null
    if ($LASTEXITCODE -ne 0 -and $Starting) { return }
    try { $reply = $raw | ConvertFrom-Json }
    catch { throw 'The control CLI returned invalid JSON.' }
    if ($LASTEXITCODE -ne 0 -or !$reply.ok) { throw "Control request failed ($($Arguments[0]))." }
    $reply.result
}
function Test-SmokeLogin([int]$Pass) {
    $startup = [Diagnostics.Stopwatch]::StartNew()
    do {
        $listing = Invoke-SmokeControl @('list') -Starting
        if ($listing.sessions.Count) { break }
        if ($startup.Elapsed.TotalSeconds -ge 20) { throw 'The smoke window did not publish an SSH pane.' }
        Start-Sleep -Milliseconds 150
    } while ($true)
    if ($listing.pid -ne $gui.Id -or $listing.sessions.Count -ne 1 -or $listing.sessions[0].label -cne $ProfileName) {
        throw 'Unexpected window or pane for this test.'
    }
    $pane = [string]$listing.sessions[0].id
    $login = Invoke-SmokeControl @('wait-ssh-connected', '--pane', $pane, '--timeout', '75')
    $generation = [string]$login.connection_generation
    $outcomes = @()
    foreach ($kind in 'dotfiles-sync', 'tool-bundle-sync') {
        $events = (Invoke-SmokeControl @('events', '--pane', $pane, '--kind', $kind)).journal.events
        if ($events.Count -ne 1 -or $events[0].data.generation -ne $generation) { throw "Missing $kind for this login." }
        $states = @($events[0].data.status)
        if ($kind -eq 'tool-bundle-sync') { $states += @($events[0].data.path) }
        foreach ($status in $states) {
            if ($status -cne 'current' -and !($Pass -eq 1 -and $status -ceq 'updated')) {
                throw "Login $Pass failed the $kind check."
            }
            if ($ExpectFreshInstall -and $Pass -eq 1 -and $status -cne 'updated') {
                throw "Expected a fresh installation. The $kind check found existing state."
            }
            $outcomes += $status
        }
    }

    $scope = @('--pane', $pane, '--connection-generation', $generation)
    $null = Invoke-SmokeControl (@('wait-for-text') + $scope + @('--timeout', '15', 'w11term command recording is enabled for this Bash session.'))
    # Only this literal command reaches the shell. No profile data is interpolated.
    $probe = 'unset HISTFILE; (( EUID )) && [[ $(command -v rg) == "$HOME/.local/bin/rg" ]] && type -a ''rg'' && command -v rg && command rg --version'
    $encoded = [Convert]::ToBase64String([Text.Encoding]::ASCII.GetBytes("$probe`r"))
    $null = Invoke-SmokeControl (@('send-text') + $scope + @('--no-paste', '--base64', $encoded))
    $done = Invoke-SmokeControl (@('wait-command') + $scope + @('--after-id', '0', '--timeout', '20'))
    $path = "$($tools.home)/.local/bin/rg"
    # Bash localizes the text before each path printed by type -a.
    $lines = $done.output -split '\r?\n'
    if ($done.connection_generation -ne $generation -or $done.command -cne $probe -or
        $done.exit_code -ne 0 -or $done.output_error -or
        $lines -cnotcontains $path -or !$lines[0].EndsWith(" $path", [StringComparison]::Ordinal) -or
        $done.output -cnotmatch '(?m)^ripgrep \d+\.\d+\.') {
        throw "Login $Pass failed the completed OSC 133 command, launcher path or ripgrep version check."
    }
    $screen = Invoke-SmokeControl (@('wait-for-text') + $scope + @('--timeout', '10', 'ripgrep '))
    if (!$screen.matched -or !$screen.text.Contains($path)) { throw 'The pane did not display the expected launcher path.' }
    $setup = (Invoke-SmokeControl @('inspect', '--pane', $pane)).ssh_setup
    if ($setup.connection_generation -ne $generation -or $setup.shell_markers -cne 'command' -or
        $setup.dotfiles.status -cne $outcomes[0] -or $setup.tools.status -cne $outcomes[1] -or
        $setup.tools.path -cne $outcomes[2]) {
        throw "Login $Pass inspection disagreed with the login sync events or OSC 133 command."
    }
    Write-Output "Login $Pass passed in $([math]::Round($startup.Elapsed.TotalSeconds, 1)) s. Dotfiles $($outcomes[0]), tools $($outcomes[1]), PATH $($outcomes[2]). Verified OSC 133 and ripgrep."
}

function Test-SmokeWorkspace {
    # The parent test already verified the dedicated, non-root SSH account,
    # host pin and approved bundles. Use its disposable Windows catalog only.
    . (Join-Path $PSScriptRoot '../tests/support/native-ui.ps1')
    . (Join-Path $PSScriptRoot '../tests/support/profile-controls.ps1')
    $portNumber = $ssh.port ?? 22
    $layout = @{
        version = 1
        workspaces = @{
            probe = @{
                active_tab = 0
                tabs = @(@{ focused = 1; layout = @{
                    type = 'leaf'; slot = 1; source = @{ kind = 'startup'; value = @{
                        connection = @{ kind = 'saved_profile'; value = $ProfileName }
                        launch = @{
                            user = $ssh.user; host = $ssh.host; port = $portNumber
                            directory = '/tmp'
                            command = 'printf "workspace-job@%s\n" "$PWD"; exec "$SHELL" -i'
                        }
                    }}
                }})
            }
        }
    }
    if ($ssh.host_key_alias) {
        $layout.workspaces.probe.tabs[0].layout.source.value.launch.host_key_alias = $ssh.host_key_alias
    }
    $file = Join-Path $state 'workspaces.json'
    $saved = $layout | ConvertTo-Json -Depth 16
    [IO.File]::WriteAllText($file, $saved)
    [IO.File]::WriteAllText($env:W11TERM_SETTINGS_PATH, '{"shortcuts":{"workspaces":"F8"}}')
    foreach ($mode in 'ui', 'cli', 'launch', 'normal') {
        $skip = $mode -ne 'normal'
        $launch = switch ($mode) {
            'launch' { @('--workspace', 'probe', '--skip-ssh-commands') }
            'normal' { @('--workspace', 'probe') }
            default { @('--demo') }
        }
        $arguments = @('--profiles', ('"' + $catalog + '"'), '--cols', '150', '--rows', '38') + $launch
        $gui = Start-Process -FilePath $guiPath -WorkingDirectory $state -WindowStyle Hidden -PassThru -ArgumentList $arguments
        $app = $gui
        try {
            $window = Wait-InputWindow
            if ($mode -eq 'cli') {
                $id = Wait-Until 'a demo window on the control pipe' {
                    $list = Invoke-SmokeControl @('list') -Starting
                    if ($list.sessions.Count -eq 1) { [string]$list.sessions[0].window_id }
                }
                $opened = Invoke-SmokeControl @('open-workspace', '--name', 'probe', '--window', $id,
                    '--tab-index', '0', '--skip-ssh-commands', '--activate')
                if (!$opened.active -or !$opened.skip_ssh_commands -or $opened.tab_index -ne 0) {
                    throw 'The CLI did not acknowledge the selected restore options.'
                }
            } elseif ($mode -eq 'ui') {
                Press-Key 0x77
                $button = [System.Windows.Automation.ControlType]::Button
                $null = Wait-ProfileControl 'Manage workspace probe' $button -Invoke
                $null = Wait-ProfileControl ('Open one tab' + [char]0x2026) ([System.Windows.Automation.ControlType]::Hyperlink) -Invoke
                (Wait-CheckBox 'Skip SSH startup commands' Off).Toggle()
                $null = Wait-CheckBox 'Skip SSH startup commands' On
                $null = Wait-ProfileControl 'Open selected tab' $button -Invoke
            }
            $pane = Wait-Until 'the requested workspace SSH pane' {
                $list = Invoke-SmokeControl @('list') -Starting
                $target = @($list.sessions | Where-Object { $_.active -and $_.label -ceq $ProfileName })
                if ($target.Count -eq 1) { [string]$target[0].id }
            }
            if ($mode -eq 'cli' -and $pane -ne [string]$opened.workspace_active_pane) {
                throw 'The CLI selected a different SSH pane.'
            }
            $login = Invoke-SmokeControl @('wait-ssh-connected', '--pane', $pane, '--timeout', '75')
            $scope = @('--pane', $pane, '--connection-generation', [string]$login.connection_generation)
            $screen = Invoke-SmokeControl (@('wait-for-text') + $scope + @('--timeout', '15', 'w11term command recording is enabled for this Bash session.'))
            if (!$screen.matched -or $screen.text.Contains('workspace-job@/tmp') -eq $skip) {
                throw "Unexpected workspace command output with skip set to $skip."
            }
            # Verify the actual shell working directory, including on the skipped launch.
            $probe = 'unset HISTFILE; printf "workspace-shell@%s\n" "$PWD"'
            $encoded = [Convert]::ToBase64String([Text.Encoding]::ASCII.GetBytes("$probe`r"))
            $null = Invoke-SmokeControl (@('send-text') + $scope + @('--no-paste', '--base64', $encoded))
            $check = Invoke-SmokeControl (@('wait-for-text') + $scope + @('--timeout', '10', 'workspace-shell@/tmp'))
            if (!$check.matched -or [IO.File]::ReadAllText($file) -cne $saved) {
                throw 'Unexpected working directory or change to the saved workspace.'
            }
            Write-Output "Live workspace passed in /tmp ($mode, skip set to $skip)."
        } finally { Close-FixtureApp $app }
    }
}

$state = [IO.Directory]::CreateTempSubdirectory('w11term-ssh-setup-').FullName
$oldData = $env:W11TERM_DATA_DIR
$oldSettings = $env:W11TERM_SETTINGS_PATH
try {
    $env:W11TERM_DATA_DIR = $state
    $env:W11TERM_SETTINGS_PATH = Join-Path $state 'settings.json'
    $cache = [IO.Directory]::CreateDirectory((Join-Path $state 'tools/cache/v1')).FullName
    # Only stage cached binaries pinned by the repository's built-in catalog.
    foreach ($tool in $manifest.tools) {
        $known = $builtins | Where-Object name -CEQ $tool.name
        $available = $false
        foreach ($build in $tool.builds) {
            $pin = $build.sha256
            $trusted = $known.builds | Where-Object architecture -CEQ $build.architecture
            if (!$build.download -or $build.path -or !$trusted -or $pin -cne $trusted.sha256) {
                throw 'Unexpected build in the Linux tools fixture.'
            }
            $source = Join-Path $CacheDirectory $pin
            if ([IO.File]::Exists($source)) {
                [IO.File]::Copy($source, (Join-Path $cache $pin))
                $available = $true
            }
        }
        if (!$available) { throw 'Pre-download the approved Linux builds before running this smoke test.' }
    }
    foreach ($pass in 1, 2) {
        $gui = Start-Process -FilePath $guiPath -WorkingDirectory $state -WindowStyle Hidden -PassThru `
            -ArgumentList @('--profiles', ('"' + $catalog + '"'), '--profile', ('"' + $ProfileName + '"'), '--cols', '180', '--rows', '36')
        try { Test-SmokeLogin $pass }
        finally {
            # close-pane deliberately refuses the last tab. A hidden window
            # may not have a visible main handle for CloseMainWindow either.
            if (!$gui.HasExited -and $gui.CloseMainWindow()) { $null = $gui.WaitForExit(5000) }
            if (!$gui.HasExited) { $gui.Kill(); $gui.WaitForExit() }
            $gui.Dispose()
        }
    }
    if ($CheckWorkspace) { Test-SmokeWorkspace }
} finally {
    $env:W11TERM_DATA_DIR = $oldData
    $env:W11TERM_SETTINGS_PATH = $oldSettings
    $actual = (Resolve-Path -LiteralPath $state).ProviderPath
    if ($actual -ine $state -or [IO.Path]::GetFileName($actual) -notlike 'w11term-ssh-setup-*') {
        throw 'Unexpected scratch directory.'
    }
    Remove-Item -LiteralPath $actual -Recurse -Force
}
