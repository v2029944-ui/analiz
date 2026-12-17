# Run from the repository root after npm ci and Playwright browser setup.
param(
    [Parameter(Mandatory=$true)][string]$OutputDirectory,
    [string]$Python = 'python'
)
$ErrorActionPreference = 'Stop'
$env:PYTHONUTF8 = '1'
$env:PYTHONDONTWRITEBYTECODE = '1'
if ($env:PYTHONOPTIMIZE) { throw 'Python assertions must be enabled' }
if (Test-Path -LiteralPath $OutputDirectory) { throw 'Use a new output directory per run' }
New-Item -ItemType Directory -Path $OutputDirectory | Out-Null
$lcov = Join-Path (Resolve-Path -LiteralPath $OutputDirectory).Path 'node.lcov'

function Invoke-QualityCommand([string]$Program, [string[]]$Arguments) {
    & $Program @Arguments
    if ($LASTEXITCODE -ne 0) { throw "$Program $Arguments failed ($LASTEXITCODE)" }
}

Invoke-QualityCommand npm.cmd @('--prefix', 'tauri', 'run', 'check:ipc')
Invoke-QualityCommand npm.cmd @('--prefix', 'tauri', 'run', 'prepare:frontend')
Invoke-QualityCommand npm.cmd @('--prefix', 'tauri', 'run', 'check:knip')
Invoke-QualityCommand node @(
    '--experimental-test-coverage', '--test', '--test-reporter=spec',
    '--test-reporter-destination=stdout', '--test-reporter=lcov',
    "--test-reporter-destination=$lcov", 'tauri/tests/*.test.cjs',
    'tests/test_*.cjs', '.github/scripts/pr-safety.test.cjs'
)
if (!(Select-String -LiteralPath $lcov -Pattern '^SF:' -Quiet)) { throw 'No Node coverage' }

# The F-32 scripts contain standalone scenarios, not unittest cases.
Get-Command pdftotext -ErrorAction Stop | Out-Null
foreach ($suite in 'test_period_dynamics_browser', 'test_period_print_scope_browser',
                   'test_workspace_browser', 'test_quality') {
    Invoke-QualityCommand $Python @('-m', 'unittest', 'discover', '-s', 'tauri/tests', '-p', "$suite.py", '-v')
}
foreach ($suite in 'test_f32_source_browser', 'test_f32_daily_summary_browser') {
    Invoke-QualityCommand $Python @("tauri/tests/$suite.py")
}
