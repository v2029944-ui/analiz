# Проверка исходников конструкторов отчётов и источников

26 декабря 2026 года. Проверенная [ревизия исходников](https://github.com/v2029944-ui/analiz/tree/86037ea7feb86cc201a7492e69d861efcf68d320) — `86037ea7feb86cc201a7492e69d861efcf68d320`. Дерево Git — `6dd09318e8d5a213b7a87d6e9bab49040371c7b6`. Восстановление этой версии не зависит от текущего положения веток и срока хранения временных результатов CI.

## Как восстановить и проверить

1. Сохраните [ZIP исходников по полному SHA](https://codeload.github.com/v2029944-ui/analiz/zip/86037ea7feb86cc201a7492e69d861efcf68d320) под именем `source.zip`. В ту же пустую папку скачайте исходные файлы [SOURCE.sha256](SOURCE.sha256) и [checks.json](checks.json). Сохраните исходные байты, включая переводы строк LF.
2. Откройте PowerShell в этой папке. Выполните `Get-FileHash -Algorithm SHA256 -LiteralPath './SOURCE.sha256','./checks.json'` и сверьте обе суммы с таблицей.
3. Выполните проверку ZIP ниже. После успешной проверки распакуйте его в пустую папку. Для восстановления истории используйте Git с указанным SHA. Сверьте дерево командой `git rev-parse '86037ea7feb86cc201a7492e69d861efcf68d320^{tree}'`. При извлечении файлов из Git автопреобразование строк может повлиять на SHA-256.

| Файл | SHA-256 |
| --- | --- |
| SOURCE.sha256 | `cd3fe605c29bffc26dee9c44a7662eb92c024b214da17ac8ef0da91449476db7` |
| checks.json | `b117b324374443aecc5b672039f6035c3dd314019a7ac5fbed76f7153a71c37e` |

Список содержит SHA-256 каждого файла проверенной ревизии, два пробела и относительный путь. Порядок задан байтами пути в UTF-8. Три файла этой справки добавлены отдельно, после проверки исходников. При повторной упаковке ZIP сравнивайте содержимое файлов.

### Сверка файлов в ZIP без распаковки

```powershell
$ErrorActionPreference = 'Stop'
Add-Type -AssemblyName System.IO.Compression.FileSystem
$sha = '86037ea7feb86cc201a7492e69d861efcf68d320'
$root = "analiz-$sha/"
$files = [Collections.Generic.Dictionary[string,string]]::new([StringComparer]::Ordinal)
foreach ($line in Get-Content -LiteralPath './SOURCE.sha256' -Encoding UTF8) {
    if ($line -cnotmatch '^([a-f0-9]{64})  (.+)$') { throw 'Неверная строка списка' }
    $files.Add($Matches[2], $Matches[1])
}
if ($files.Count -ne 809) { throw 'Неполный список' }
$zip = [IO.Compression.ZipFile]::OpenRead((Get-Item -LiteralPath './source.zip').FullName)
try {
    $size = 0L
    foreach ($entry in $zip.Entries) {
        if (-not $entry.FullName.StartsWith($root, [StringComparison]::Ordinal)) { throw 'Другая ревизия' }
        if ($entry.FullName.EndsWith('/') -and $entry.Length -eq 0) { continue }
        $key = $entry.FullName.Substring($root.Length)
        if (-not $files.ContainsKey($key)) { throw 'Лишний файл или дубликат' }
        $size += $entry.Length
        if ($size -gt 33285316) { throw 'Превышен размер' }
        $stream = $entry.Open()
        try { $hash = (Get-FileHash -Algorithm SHA256 -InputStream $stream).Hash }
        finally { $stream.Dispose() }
        if ($hash -ne $files[$key]) { throw "SHA-256 не совпал для $key" }
        [void]$files.Remove($key)
    }
    if ($files.Count -or $size -ne 33285316) { throw 'Содержимое неполное' }
    'Совпали 809 файлов, 33 285 316 байт'
} finally { $zip.Dispose() }
```

## Какие проверки прошли

| Изменение | Проверка перед слиянием | Проверка после слияния |
| --- | --- | --- |
| [#20](https://github.com/v2029944-ui/analiz/pull/20) | [№67](https://github.com/v2029944-ui/analiz/actions/runs/51937819425) прошла | [№68](https://github.com/v2029944-ui/analiz/actions/runs/51942265273) завершилась ошибкой в desktop |
| [#21](https://github.com/v2029944-ui/analiz/pull/21) | [№69](https://github.com/v2029944-ui/analiz/actions/runs/51946091860) прошла | [№70](https://github.com/v2029944-ui/analiz/actions/runs/51951002809) прошла |
| [#22](https://github.com/v2029944-ui/analiz/pull/22) | [№73](https://github.com/v2029944-ui/analiz/actions/runs/51966796612) и [PR safety](https://github.com/v2029944-ui/analiz/actions/runs/51966796629) прошли | [№74](https://github.com/v2029944-ui/analiz/actions/runs/51972308701) прошла |

В №73 проверены восемь направлений и 57 обязательных шагов, в №74 — восемь направлений и 56 шагов. В №73 дополнительно проверялась галерея. Оба раза прошёл `verify-and-build`. Дерево пробного слияния #22 совпадает с деревом итоговой ревизии. Номера запусков и заданий, а также названия проверенных шагов приведены в `checks.json`. Поле `trial` указывает на пробное слияние, `squash` — на результат слияния, `push` — на запуск после слияния. В таблице указаны итоговые кандидаты PR. До исправлений в #22 были отказы №71 и №72.

У восьми временных архивов №74 ограничен срок хранения. В `temporary_ci_artifacts` записаны размеры, SHA-256 из метаданных GitHub и сроки на момент проверки. Эти файлы не входят в архив исходников. Подпись и отдельное визуальное ревью в №73 и №74 были пропущены. Проверка SMB выполнялась на одном агенте CI. Работа двух отдельных физических компьютеров не проверялась. Выпуска приложения в рамках этой проверки не было.
