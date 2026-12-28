#Requires -Version 5.1
# Run the workspace tests that need no lab, without linking the suites that do.
# Each integration test file links its own executable with the Matrix SDK. Files where every
# test is ignored are still checked by `cargo clippy --all-targets`.
[CmdletBinding()]
param()
$ErrorActionPreference = 'Stop'
Push-Location (Split-Path -Parent $PSScriptRoot)
try {
    $suites = @(Get-ChildItem -Path 'crates/*/tests/*.rs', 'apps/*/tests/*.rs', 'xtask*/tests/*.rs' | Where-Object {
        $code = [IO.File]::ReadAllText($_.FullName)
        $tests = [regex]::Matches($code, '(?m)^\s*#\[(?:\w+::)*test\b').Count
        $ignored = [regex]::Matches($code, '(?m)^\s*#\[ignore\b').Count
        # Keep files without a plain #[test], such as those that generate tests with a macro.
        $tests -eq 0 -or $tests -gt $ignored
    } | ForEach-Object { $_.BaseName } | Sort-Object -Unique)
    if (!$suites) { throw 'No integration tests found' }
    Write-Host "Integration tests: $($suites -join ', ')"
    $selected = $suites | ForEach-Object { '--test'; $_ }
    cargo --config .github/ci.toml test --locked --workspace --lib --bins @selected
    if ($LASTEXITCODE) { throw 'Tests failed' }
    cargo --config .github/ci.toml test --locked --workspace --doc
    if ($LASTEXITCODE) { throw 'Documentation tests failed' }
}
finally {
    Pop-Location
}
