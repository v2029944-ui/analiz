# UI Automation for an ordinary, installed, non-debug Preview on a disposable runner.
# Parameters are provided by preview_upgrade.py. Never enumerate the desktop.
$ErrorActionPreference = 'Stop'
Add-Type -AssemblyName UIAutomationClient,UIAutomationTypes,WindowsBase
$scope = [System.Windows.Automation.TreeScope]::Descendants
$element = [System.Windows.Automation.AutomationElement]
$select = [System.Windows.Automation.SelectionItemPattern]::Pattern

function Find-PreviewControl([string]$Name, [string]$Type, [int]$Seconds=40, [switch]$Ready) {
    $end = (Get-Date).AddSeconds($Seconds)
    $condition = [System.Windows.Automation.PropertyCondition]::new($element::NameProperty, $Name)
    do {
        $app.Refresh()
        if ($app.HasExited) { throw 'Preview closed unexpectedly' }
        if ($app.MainWindowHandle -ne [IntPtr]::Zero) {
            $window = $element::FromHandle($app.MainWindowHandle)
            try {
                foreach ($match in $window.FindAll($scope, $condition)) {
                    if ($Ready -and !$match.Current.IsEnabled) { continue }
                    if (!$Type -or $match.Current.ControlType.ProgrammaticName -eq "ControlType.$Type") { return $match }
                }
            } catch [System.Windows.Automation.ElementNotAvailableException] {}
        }
        Start-Sleep -Milliseconds 250
    } while ((Get-Date) -lt $end)
    throw "No $Type named $Name in the Preview window"
}

function Invoke-PreviewButton([string]$Name) {
    $control = Find-PreviewControl $Name 'Button' -Ready
    if (!$control.Current.IsEnabled) { throw "Button disabled: $Name" }
    if ($Name -eq 'Настройки') {
        $control.GetCurrentPattern([System.Windows.Automation.ExpandCollapsePattern]::Pattern).Expand()
    } elseif ($control.Current.IsEnabled -and $control.GetCurrentPropertyValue($element::IsTogglePatternAvailableProperty)) {
        $control.GetCurrentPattern([System.Windows.Automation.TogglePattern]::Pattern).Toggle()
    } else {
        $control.GetCurrentPattern([System.Windows.Automation.InvokePattern]::Pattern).Invoke()
    }
}

function Test-PreviewRejectedTitle {
    $end = (Get-Date).AddSeconds(60)
    $text = [System.Windows.Automation.PropertyCondition]::new($element::ControlTypeProperty, [System.Windows.Automation.ControlType]::Text)
    do {
        $app.Refresh()
        if ($app.HasExited) { throw 'Preview exited during Excel review' }
        $window = $element::FromHandle($app.MainWindowHandle)
        try {
            foreach ($node in $window.FindAll($scope, $text)) {
                if ($node.Current.Name -cmatch '\[XLSX-WORK\].*ячейка A1819\b') { return }
            }
        } catch [System.Windows.Automation.ElementNotAvailableException] {}
        Start-Sleep -Milliseconds 250
    } while ((Get-Date) -lt $end)
    throw 'The published reader did not report XLSX-WORK at A1819'
}

function Start-PreviewTitleReview {
    Invoke-PreviewButton 'Названия слева, периоды в столбцах'
    $period = Find-PreviewControl 'Период отчёта' 'ComboBox' -Ready
    $period.GetCurrentPattern([System.Windows.Automation.ExpandCollapsePattern]::Pattern).Expand()
    $day = Find-PreviewControl 'День' 'ListItem' -Ready
    $day.GetCurrentPattern($select).Select()
    $source = Find-PreviewControl 'Источник А' 'RadioButton' -Ready
    $source.GetCurrentPattern($select).Select()
    Invoke-PreviewButton 'Проверить Excel'
}

function Test-PreviewDesigner([bool]$Create) {
    Invoke-PreviewButton 'Конструктор отчётов'
    if ($Create) {
        Invoke-PreviewButton 'Создать отдельную базу'
        Invoke-PreviewButton 'Создать базу'
        Invoke-PreviewButton 'Добавить источник'
        $field = Find-PreviewControl 'Название источника' 'Edit' -Ready
        $field.GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern).SetValue('Тестовый источник')
        Invoke-PreviewButton 'Сохранить'
        $null = Find-PreviewControl 'Тестовый источник' ''
        Invoke-PreviewButton 'Создать вид'
        $name = Find-PreviewControl 'Название вида' 'Edit' -Ready
        $name.GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern).SetValue('Тестовая выработка')
        Invoke-PreviewButton 'Создать вид'
        $null = Find-PreviewControl 'Новая версия' 'Button'
    } else {
        $null = Find-PreviewControl 'Тестовый источник' ''
        $null = Find-PreviewControl 'Тестовая выработка' ''
    }
    Invoke-PreviewButton 'Закрыть конструктор'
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
