[CmdletBinding()]
param([Parameter(Mandatory)][string]$Gui, [Parameter(Mandatory)][string]$Cli,
      [Parameter(Mandatory)][string]$State)
$ErrorActionPreference = 'Stop'
. (Join-Path $PSScriptRoot 'support/native-ui.ps1')
Add-Type -Path (Join-Path $PSScriptRoot 'support/save-dialog.cs')
$env:W11TERM_DATA_DIR = Join-Path $State 'data'
$env:W11TERM_SETTINGS_PATH = Join-Path $State 'appearance.json'
$env:W11TERM_EXPORT_SMOKE_DIR = $State
$profiles = Join-Path $State 'profiles.json'
$label = 'Save scrollback as text' + [char]0x2026

function Owned-Dialog([IntPtr]$Owner, [string]$Title) {
    foreach ($handle in [FixtureDialog]::Windows($app.Id)) {
        if ([FixtureDialog]::GetWindow($handle, 4) -ne $Owner) { continue }
        $candidate = [System.Windows.Automation.AutomationElement]::FromHandle($handle)
        if ($candidate.Current.ClassName -eq '#32770' -and (!$Title -or $candidate.Current.Name -eq $Title)) {
            return $candidate
        }
    }
}
function Dialog-Control($Dialog, $Type, [string]$AutomationId) {
    $byType = [System.Windows.Automation.PropertyCondition]::new(
        [System.Windows.Automation.AutomationElement]::ControlTypeProperty, $Type)
    $byId = [System.Windows.Automation.PropertyCondition]::new(
        [System.Windows.Automation.AutomationElement]::AutomationIdProperty, $AutomationId)
    return $Dialog.FindFirst([System.Windows.Automation.TreeScope]::Descendants,
        [System.Windows.Automation.AndCondition]::new($byType, $byId))
}
function Open-Export([switch]$Menu, [string]$ActionLabel = $label, [string]$Title = 'Save scrollback as text') {
    if ($Menu) {
        Invoke-Button (Get-PaneLayoutAction $ActionLabel)
    } else {
        Run-Palette $ActionLabel -Enter
    }
    try {
        return Wait-Until 'native save dialog on the fixture window' { Owned-Dialog $window $Title }
    } catch {
        $visible = foreach ($h in [FixtureDialog]::Windows($app.Id)) {
            $el = [System.Windows.Automation.AutomationElement]::FromHandle($h)
            "$h '$($el.Current.Name)' $($el.Current.ClassName) owned by $([FixtureDialog]::GetWindow($h,4))"
        }
        $root = [System.Windows.Automation.AutomationElement]::FromHandle($window)
        $status = foreach ($node in $root.FindAll([System.Windows.Automation.TreeScope]::Descendants,
                [System.Windows.Automation.Condition]::TrueCondition)) {
            if ($node.Current.Name -match '^Could not save |^The image of pane |^Search commands$') {
                $node.Current.Name
            }
        }
        throw "$_ Fixture HWND $window. Visible fixture windows: $($visible -join ', '). Status: $($status -join '; ')"
    }
}
function Set-Filename($Dialog, [string]$Path, [string]$Suggestion = 'terminal.txt') {
    $handle = [IntPtr]::new($Dialog.Current.NativeWindowHandle)
    $null = Wait-Until 'editable suggested filename' {
        [FixtureDialog]::SetTimestampedFilename($handle, $Path, $Suggestion)
    }
}
function Click-DialogButton($Dialog, [string]$Id) {
    $handle = [IntPtr]::new($Dialog.Current.NativeWindowHandle)
    $null = Wait-Until "dialog button $Id" {
        if ([FixtureDialog]::ClickButton($handle, [int]$Id)) { return $true }
        $button = Dialog-Control $Dialog ([System.Windows.Automation.ControlType]::Button) $Id
        if (!$button -and $Id -eq '6') {
            $yes = [System.Windows.Automation.PropertyCondition]::new(
                [System.Windows.Automation.AutomationElement]::NameProperty, 'Yes')
            $button = $Dialog.FindFirst([System.Windows.Automation.TreeScope]::Descendants, $yes)
        }
        if ($button -and $button.Current.IsEnabled) {
            $invoke = $null
            if ($button.TryGetCurrentPattern([System.Windows.Automation.InvokePattern]::Pattern, [ref]$invoke)) {
                $invoke.Invoke()
                return $true
            }
            if ($Id -eq '6') { return [FixtureDialog]::ConfirmReplace($handle) }
        }
    }
}
function Wait-Saved([string]$Path, [string]$Subject = 'scrollback for pane') {
    $prefix = "Saved $Subject $remote to "
    $buttons = [System.Windows.Automation.PropertyCondition]::new(
        [System.Windows.Automation.AutomationElement]::ControlTypeProperty, [System.Windows.Automation.ControlType]::Button)
    $title = if ($Subject -eq 'image of pane') { 'Save pane image' } else { 'Save scrollback as text' }
    $exportEvidence = @{ Status = '(no export status)'; Provider = '(no provider error)' }
    try {
        $null = Wait-Until "export to $Path" {
            # The Shell provider can retire between accepting Save and
            # publishing the status. Check its HWND before touching UIA.
            if (Find-OwnedDialog $title) { return }
            try {
                $root = [System.Windows.Automation.AutomationElement]::FromHandle($window)
                $names = foreach ($button in $root.FindAll([System.Windows.Automation.TreeScope]::Descendants, $buttons)) {
                    $button.Current.Name
                }
            } catch {
                $cause = $_.Exception.GetBaseException()
                if (!(Test-RetiredNativeProvider $_) -and $cause.Message -ne 'Could not open the process token') { throw }
                $exportEvidence.Provider = $cause.Message
                return
            }
            foreach ($name in $names) {
                if ($name.StartsWith($prefix)) {
                    $exportEvidence.Status = $name
                    # Match the file actually reported. Shell display names can differ
                    # in casing, DOS aliases, or the spelling of the user's profile path.
                    return [FixtureDialog]::SameFile($Path, $name.Substring($prefix.Length))
                }
                if ($name.StartsWith("Could not save $Subject")) { $exportEvidence.Status = $name }
            }
        }
    } catch {
        $windows = [FixtureDialog]::DescribeWindows($app.Id)
        throw "$_ Destination exists: $([IO.File]::Exists($Path)). Status: $($exportEvidence.Status). Last UIA error: $($exportEvidence.Provider). Fixture windows: $windows"
    }
    Wait-Focus $remote
}
function Shell-Pid([string]$Tag) {
    $command = "'$Tag=' + " + '$PID'
    foreach ($c in $command.ToCharArray()) { Post-Key 0x102 ([uint32]$c) }
    Press-Key 13
    $pattern = "$Tag=([0-9]+)"
    $text = (Control @('wait-for-text','--pane',"$local",'--regex','--timeout','15',$pattern)).text
    return [int]([regex]::Match($text, $pattern).Groups[1].Value)
}

$app = Start-Process -FilePath $Gui -ArgumentList @('--profiles', ('"' + $profiles + '"'), '--profile', 'palette-ssh') -WindowStyle Hidden -PassThru -RedirectStandardError (Join-Path $State 'gui.log')
try {
    $window = Wait-InputWindow
    $manifest = Get-ControlManifestPath $app.Id
    $null = Wait-Until 'control pipe' { Test-Path -LiteralPath $manifest }
    $remote = ((Control @('list')).sessions | Where-Object label -eq 'palette-ssh').id
    $null = Control @('wait-for-text','--pane',"$remote",'--timeout','15','ready')
    Run-Palette 'Split right with Palette PowerShell'
    $local = Wait-Until 'PowerShell split' { ((Control @('list')).sessions | Where-Object label -eq 'Palette PowerShell').id }
    Wait-Focus $local
    $null = Control @('wait-for-text','--pane',"$local",'--timeout','15','PS ')
    $shellPid = Shell-Pid 'neighbor-before'
    Picker-Query 'palette-ssh'
    Press-Key 13
    Wait-Focus $remote
    $inputBytes = [IO.File]::ReadAllBytes((Join-Path $State 'history.vt'))
    $null = Control @('send-text','--pane',"$remote",'--no-paste','--base64',[Convert]::ToBase64String($inputBytes))
    $frame = Control @('wait-for-text','--pane',"$remote",'--timeout','15','snapshot-end')
    if ($frame.text.Contains('archived') -or $frame.cols -ge 510) { throw 'Fixture needs offscreen and soft-wrapped content' }

    $new = Join-Path $State '.\new.txt'
    $dialog = Open-Export -Menu
    # Output that arrives while the user chooses the file belongs to the next capture.
    $null = Control @('send-text','--pane',"$remote",'--no-paste','arrived-after-picker')
    $null = Control @('wait-for-text','--pane',"$remote",'--timeout','10','arrived-after-picker')
    Set-Filename $dialog $new
    Click-DialogButton $dialog '1'
    Wait-Saved $new

    # Preoccupy the current minute on either side of a minute rollover. Save
    # without typing anything and verify the suggested sibling is actually used.
    $now = [DateTime]::Now
    foreach ($minute in 0, 1) {
        $stamp = $now.AddMinutes($minute).ToString('yyMMdd_HHmm', [cultureinfo]::InvariantCulture)
        [IO.File]::WriteAllText((Join-Path $State "terminal-$stamp.txt"), 'keep this export')
    }
    $dialog = Open-Export
    $handle = [IntPtr]::new($dialog.Current.NativeWindowHandle)
    $automatic = Wait-Until 'the first unused timestamped scrollback filename' {
        $leaf = [FixtureDialog]::TimestampedFilename($handle, 'terminal.txt')
        if ($leaf -cmatch '-2\.txt$') { $leaf }
    }
    Click-DialogButton $dialog '1'
    Wait-Saved (Join-Path $State $automatic)
    $original = Join-Path $State ($automatic -replace '-2\.txt$', '.txt')
    if ([IO.File]::ReadAllText($original) -cne 'keep this export') { throw 'Earlier export was replaced' }

    $dialog = Open-Export
    Set-Filename $dialog (Join-Path $State 'cancel.txt')
    Click-DialogButton $dialog '2'
    $null = Wait-Until 'save dialog canceled' { !(Owned-Dialog $window 'Save scrollback as text') }
    Wait-Focus $remote

    $replacement = Join-Path $State 'replace.txt'
    $dialog = Open-Export
    Set-Filename $dialog $replacement
    $pickerHandle = [IntPtr]::new($dialog.Current.NativeWindowHandle)
    Click-DialogButton $dialog '1'
    $confirm = Wait-Until 'overwrite confirmation owned by the save dialog' { Owned-Dialog $pickerHandle 'Confirm Save As' }
    $null = Wait-Until 'the overwrite prompt to name the fixture replace.txt' {
        foreach ($node in $confirm.FindAll([System.Windows.Automation.TreeScope]::Descendants,
                [System.Windows.Automation.Condition]::TrueCondition)) {
            if ($node.Current.Name -match '(?i)(?<![\w.-])replace\.txt(?![\w.-])') { return $true }
        }
    }
    Click-DialogButton $confirm '6' # IDYES
    Wait-Saved $replacement
    foreach ($c in 'remote-resumed'.ToCharArray()) { Post-Key 0x102 ([uint32]$c) }
    $null = Control @('wait-for-text','--pane',"$remote",'--timeout','10','remote-resumed')

    $reference = Join-Path $State 'reference.png'
    $savedImage = Join-Path $State 'captured.png'
    $null = Control @('screenshot','--pane',"$remote",$reference)
    $dialog = Open-Export -Menu -ActionLabel ('Save pane image' + [char]0x2026) -Title 'Save pane image'
    $late = [Convert]::ToBase64String([Text.Encoding]::ASCII.GetBytes("`r`nimage-arrived-after-picker`r`n"))
    $null = Control @('send-text','--pane',"$remote",'--no-paste','--base64',$late)
    $null = Control @('wait-for-text','--pane',"$remote",'--timeout','10','image-arrived-after-picker')
    Set-Filename $dialog $savedImage 'terminal.png'
    Click-DialogButton $dialog '1'
    Wait-Saved $savedImage 'image of pane'
    Picker-Query 'Palette PowerShell'
    Press-Key 13
    Wait-Focus $local
    if ((Shell-Pid 'neighbor-after') -ne $shellPid) { throw 'PowerShell PID changed during export' }
} catch {
    throw "$_ at $($_.ScriptStackTrace)"
} finally {
    Close-FixtureApp $app
}
