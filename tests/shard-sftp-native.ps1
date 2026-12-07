#Requires -Version 7.0
[CmdletBinding()]
param(
    [Parameter(Mandatory)]
    [ValidateSet(1, 2)]
    [int] $Shard,
    [switch] $List
)

$ErrorActionPreference = 'Stop'
$PSNativeCommandUseErrorActionPreference = $true
Push-Location (Join-Path $PSScriptRoot '..')
try {
    $executables = @(cargo test --locked --features ui-smoke --test sftp --no-run --message-format json |
        ForEach-Object {
            $event = ConvertFrom-Json -InputObject $_
            if ($event.reason -eq 'compiler-message' -and $event.message.rendered) {
                Write-Host $event.message.rendered
            }
            if ($event.reason -eq 'compiler-artifact' -and $event.target.name -eq 'sftp' -and
                $event.profile.test -and $event.executable) {
                $event.executable
            }
        })
    if ($executables.Count -ne 1) { throw 'Expected one native SFTP test executable.' }
    $executable = $executables[0]
    [string[]] $tests = @(& $executable --ignored --list --format terse |
        Where-Object { $_.EndsWith(': test', [StringComparison]::Ordinal) } |
        ForEach-Object { $_.Substring(0, $_.Length - ': test'.Length) })
    [Array]::Sort($tests, [StringComparer]::Ordinal)
    if ($tests.Count -lt 2) { throw 'Expected enough ignored SFTP tests for both shards.' }

    # Interleave the sorted test names so each runner gets a mixture of fixture groups.
    $selected = @(for ($index = $Shard - 1; $index -lt $tests.Count; $index += 2) { $tests[$index] })
    if ($List) {
        $selected
        return
    }

    Write-Host "Running $($selected.Count) of $($tests.Count) native SFTP tests in shard $Shard."
    $failed = $false
    $PSNativeCommandUseErrorActionPreference = $false
    # Keep each invocation below Windows' native command-line limit as the suite grows.
    for ($offset = 0; $offset -lt $selected.Count; $offset += 64) {
        $end = [Math]::Min($offset + 63, $selected.Count - 1)
        $batch = $selected[$offset..$end]
        & $executable --ignored --test-threads=1 --exact @batch
        if ($LASTEXITCODE) { $failed = $true }
    }
    if ($failed) { throw "Native SFTP shard $Shard failed." }
} finally {
    Pop-Location
}
