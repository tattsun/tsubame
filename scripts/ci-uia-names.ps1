# Prints what UI Automation (what Narrator and other screen readers use) sees
# of the controls of one window: one line per control directly in the window,
#
#     <control type> TAB <automation id> TAB <keyboard focusable> TAB <enabled> TAB <name>
#
# in UTF-8. Called by tsubame-settings-check (crates/tsubame-settings/src/bin/check.rs)
# with the handle of a window of the settings program; the checker decides
# what is missing.
#
#     powershell -NoProfile -ExecutionPolicy Bypass -File ci-uia-names.ps1 -Window <handle>
#
# Keep this file ASCII-only (see packaging\windows\install.ps1).

[CmdletBinding()]
param(
    [Parameter(Mandatory = $true)][long]$Window
)

Set-StrictMode -Version 2
$ErrorActionPreference = 'Stop'
[Console]::OutputEncoding = New-Object System.Text.UTF8Encoding($false)

Add-Type -AssemblyName UIAutomationClient
Add-Type -AssemblyName UIAutomationTypes

$root = [System.Windows.Automation.AutomationElement]::FromHandle([IntPtr]$Window)
$scope = [System.Windows.Automation.TreeScope]::Children
$all = [System.Windows.Automation.Condition]::TrueCondition
foreach ($element in $root.FindAll($scope, $all)) {
    $current = $element.Current
    $type = $current.ControlType.ProgrammaticName -replace '^ControlType\.', ''
    $name = $current.Name -replace "[`r`n`t]+", ' '
    [Console]::Out.WriteLine(('{0}{5}{1}{5}{2}{5}{3}{5}{4}' -f $type, $current.AutomationId,
        $current.IsKeyboardFocusable, $current.IsEnabled, $name, "`t"))
}
exit 0
