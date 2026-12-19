[CmdletBinding()]
param([Parameter(Mandatory)][string]$Gui, [Parameter(Mandatory)][string]$Cli,
      [Parameter(Mandatory)][string]$State)
$ErrorActionPreference = 'Stop'
. (Join-Path $PSScriptRoot 'support/native-ui.ps1')
$env:W11TERM_DATA_DIR = Join-Path $State 'data'
$env:W11TERM_SETTINGS_PATH = Join-Path $State 'appearance.json'
$profiles = Join-Path $State 'profiles.json'
$button = [System.Windows.Automation.ControlType]::Button
$textPattern = [System.Windows.Automation.TextPattern]::Pattern
$original = [IO.File]::ReadAllText((Join-Path $State 'markdown-source')).TrimEnd([char]10)
$disk = [IO.File]::ReadAllText((Join-Path $State 'markdown-path'))

function Click([string]$Name) {
    Invoke-Button (Wait-Until "enabled '$Name'" {
        $b = Find-Element $Name $button
        if ($b -and $b.Current.IsEnabled) { $b }
    })
}

function Find-ById([string]$Id) {
    $root = [System.Windows.Automation.AutomationElement]::FromHandle($window)
    $condition = [System.Windows.Automation.PropertyCondition]::new(
        [System.Windows.Automation.AutomationElement]::AutomationIdProperty, $Id)
    return $root.FindAll([System.Windows.Automation.TreeScope]::Descendants, $condition)
}

function Expect-Text([string]$Id, [string]$Text) {
    $null = Wait-Until "element $Id contains '$Text'" {
        foreach ($node in (Find-ById $Id)) {
            $pattern = $null
            if ($node.TryGetCurrentPattern($textPattern, [ref]$pattern)) {
                $value = $pattern.DocumentRange.GetText(-1).Replace([string][char]13 + [char]10, [string][char]10).Replace([char]13, [char]10)
                if ($value.Contains($Text)) { return $true }
            }
        }
    }
}

$app = Start-Process -FilePath $Gui -ArgumentList @('--profiles',('"' + $profiles + '"'),'--profile','palette-ssh') -WindowStyle Hidden -PassThru -RedirectStandardError (Join-Path $State 'gui.log')
try {
    $window = Wait-InputWindow
    $null = Wait-Until 'control pipe' { Test-Path -LiteralPath (Get-ControlManifestPath $app.Id) }
    $pane = (Control @('list')).sessions[0]
    $null = Control @('wait-for-text','--pane',"$($pane.id)",'--timeout','15','src/trace.rs')
    Run-Palette 'Open files here'
    Click 'Deployment.MD'
    Invoke-SftpEntryAction ('Preview text' + [char]0x2026)
    Expect-Text 'sftp-preview-text' $original

    [IO.File]::WriteAllText($disk, "# Server file changed`n", [Text.UTF8Encoding]::new($false))
    $value = [System.Windows.Automation.ValuePattern]::Pattern
    $scrollPattern = [System.Windows.Automation.ScrollPattern]::Pattern
    $lastLine = $original.Split([char]10).Length
    foreach ($query in @('Review health', (':' + $lastLine + ':4'))) {
        (Find-Element 'Find in preview').GetCurrentPattern($value).SetValue($query)
        $null = Wait-Until 'target source paragraph selected' {
            (Find-Element 'Review health.').Current.AutomationId -eq 'sftp-preview-match-line'
        }
        Click 'Markdown Preview'
        $null = Wait-Until 'preview reveals the last paragraph on first parse and cached render' {
            foreach ($viewer in (Find-ById 'sftp-rendered-markdown')) {
                $scroll = $null
                if ($viewer.TryGetCurrentPattern($scrollPattern, [ref]$scroll) -and
                    $scroll.Current.VerticalScrollPercent -gt 95) { return $true }
            }
        }
        Click 'Markdown Source'
        $null = Wait-Until 'original source selection and query restored' {
            $find = Find-Element 'Find in preview'
            $find -and $find.GetCurrentPattern($value).Current.Value -ceq $query -and
                (Find-Element 'Review health.').Current.AutomationId -eq 'sftp-preview-match-line'
        }
    }
    (Find-Element 'Find in preview').GetCurrentPattern($value).SetValue('')
    Expect-Text 'sftp-preview-text' $original
    Click 'Markdown Preview'
    Expect-Text 'sftp-markdown-heading' 'Operations guide'
    Expect-Text 'sftp-markdown-paragraph' 'Verify the build'
    Expect-Text 'sftp-markdown-table-cell' '2222'
    Expect-Text 'sftp-markdown-code' '  cargo test'
    Expect-Text 'sftp-markdown-paragraph' '[Image: tracker]'
    Expect-Text 'sftp-markdown-literal-html' '<img src="https://example.invalid/raw">'
    Expect-Text 'sftp-markdown-paragraph' 'Project docs'
    $null = Wait-Until 'web link exposes its destination to accessibility' {
        Find-Element 'https://example.com/guide' ([System.Windows.Automation.ControlType]::Hyperlink)
    }
    if (Find-Element 'Project docs' ([System.Windows.Automation.ControlType]::Hyperlink)) {
        throw 'The author-supplied label was exposed as a clickable link'
    }
    if (Find-Element 'unsafe' ([System.Windows.Automation.ControlType]::Hyperlink)) {
        throw 'The preview activated an unsafe URL scheme'
    }
    $scroll = Wait-Until 'scrollable Markdown preview' {
        foreach ($viewer in (Find-ById 'sftp-rendered-markdown')) {
            $pattern = $null
            if ($viewer.TryGetCurrentPattern([System.Windows.Automation.ScrollPattern]::Pattern, [ref]$pattern) -and
                $pattern.Current.VerticallyScrollable -and $pattern.Current.VerticalScrollPercent -le 1) {
                return $pattern
            }
        }
    }
    Select-NativeComboItem 'Jump to heading' ('2 ' + [char]0xb7 + ' Restart service') -Close
    $null = Wait-Until 'jump to the last rendered heading' {
        $scroll.Current.VerticalScrollPercent -gt 85
    }
    Select-NativeComboItem 'Jump to heading' 'Top of file' -Close
    $null = Wait-Until 'return to the top of the same preview' {
        $scroll.Current.VerticalScrollPercent -le 1
    }
    Click 'Markdown Source'
    Expect-Text 'sftp-preview-text' $original
    if (Find-Element 'Jump to heading' ([System.Windows.Automation.ControlType]::ComboBox)) {
        throw 'The heading picker remained available in Source'
    }
    $heading = '## Restart **service**'
    $line = 1 + [array]::IndexOf($original.Split([char]10), $heading)
    if ($line -le 1) { throw 'Missing test heading' }
    foreach ($attempt in 1..2) {
        Click 'Markdown Preview'
        Select-NativeComboItem 'Jump to heading' ('2 ' + [char]0xb7 + ' Restart service') -Close
        Invoke-Button (Wait-Until "link to source line $line" {
            Find-Element "Show heading in Source at line $line"
        })
        $null = Wait-Until 'the selected heading sets the original line in Source' {
            $find = Find-Element 'Find in preview'
            $find -and $find.GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern).Current.Value -eq ":$line" -and
                (Find-Element $heading).Current.AutomationId -eq 'sftp-preview-match-line'
        }
        # Revisit the same line with its old query still present in full-file mode.
        if ($attempt -eq 1) { Click 'Markdown Source' }
        else { (Find-Element 'Find in preview').GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern).SetValue('') }
        Expect-Text 'sftp-preview-text' $original
    }
    Click 'Markdown Preview'
    Expect-Text 'sftp-markdown-heading' 'Operations guide'
    Click 'Edit'
    $actual = @{ Value = '<no editor>'; ReadOnly = $null }
    try {
        $null = Wait-Until 'editable source from the original capture' {
            $field = Find-Element 'File text' ([System.Windows.Automation.ControlType]::Edit)
            if (!$field -or $field.Current.AutomationId -ne 'sftp-editor-text' -or !$field.Current.IsEnabled) { return }
            $pattern = $field.GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern)
            $actual.Value = $pattern.Current.Value.Replace("`r`n", "`n").Replace("`r", "`n").TrimEnd([char]10)
            $actual.ReadOnly = $pattern.Current.IsReadOnly
            !$actual.ReadOnly -and $actual.Value -ceq $original
        }
    } catch {
        throw "$($_.Exception.Message). Editor state: $($actual | ConvertTo-Json -Compress)"
    }
    Click 'Close editor'
    $current = (Control @('list')).sessions | Where-Object id -eq $pane.id
    if (!$current.active -or $current.connection_generation -ne $pane.connection_generation) {
        throw 'The Markdown preview replaced the selected SSH connection'
    }
} catch {
    throw "$($_.Exception.Message)$([char]10)$($_.ScriptStackTrace)"
} finally {
    Close-FixtureApp $app
}
