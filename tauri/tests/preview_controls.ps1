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
    if ($Name -eq 'Тестовая выработка ＋') {
        # Some UIA providers omit the CSS ::after decoration on the view button.
        $plain = [System.Windows.Automation.PropertyCondition]::new($element::NameProperty, 'Тестовая выработка')
        $condition = [System.Windows.Automation.OrCondition]::new($condition, $plain)
    }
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
    if (!$window) { throw "No Preview window while waiting for $Name" }
    $found = @($window.FindAll($scope, $condition) | ForEach-Object { $_.Current.ControlType.ProgrammaticName })
    throw "No $Type named $Name in the Preview window. Matches: $found"
}

function Invoke-PreviewButton([string]$Name) {
    $control = Find-PreviewControl $Name 'Button' -Ready
    if (!$control.Current.IsEnabled) { throw "Button disabled: $Name" }
    if ($Name -eq 'Настройки' -or ($Name -eq 'Тестовая выработка ＋' -and
            $control.GetCurrentPropertyValue($element::IsExpandCollapsePatternAvailableProperty))) {
        $control.GetCurrentPattern([System.Windows.Automation.ExpandCollapsePattern]::Pattern).Expand()
    } elseif ($control.Current.IsEnabled -and $control.GetCurrentPropertyValue($element::IsTogglePatternAvailableProperty)) {
        $control.GetCurrentPattern([System.Windows.Automation.TogglePattern]::Pattern).Toggle()
    } else {
        $control.GetCurrentPattern([System.Windows.Automation.InvokePattern]::Pattern).Invoke()
    }
}

function Test-PreviewImportDialog([string]$Title, [string]$Text, [string]$Action, [string]$Choice = '') {
    # Locate only the active dialog in this installed test client's WebView.
    $submit = Find-PreviewControl $Action 'Button' -Ready
    $walker = [System.Windows.Automation.TreeWalker]::ControlViewWalker
    $dialog = $walker.GetParent($submit)
    while ($dialog -and $dialog.Current.Name -cne $Title) {
        if ($dialog.Current.ControlType -in @([System.Windows.Automation.ControlType]::Document,
                                            [System.Windows.Automation.ControlType]::Window)) { break }
        $dialog = $walker.GetParent($dialog)
    }
    if (!$dialog -or $dialog.Current.Name -cne $Title -or $submit.Current.IsOffscreen) {
        throw "Expected a visible Excel confirmation: $Title"
    }
    $nodes = $dialog.FindAll($scope, [System.Windows.Automation.Condition]::TrueCondition)
    $content = ($nodes | ForEach-Object { $_.Current.Name }) -join ' '
    if (!$content.Contains($Text)) { throw "Expected Excel confirmation text: $Text" }
    $cancel = @($nodes | Where-Object {
        $_.Current.Name -ceq 'Отмена' -and $_.Current.ControlType -eq [System.Windows.Automation.ControlType]::Button
    })
    if ($cancel.Count -ne 1 -or !$cancel[0].Current.IsEnabled -or $cancel[0].Current.IsOffscreen) {
        throw 'Missing Excel cancellation control'
    }
    if (!$Choice) { return }
    if ($Choice -eq 'cancel') { $button = $cancel[0] }
    elseif ($Choice -eq 'accept') { $button = $submit }
    else { throw 'Unknown confirmation choice' }
    $button.GetCurrentPattern([System.Windows.Automation.InvokePattern]::Pattern).Invoke()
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

function Get-PreviewPickerPoint {
    # The file input covers the visible label. Its HTML label "Файл .xlsx"
    # is clipped and is not the name of a UIA Button on the installed 13.
    Invoke-PreviewButton 'Импорт Excel'
    Invoke-PreviewButton 'Один файл'
    $label = Find-PreviewControl 'Выбрать файл Excel…' ''
    Get-PreviewPoint $label
}

function Get-PreviewPoint($Control) {
    $bounds = $Control.Current.BoundingRectangle
    if ($Control.Current.IsOffscreen -or $bounds.Width -le 0 -or $bounds.Height -le 0) {
        throw 'The Preview control is not visible'
    }
    [ordered]@{
        hwnd = $app.MainWindowHandle.ToInt64()
        x = [int]($bounds.Left + $bounds.Width / 2)
        y = [int]($bounds.Top + $bounds.Height / 2)
    } | ConvertTo-Json -Compress
}

function Focus-PreviewPeriod {
    Invoke-PreviewButton 'Названия слева, периоды в столбцах'
    $period = Find-PreviewControl 'Период отчёта' 'ComboBox' -Ready
    $period.SetFocus()
    $end = (Get-Date).AddSeconds(5)
    while (!$period.Current.HasKeyboardFocus) {
        if ((Get-Date) -ge $end) { throw 'Period selector did not receive focus' }
        Start-Sleep -Milliseconds 50
    }
    Get-PreviewPoint $period
}

function Get-PreviewDayPoint {
    # An uncommitted week has no A/B choices. Wait for the actual option in this combo.
    $period = Find-PreviewControl 'Период отчёта' 'ComboBox' -Ready
    $day = [System.Windows.Automation.PropertyCondition]::new($element::NameProperty, 'День')
    $end = (Get-Date).AddSeconds(5)
    do {
        foreach ($item in $period.FindAll($scope, $day)) {
            $current = $item.Current
            if ($current.IsEnabled -and !$current.IsOffscreen -and !$current.BoundingRectangle.IsEmpty) {
                Get-PreviewPoint $item
                return
            }
        }
        Start-Sleep -Milliseconds 50
    } while ((Get-Date) -lt $end)
    throw 'The Day option did not open under the report period selector'
}

function Start-PreviewTitleReview {
    # Source choice exists only in the daily layout.
    $source = Find-PreviewControl 'Источник А' 'RadioButton' -Ready
    $source.GetCurrentPattern($select).Select()
    $end = (Get-Date).AddSeconds(5)
    while (!$source.GetCurrentPattern($select).Current.IsSelected) {
        if ((Get-Date) -ge $end) { throw 'Source A was not selected' }
        Start-Sleep -Milliseconds 50
    }
    Invoke-PreviewButton 'Проверить Excel'
}

function Test-PreviewDesigner([bool]$Create) {
    if ($Create) {
        Invoke-PreviewButton 'Конструктор отчётов'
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
        Invoke-PreviewButton 'Создать вариант'
        $variant = Find-PreviewControl 'Название' 'Edit' -Ready
        $variant.GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern).SetValue('Моя тестовая сводка')
        Invoke-PreviewButton 'Сохранить и открыть'
    } else {
        Invoke-PreviewButton 'Тестовая выработка ＋'
        Invoke-PreviewButton 'Моя тестовая сводка'
    }
    $null = Find-PreviewControl 'Нет целых документов за этот период. Измените отбор или загрузите книгу.' ''
    $null = Find-PreviewControl 'Показатели по подразделениям' ''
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
