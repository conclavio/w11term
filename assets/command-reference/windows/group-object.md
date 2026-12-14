# Group-Object

> Group pipeline objects by a shared value. Use -NoElement for a compact count without the members.
> See also: `Measure-Object`, `Sort-Object`, `Select-Object`.
> More information: <https://learn.microsoft.com/en-us/powershell/module/microsoft.powershell.utility/group-object?view=powershell-5.1>.

- Count files by extension in the current folder

`Get-ChildItem -File | Group-Object Extension -NoElement | Sort-Object Count -Descending`

- List repeated process names and instance counts

`Get-Process | Group-Object ProcessName -NoElement | Where-Object Count -gt 1`

- Inspect services grouped by status

`Get-Service | Group-Object Status`
