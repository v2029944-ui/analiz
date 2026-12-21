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
