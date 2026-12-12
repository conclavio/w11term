[CmdletBinding()]
param([Parameter(Mandatory)][string]$Gui, [Parameter(Mandatory)][string]$Cli,
      [Parameter(Mandatory)][string]$State)
$ErrorActionPreference = 'Stop'
. (Join-Path $PSScriptRoot 'support/native-ui.ps1')

Add-Type @'
using System;
using System.ComponentModel;
using System.Runtime.InteropServices;
public static class FixtureVault {
    [StructLayout(LayoutKind.Sequential)]
    struct Header { public uint Flags, Type; public IntPtr TargetName; }

    [DllImport("advapi32.dll", EntryPoint="CredEnumerateW", CharSet=CharSet.Unicode, SetLastError=true)]
    static extern bool Enumerate(string filter, uint flags, out int count, out IntPtr entries);
    [DllImport("advapi32.dll", EntryPoint="CredDeleteW", CharSet=CharSet.Unicode, SetLastError=true)]
    static extern bool Delete(string target, uint type, uint flags);
    [DllImport("advapi32.dll", EntryPoint="CredFree")]
    static extern void Free(IntPtr entries);

    public static int Entries(string reference, bool remove) {
        if (!System.Text.RegularExpressions.Regex.IsMatch(reference, "\\A[0-9a-f]{32}\\z"))
            throw new ArgumentException("Invalid fixture vault reference");
        string prefix = "w11term:ssh-password:v1:" + reference + ":";
        int count;
        IntPtr entries;
        if (!Enumerate(prefix + "*", 0, out count, out entries)) {
            int error = Marshal.GetLastWin32Error();
            if (error == 1168) return 0;
            throw new Win32Exception(error);
        }
        try {
            for (int i = 0; i < count; ++i) {
                var entry = (Header)Marshal.PtrToStructure(Marshal.ReadIntPtr(entries, i * IntPtr.Size), typeof(Header));
                string name = Marshal.PtrToStringUni(entry.TargetName);
                if (entry.Type != 1 || !name.StartsWith(prefix, StringComparison.Ordinal))
                    throw new InvalidOperationException("Credential Manager returned an unrelated entry");
                if (remove && !Delete(name, entry.Type, 0))
                    throw new Win32Exception(Marshal.GetLastWin32Error());
            }
            return count;
        } finally { Free(entries); }
    }
}
'@

$env:W11TERM_DATA_DIR = Join-Path $State 'data'
$env:W11TERM_SETTINGS_PATH = Join-Path $State 'appearance.json'
$profiles = Join-Path $State 'profiles.json'
$button = [System.Windows.Automation.ControlType]::Button
$edit = [System.Windows.Automation.ControlType]::Edit
$app = $null
$reference = $null

function Open-Fixture([string]$Profile) {
    Start-Process -FilePath $Gui -ArgumentList @('--profiles', ('"' + $profiles + '"'),
        '--profile', ('"' + $Profile + '"'), '--cols', '90', '--rows', '24') -WindowStyle Hidden -PassThru -RedirectStandardError (Join-Path $State 'gui.log')
}

function Click([string]$Name) {
    Invoke-Button (Wait-Until "'$Name' button" { Find-Element $Name $button })
}

function Edit-FixtureProfile {
    # The local shell can take focus as it finishes starting. Set the search
    # through UI Automation so the edit doesn't depend on keyboard focus.
    Press-Key 0x76
    $field = Wait-Until 'command palette' { Find-Element 'Search commands' $edit -Visible }
    $field.GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern).SetValue('Settings')
    Invoke-PaletteResult 'Settings'
    Click 'Edit profile palette-ssh'
}

function Read-Profile {
    (Get-Content -Raw -LiteralPath $profiles | ConvertFrom-Json).profiles.'palette-ssh'
}

function Request-PasswordRemoval([string]$EndpointLabel, [switch]$Multiple) {
    $trigger = 'Forget saved password' + [char]0x2026
    if ($Multiple) {
        $reveal = @{ scroll = $null }
        $null = Wait-Until 'visible list of saved password targets' {
            $list = Get-NativeExpanderElement $trigger
            if ($list -and !$list.Current.IsOffscreen) { return $true }
            Move-NativeControlIntoView $list $reveal
        }
        Set-NativeExpansion $trigger $true
        $trigger = $EndpointLabel
    }
    $search = @{ scroll = $null }
    Invoke-Button (Wait-Until 'visible saved password action' {
        $item = Find-Element $trigger $button
        if (!$item -or !$item.Current.IsEnabled) { return }
        if ($item.Current.IsOffscreen) {
            Move-NativeControlIntoView $item $search
            return
        }
        $item
    })
    $null = Wait-Until "review the saved password for $EndpointLabel before removing it" {
        if (!(Find-Element 'Confirm forget saved password' $button)) { return }
        Get-NativeTextLabels | Where-Object {
            $_.StartsWith("Forget the saved Windows password for ${EndpointLabel}?", [StringComparison]::Ordinal)
        }
    }
}

function Wait-Pane {
    $null = Wait-Until 'control pipe' { Test-Path -LiteralPath (Get-ControlManifestPath $app.Id) }
    Wait-Until 'the SSH pane is listed' {
        ((Control @('list')).sessions | Where-Object label -eq 'palette-ssh').id
    }
}

function Wait-Password([int]$Pane, [string]$Instructions, [string]$Stage) {
    $null = Wait-Until "$Stage password prompt for pane $Pane" {
        $question = ((Control @('list')).sessions | Where-Object id -eq $Pane).prompt.question
        $question.kind -eq 'authentication' -and $question.instructions -like $Instructions
    }
}

function Sign-In([string]$Password) {
    $field = Wait-Until 'masked SSH password field' {
        $item = Find-Element 'Password' $edit -Visible
        if ($item -and $item.Current.IsPassword) { $item }
    }
    $field.SetFocus()
    $null = Wait-Until 'password field focus' { $field.Current.HasKeyboardFocus }
    $target = Wait-Until 'WinUI password input window' {
        $focused = [FixtureMessages]::FocusedWindow($window, $app.Id)
        if ($focused -ne [IntPtr]::Zero) { $focused }
    }
    foreach ($character in $Password.ToCharArray()) {
        if (![FixtureMessages]::PostKey($target, 0x102, [uint32]$character)) {
            throw 'Could not type a fixture password'
        }
    }
    Click 'Sign in'
}

function Assert-Connected([int]$Pane) {
    $terminal = Control @('wait-for-text', '--pane', "$Pane", '--timeout', '15', 'game prompt>')
    $auth = (Control @('inspect', '--pane', "$Pane")).ssh.destination.authentication
    if ($auth.method -cne 'password' -or $terminal.text.Contains('secret')) {
        throw 'Expected SSH password authentication without a password in the terminal'
    }
}

try {
    $app = Open-Fixture 'Palette PowerShell'
    $window = Wait-InputWindow
    Edit-FixtureProfile
    Select-NativeComboItem 'Authentication' 'Windows vault password' -Close
    $null = Wait-Until 'the profile editor applies the vault authentication mode' {
        Find-Element 'The first successful password sign-in saves the password in Windows Credential Manager on this PC.'
    }
    Click 'Save profile changes'
    $null = Wait-Until 'the edited profile is saved' { Find-Element 'Changes saved.' }
    $reference = Wait-Until 'profile contains only the vault reference' {
        $profile = Read-Profile
        if ($profile.auth -ceq 'windows-vault' -and $profile.credential_ref -cmatch '^[0-9a-f]{32}$') {
            $profile.credential_ref
        }
    }
    Close-FixtureApp $app
    $app = $null

    $app = Open-Fixture 'palette-ssh'
    $window = Wait-InputWindow
    $pane = Wait-Pane
    Wait-Password $pane '*After successful sign-in*' 'First sign-in'
    Sign-In 'wrong'
    Wait-Password $pane '*Password rejected*' 'Retry after rejection'
    if ([FixtureVault]::Entries($reference, $false) -ne 0) { throw 'A rejected password reached Credential Manager' }
    Sign-In 'secret'
    Assert-Connected $pane
    if ([FixtureVault]::Entries($reference, $false) -ne 1) { throw 'Expected one local Windows credential' }
    if ((Get-Content -Raw -LiteralPath $profiles) -match '"secret"|"wrong"') { throw 'A password reached the profile JSON' }
    Close-FixtureApp $app
    $app = $null

    $app = Open-Fixture 'palette-ssh'
    $window = Wait-InputWindow
    $pane = Wait-Pane
    Assert-Connected $pane
    Close-FixtureApp $app
    $app = $null

    # Trust a different verified peer at the same address, while keeping the reference.
    $replacement = [IO.File]::ReadAllText((Join-Path $State 'replacement-pin'))
    $catalog = Get-Content -Raw -LiteralPath $profiles | ConvertFrom-Json
    $catalog.profiles.'palette-ssh'.host_key = $replacement
    [IO.File]::WriteAllText($profiles, ($catalog | ConvertTo-Json -Depth 32))

    $app = Open-Fixture 'palette-ssh'
    $window = Wait-InputWindow
    $pane = Wait-Pane
    Wait-Password $pane '*After successful sign-in*' 'Sign-in after host key change'
    Click 'Cancel'
    if ([FixtureVault]::Entries($reference, $false) -ne 1) { throw 'Cancelling changed the vault' }
    Close-FixtureApp $app
    $app = $null

    $savedBytes = [Convert]::ToBase64String([IO.File]::ReadAllBytes($profiles))
    $saved = Read-Profile
    $endpoint = "SSH destination $([char]0xb7) $($saved.user)@$($saved.host):$($saved.port)"
    $app = Open-Fixture 'Palette PowerShell'
    $window = Wait-InputWindow
    Edit-FixtureProfile

    Request-PasswordRemoval $endpoint
    if ([FixtureVault]::Entries($reference, $false) -ne 1) {
        throw 'Selecting a password for review changed the vault before confirmation'
    }
    Click 'Keep saved password'
    $null = Wait-Until 'the removal review closes when keeping the saved password' {
        !(Find-Element 'Confirm forget saved password' $button)
    }
    if ([FixtureVault]::Entries($reference, $false) -ne 1) { throw 'Keeping the password changed the vault' }

    Request-PasswordRemoval $endpoint
    Click 'Confirm forget saved password'
    $null = Wait-Until 'the offline profile editor clears the saved credential and reports success' {
        (Find-Element 'Forgot the saved Windows password.') -and
            !(Find-Element 'Confirm forget saved password' $button) -and
            [FixtureVault]::Entries($reference, $false) -eq 0
    }

    Request-PasswordRemoval $endpoint
    Click 'Confirm forget saved password'
    $null = Wait-Until 'forgetting an empty fixture reference reports that no password was saved' {
        Find-Element 'No Windows password was saved for this credential.'
    }
    if ([Convert]::ToBase64String([IO.File]::ReadAllBytes($profiles)) -cne $savedBytes -or
        (Read-Profile).credential_ref -cne $reference) {
        throw 'Forgetting a Windows credential changed the saved profile or its reference'
    }

    # With a second credential the user must still pick which endpoint to review.
    Close-FixtureApp $app
    $app = $null
    $catalog = Get-Content -Raw -LiteralPath $profiles | ConvertFrom-Json
    $jump = @{ host = 'gateway.example'; user = 'ops'; port = 2222; auth = 'windows-vault'
        credential_ref = [Guid]::NewGuid().ToString('N') }
    $catalog.profiles.'palette-ssh' | Add-Member -NotePropertyName proxy_jump -NotePropertyValue @($jump) -Force
    [IO.File]::WriteAllText($profiles, ($catalog | ConvertTo-Json -Depth 32))
    $app = Open-Fixture 'Palette PowerShell'
    $window = Wait-InputWindow
    Edit-FixtureProfile
    $jumpLabel = "Jump host 1 $([char]0xb7) ops@gateway.example:2222"
    Request-PasswordRemoval $jumpLabel -Multiple
    Click 'Keep saved password'
    $null = Wait-Until 'dismiss jump host password review' {
        !(Find-Element 'Confirm forget saved password' $button)
    }
} catch {
    $reason = $_
    if ($app -and !$app.HasExited) {
        Control @('list') | ConvertTo-Json -Depth 8 | Write-Output
        "Visible text: $((Get-NativeTextLabels) -join ' | ')" | Write-Output
    }
    throw "$($reason.Exception.Message)$([char]10)$($reason.ScriptStackTrace)"
} finally {
    try {
        if ($app) { Close-FixtureApp $app }
    } finally {
        if ($reference) { $null = [FixtureVault]::Entries($reference, $true) }
    }
}
