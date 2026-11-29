[CmdletBinding()]
param([Parameter(Mandatory)][string]$Gui, [Parameter(Mandatory)][string]$Cli,
      [Parameter(Mandatory)][string]$State)
. (Join-Path $PSScriptRoot 'support/mixed-tab-layout.ps1')

$trace = Join-Path $State 'code-trace'
$env:W11TERM_TEST_CODE_TRACE = $trace
$remote = [IO.File]::ReadAllText((Join-Path $State 'remote-file'))
$original = [IO.File]::ReadAllBytes((Join-Path $State 'original-copy'))
$original64 = [Convert]::ToBase64String($original)
$utf8 = [Text.UTF8Encoding]::new($false)
$name = 'deploy [' + [char]0x96ea + '].sh'

function Click-Work([string]$Name) {
    Invoke-Button (Wait-Until "enabled '$Name'" {
        $item = Find-Element $Name $button
        if ($item -and $item.Current.IsEnabled) { $item }
    })
}
function Text-In([string]$Name, [string]$Text) {
    $item = Find-Element $Name
    if ($item) {
        $item.GetCurrentPattern([System.Windows.Automation.TextPattern]::Pattern).DocumentRange.GetText(-1).Contains($Text)
    }
}
function Editor-Status {
    $root = [System.Windows.Automation.AutomationElement]::FromHandle($window)
    $condition = [System.Windows.Automation.PropertyCondition]::new(
        [System.Windows.Automation.AutomationElement]::AutomationIdProperty, 'sftp-editor-status')
    $item = $root.FindFirst([System.Windows.Automation.TreeScope]::Descendants, $condition)
    if ($item) { $item.Current.Name }
}

$app = Start-Process -FilePath $Gui -ArgumentList @('--profiles',('"' + $profiles + '"'),'--profile','palette-ssh') -WindowStyle Hidden -PassThru -RedirectStandardError (Join-Path $State 'gui.log')
try {
    $window = Wait-InputWindow
    $null = Wait-Until 'control pipe' { Test-Path -LiteralPath (Get-ControlManifestPath $app.Id) }
    $pane = (Control @('list')).sessions[0].id
    $null = Control @('wait-for-text','--pane',"$pane",'--timeout','15','src/trace.rs')
    Run-Palette 'Open files here'
    Click-Work $name
    Invoke-SftpEntryAction ('Preview text' + [char]0x2026)
    Click-Work 'Edit'
    Click-Work 'Open in VS Code'
    $copy = Wait-Until 'the VS Code launcher received a local working file' {
        if (Test-Path -LiteralPath $trace) {
            $path = [IO.File]::ReadAllText($trace)
            if (Test-Path -LiteralPath $path -PathType Leaf) { $path }
        }
    }
    if (![IO.Path]::GetFileName($copy).Equals($name) -or [Convert]::ToBase64String([IO.File]::ReadAllBytes($copy)) -cne $original64) {
        throw 'The working copy lost the remote name or original bytes'
    }
    Click-Work 'Close editor'
    Click-Work 'Resume draft'
    [IO.File]::WriteAllText($copy, "#!/bin/sh`nreviewed command`nlast`n", $utf8)
    Click-Work 'Review saved changes'
    $null = Wait-Until 'review shows the old and new line' {
        (Text-In 'VS Code text differences' 'old command') -and (Text-In 'VS Code text differences' 'reviewed command')
    }
    if ([Convert]::ToBase64String([IO.File]::ReadAllBytes($remote)) -cne $original64) {
        throw 'Review wrote to the remote before the upload was approved'
    }

    [IO.File]::WriteAllText($remote, "competing remote edit`n", $utf8)
    Click-Work 'Upload reviewed changes'
    $null = Wait-Until 'the conflict is shown in the still-open review' {
        (Editor-Status) -like '*changed*' -and (Text-In 'VS Code text differences' 'reviewed command')
    }
    if ([IO.File]::ReadAllText($remote) -cne "competing remote edit`n") {
        throw 'The conflict check overwrote another edit'
    }

    [IO.File]::WriteAllBytes($remote, $original)
    [IO.File]::WriteAllText($copy, "#!/bin/sh`nlater unscreened edit`nlast`n", $utf8)
    Click-Work 'Upload reviewed changes'
    $null = Wait-Until 'explicit upload commits the reviewed snapshot' {
        $text = [IO.File]::ReadAllText($remote)
        $text.Contains('reviewed command') -and !$text.Contains('unscreened')
    }
} catch {
    throw "$($_.Exception.Message)$([char]10)$($_.ScriptStackTrace)"
} finally {
    Close-FixtureApp $app
}
