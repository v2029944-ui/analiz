# This is a real, non-CDP installation. Never run it on a developer's desktop.
$ErrorActionPreference = 'Stop'
if ($env:RUNNER_ENVIRONMENT -ne 'github-hosted' -or $env:RUNNER_OS -ne 'Windows' -or
    $env:GITHUB_ACTIONS -ne 'true' -or !$env:RUNNER_TEMP -or
    $env:GITHUB_REPOSITORY -ne 'v2029944-ui/analiz' -or $env:ANALIZ_PREVIEW_UPDATER_PUBLIC_KEY) {
    throw 'A disposable Windows hosted runner and an unsigned Preview are required'
}
Add-Type -AssemblyName UIAutomationClient,UIAutomationTypes,WindowsBase
$config = Get-Content -Raw -Encoding UTF8 tauri/src-tauri/tauri.preview.conf.json | ConvertFrom-Json
if ($config.plugins.analiz.dataModel -ne 'parts-only' -or $config.mainBinaryName -ne 'analiz-rabot-preview') {
    throw 'Unexpected Preview configuration'
}
$dir = Join-Path $env:RUNNER_TEMP 'preview-unsigned'
$setup = Join-Path $dir 'setup.exe'
$dest = Join-Path $env:RUNNER_TEMP 'preview-normal-install'
$exe = Join-Path $dest 'analiz-rabot-preview.exe'
$docs = [Environment]::GetFolderPath('MyDocuments')
$profile = Join-Path $docs 'Анализ работ 2.0 Preview AB'
$legacy = Join-Path $docs 'Анализ работ'
$db = Join-Path $profile 'reports.sqlite3'
foreach ($path in @($dest, $profile, $legacy, (Join-Path $env:LOCALAPPDATA $config.identifier), (Join-Path $env:APPDATA $config.identifier))) {
    if (Test-Path -LiteralPath $path) { throw 'Existing installation or data prevents an isolated smoke test' }
}
$hash = (Get-FileHash -LiteralPath $setup -Algorithm SHA256).Hash
$installer = Start-Process -FilePath $setup -ArgumentList "/S /D=$dest" -WindowStyle Hidden -PassThru
if (!$installer.WaitForExit(180000) -or $installer.ExitCode -ne 0 -or !(Test-Path -LiteralPath $exe)) {
    throw 'Preview installation failed'
}
python -c "import pathlib,sys; b=pathlib.Path(sys.argv[1]).read_bytes().lower(); sys.exit('Diagnostic or obsolete build') if any(x in b for x in (b'analiz_smoke_data_root',b'v2029944-ui/html-test')) else None" $exe
if ($LASTEXITCODE) { throw 'Installed executable failed isolation checks' }
$document = New-Object System.Windows.Automation.PropertyCondition ([System.Windows.Automation.AutomationElement]::ControlTypeProperty),([System.Windows.Automation.ControlType]::Document)
# Sample native updater connections on the disposable runner. No packet data,
# addresses or unrelated process information is written to the artifact.
function Test-PreviewConnections([int]$Owner) {
    $connections = @(Get-NetTCPConnection -ErrorAction Stop | Where-Object {
        $_.OwningProcess -eq $Owner -and $_.RemotePort -gt 0 -and
        ![System.Net.IPAddress]::IsLoopback([System.Net.IPAddress]::Parse($_.RemoteAddress))
    })
    return $connections.Count
}
Import-Module NetTCPIP -ErrorAction Stop
$observations = @()
foreach ($run in 1,2) {
    $app = Start-Process -FilePath $exe -WorkingDirectory $dest -PassThru
    try {
        $samples = 0
        $external = 0
        $ready = $false
        for ($i=0; $i -lt 240; $i++) {
            Start-Sleep -Milliseconds 250
            $app.Refresh()
            if ($app.HasExited) { throw "Early Preview exit on run $run" }
            $external += Test-PreviewConnections $app.Id
            $samples++
            if ($app.MainWindowHandle -eq [IntPtr]::Zero -or !(Test-Path -LiteralPath $db -PathType Leaf)) { continue }
            $window = [System.Windows.Automation.AutomationElement]::FromHandle($app.MainWindowHandle)
            if ($window.FindFirst([System.Windows.Automation.TreeScope]::Descendants, $document)) {
                $ready = $true
                break
            }
        }
        if (!$ready -or (Test-Path -LiteralPath $legacy)) { throw "Preview profile or WebView2 failure on run $run" }
        # Include the full 15-second updater check interval after UI readiness.
        $elapsed = [Diagnostics.Stopwatch]::StartNew()
        do {
            if ($app.HasExited) { throw 'Preview exited during network observation' }
            $external += Test-PreviewConnections $app.Id
            $samples++
            Start-Sleep -Milliseconds 250
        } while ($elapsed.Elapsed.TotalSeconds -lt 16)
        if ($samples -lt 8) { throw 'Insufficient TCP observations' }
        if ($external) { throw 'Unexpected outbound TCP connection from unsigned Preview' }
        $observations += @{launch=$run; samples=$samples; afterReadyMs=$elapsed.ElapsedMilliseconds; externalTcpObserved=$external}
        Write-Host "Preview launch $run native TCP observations $samples, no non-loopback connections observed"
        if (!$app.CloseMainWindow() -or !$app.WaitForExit(30000) -or $app.ExitCode -ne 0) {
            throw "Preview did not close normally on run $run"
        }
        Write-Host "Preview launch $run verified with WebView2 and isolated SQLite"
    } finally {
        if (!$app.HasExited) { Stop-Process -Id $app.Id -Force }
    }
}
if ($hash -ne (Get-FileHash -LiteralPath $setup -Algorithm SHA256).Hash) { throw 'Installer changed' }
$uninstall = Start-Process -FilePath (Join-Path $dest 'uninstall.exe') -ArgumentList "/S _?=$dest" -WindowStyle Hidden -PassThru
if (!$uninstall.WaitForExit(180000) -or $uninstall.ExitCode -ne 0 -or (Test-Path -LiteralPath $exe)) {
    throw 'Could not isolate the subsequent diagnostic installation'
}
"$hash  setup.exe" | Set-Content -Encoding ASCII (Join-Path $dir 'SHA256SUMS')
[ordered]@{
    repository=$env:GITHUB_REPOSITORY
    commit=$env:GITHUB_SHA
    run=$env:GITHUB_RUN_ID
    version=$config.version
    model=$config.plugins.analiz.dataModel
    launches=2
    nativeTcpSamples=$observations
    installerSha256=$hash
    diagnostic=$false
    signed=$false
} | ConvertTo-Json | Set-Content -Encoding UTF8 (Join-Path $dir 'verification.json')
Write-Host "Verified $env:GITHUB_SHA SHA-256 $hash"
