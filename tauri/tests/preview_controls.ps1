# UI Automation for an ordinary, installed, non-debug Preview on a disposable runner.
# Parameters are provided by preview_upgrade.py. Never enumerate the desktop.
$ErrorActionPreference = 'Stop'
Add-Type -AssemblyName UIAutomationClient,UIAutomationTypes,WindowsBase
$scope = [System.Windows.Automation.TreeScope]::Descendants
$element = [System.Windows.Automation.AutomationElement]
$select = [System.Windows.Automation.SelectionItemPattern]::Pattern

function Find-PreviewControl([string]$Name, [string]$Type, [int]$Seconds=40) {
    $end = (Get-Date).AddSeconds($Seconds)
    $condition = [System.Windows.Automation.PropertyCondition]::new($element::NameProperty, $Name)
    do {
        $app.Refresh()
        if ($app.HasExited) { throw 'Preview closed unexpectedly' }
        if ($app.MainWindowHandle -ne [IntPtr]::Zero) {
            $window = $element::FromHandle($app.MainWindowHandle)
            try {
                foreach ($match in $window.FindAll($scope, $condition)) {
                    if (!$Type -or $match.Current.ControlType.ProgrammaticName -eq "ControlType.$Type") { return $match }
                }
            } catch [System.Windows.Automation.ElementNotAvailableException] {}
        }
        Start-Sleep -Milliseconds 250
    } while ((Get-Date) -lt $end)
    throw "No $Type named $Name in the Preview window"
}

function Invoke-PreviewButton([string]$Name) {
    $control = Find-PreviewControl $Name 'Button'
    if (!$control.Current.IsEnabled) { throw "Button disabled: $Name" }
    if ($Name -eq 'Настройки') {
        $control.GetCurrentPattern([System.Windows.Automation.ExpandCollapsePattern]::Pattern).Expand()
    } else {
        $control.GetCurrentPattern([System.Windows.Automation.InvokePattern]::Pattern).Invoke()
    }
}

function Test-PreviewSettings([string]$Version, [bool]$SetSize) {
    Invoke-PreviewButton 'Настройки'
    $null = Find-PreviewControl "Версия $Version" ''
    $radio = Find-PreviewControl '90%' 'RadioButton'
    if ($SetSize) { $radio.GetCurrentPattern($select).Select() }
    $end = (Get-Date).AddSeconds(10)
    do {
        $radio = Find-PreviewControl '90%' 'RadioButton'
        if ($radio.GetCurrentPattern($select).Current.IsSelected) { return }
        Start-Sleep -Milliseconds 200
    } while ((Get-Date) -lt $end)
    throw 'Interface scale was not preserved'
}

function Test-PreviewOffer([string]$Message, [bool]$Install) {
    Invoke-PreviewButton 'Проверить обновления'
    $null = Find-PreviewControl $Message '' 50
    if ($Install) {
        Invoke-PreviewButton 'Обновить'
    } else {
        $window = $element::FromHandle($app.MainWindowHandle)
        $condition = [System.Windows.Automation.PropertyCondition]::new($element::NameProperty, 'Обновить')
        if ($window.FindFirst($scope, $condition)) { throw 'Unexpected update offer' }
    }
}

function Close-PreviewWindow {
    # Get-Process can discard the exit code if it opens the handle after
    # the window closes. Keep that handle until the code has been read.
    $null = $app.Handle
    $app.Refresh()
    if ($app.HasExited) { throw 'Preview exited before the close request' }
    if ($app.MainWindowHandle -eq [IntPtr]::Zero) { throw 'No Preview window to close' }
    if (!$app.CloseMainWindow()) { throw 'Preview refused the normal close request' }
    if (!$app.WaitForExit(30000)) {
        $app.Refresh()
        throw "Preview did not exit in 30 s (responding=$($app.Responding), window=$($app.MainWindowHandle))"
    }
    $code = $app.ExitCode
    if ($null -eq $code) { throw 'Windows returned no Preview exit code' }
    if ($code -ne 0) { throw "Preview exited with code $code" }
}
