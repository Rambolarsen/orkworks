[CmdletBinding()]
param(
    [ValidateSet('all', 'rust', 'desktop', 'docs')]
    [string]$Surface = 'all',
    [string]$NodeDirectory,
    [string]$GitBinDirectory = (Join-Path $env:ProgramFiles 'Git\bin'),
    [string]$PythonDirectory,
    [string]$PnpmDirectory,
    [switch]$PrepareDependencies,
    [switch]$PrerequisitesOnly
)

$ErrorActionPreference = 'Stop'
$repoRoot = Split-Path -Parent $PSScriptRoot
$originalPath = $env:Path
$shimDirectory = $null
$exitCode = 1

function Set-VerificationPath {
    $directories = @($GitBinDirectory, $PnpmDirectory, $NodeDirectory, $PythonDirectory) |
        Where-Object { $_ } |
        ForEach-Object { (Resolve-Path -LiteralPath $_).Path }
    $env:Path = (@($directories) + @($originalPath)) -join [IO.Path]::PathSeparator
}

function Get-ManagedNodeDirectory {
    param([string]$Root, [string]$Major, [string]$Versions, [string]$Prefix, [string]$Bin)

    if ($Root -notmatch '^[A-Za-z]:[\\/][^;]*$') { return }
    if (![IO.Directory]::Exists($Root)) { return }
    if ($Versions) { $Root = Join-Path $Root $Versions }
    Get-ChildItem -LiteralPath $Root -Directory -ErrorAction SilentlyContinue |
        Where-Object { $_.Name -match "^$Prefix$Major\.\d{1,9}\.\d{1,9}$" } |
        Sort-Object { [version]$_.Name.Substring($Prefix.Length) } -Descending |
        ForEach-Object {
            if ($Bin) { Join-Path $_.FullName $Bin } else { $_.FullName }
        }
}

function Find-NodeDirectory {
    param([string]$Major)

    # Inspect version resources instead of executing every node.exe on PATH.
    $candidates = @(
        $originalPath -split ';'
        Get-ManagedNodeDirectory -Root $env:NVM_HOME -Major $Major -Prefix 'v'
        Get-ManagedNodeDirectory -Root $env:FNM_DIR -Major $Major -Versions 'node-versions' -Prefix 'v' -Bin 'installation'
        Get-ManagedNodeDirectory -Root $env:VOLTA_HOME -Major $Major -Versions 'tools\image\node'
    )
    foreach ($directory in $candidates) {
        $directory = $directory.Trim('"')
        if ($directory -notmatch '^[A-Za-z]:[\\/]') { continue }
        $candidate = Get-Item -LiteralPath "$directory\node.exe" -ErrorAction SilentlyContinue
        if ($candidate -and $candidate.VersionInfo.ProductMajorPart -eq $Major) {
            return $candidate.DirectoryName
        }
    }
}

function Invoke-CheckedBash {
    param([string[]]$Arguments)
    & $bash @Arguments
    if ($LASTEXITCODE -ne 0) {
        throw "Git Bash command failed (exit $LASTEXITCODE): $($Arguments -join ' ')"
    }
}

function Prepare-Surface {
    param([string]$Directory, [switch]$RebuildHostAddon)
    Push-Location (Join-Path $repoRoot $Directory)
    try {
        $manifest = Get-Content -Raw package.json | ConvertFrom-Json
        if ($manifest.packageManager -notmatch '^pnpm@([^+\s]+)(?:\+[^\s]+)?$') {
            throw "Expected a pinned pnpm version in $Directory/package.json."
        }
        $expectedPnpm = $Matches[1]
        $actualPnpm = & $bash -c 'pnpm --version'
        if ($LASTEXITCODE -ne 0 -or ([string]($actualPnpm | Select-Object -Last 1)).Trim() -ne $expectedPnpm) {
            throw "pnpm $expectedPnpm is required by $Directory/package.json. Select the pinned pnpm installation before preparing dependencies."
        }
        Invoke-CheckedBash -Arguments @('-c', 'pnpm install --frozen-lockfile')
        if ($RebuildHostAddon) {
            Invoke-CheckedBash -Arguments @('-c', 'pnpm rebuild fs-ext')
        }
    }
    finally {
        Pop-Location
    }
}

Push-Location $repoRoot
try {
    $bash = Join-Path $GitBinDirectory 'bash.exe'
    $git = Join-Path $GitBinDirectory 'git.exe'
    if (!(Test-Path -LiteralPath $bash -PathType Leaf) -or !(Test-Path -LiteralPath $git -PathType Leaf)) {
        throw 'Git for Windows is required. Specify its bin directory with -GitBinDirectory.'
    }
    $bash = (Resolve-Path -LiteralPath $bash).Path

    Set-VerificationPath

    $expectedNode = (Get-Content -Raw .nvmrc).Trim()
    if ($expectedNode -notmatch '^\d+$') {
        throw 'Expected a Node major version in .nvmrc.'
    }
    if ($NodeDirectory) {
        $node = Join-Path (Resolve-Path -LiteralPath $NodeDirectory).Path 'node.exe'
        if (!(Test-Path -LiteralPath $node -PathType Leaf)) {
            throw 'The supplied -NodeDirectory must contain node.exe.'
        }
    }
    $actualNode = & $bash -c 'node --version'
    if (!$NodeDirectory -and ($LASTEXITCODE -ne 0 -or $actualNode -notmatch "^v$expectedNode\.")) {
        $NodeDirectory = Find-NodeDirectory -Major $expectedNode
        if ($NodeDirectory) {
            $node = Join-Path $NodeDirectory 'node.exe'
            Set-VerificationPath
            $actualNode = & $bash -c 'node --version'
        }
    }
    if ($LASTEXITCODE -ne 0 -or $actualNode -notmatch "^v$expectedNode\.") {
        throw "Node $expectedNode is required by .nvmrc; Git Bash found '$actualNode'. Specify a compatible installation with -NodeDirectory."
    }

    $actualNodePath = & $bash -c 'node -p process.execPath'
    if ($LASTEXITCODE -ne 0 -or !$actualNodePath) {
        throw 'Cannot determine the Node executable used by Git Bash.'
    }
    if ($NodeDirectory -and [IO.Path]::GetFullPath([string]$actualNodePath) -ine [IO.Path]::GetFullPath($node)) {
        throw "Git Bash resolved a different Node executable than '$node'. Check the selected tool directories for conflicting executables."
    }
    Write-Host "[verify-windows] Node $actualNode ($actualNodePath)"
    if ($PythonDirectory) {
        $python = Join-Path $PythonDirectory 'python.exe'
        if (!(Test-Path -LiteralPath $python -PathType Leaf)) {
            throw 'The supplied -PythonDirectory must contain python.exe.'
        }
        $actualPythonPath = & $bash -c "python -c 'import sys; print(sys.executable)'"
        if ($LASTEXITCODE -ne 0 -or !$actualPythonPath -or
            [IO.Path]::GetFullPath([string]$actualPythonPath) -ine [IO.Path]::GetFullPath($python)) {
            throw 'Git Bash resolved a different Python executable than -PythonDirectory. Check the selected tool directories for conflicting executables.'
        }
    }

    if ($Surface -in @('all', 'rust')) {
        # The Rust reporter fixtures invoke python3. A temporary Bash wrapper
        # uses the selected Windows python.exe without changing system aliases.
        $shimDirectory = Join-Path ([IO.Path]::GetTempPath()) ("orkworks-verify-" + [Guid]::NewGuid())
        [IO.Directory]::CreateDirectory($shimDirectory) | Out-Null
        [IO.File]::WriteAllText((Join-Path $shimDirectory 'python3'), "#!/bin/sh`nexec python `"`$@`"`n", [Text.Encoding]::ASCII)
        $env:Path = $shimDirectory + [IO.Path]::PathSeparator + $env:Path
    }

    if ($PrepareDependencies) {
        if ($Surface -in @('all', 'desktop', 'rust')) {
            Prepare-Surface -Directory 'apps/desktop' -RebuildHostAddon
        }
        if ($Surface -in @('all', 'docs')) {
            Prepare-Surface -Directory 'docs'
        }
        Invoke-CheckedBash -Arguments @('-c', 'node scripts/sync-repo-skills.mjs')
    }

    $verifyArguments = @('scripts/verify-repo.sh')
    if ($Surface -ne 'all') {
        $verifyArguments += "--$Surface"
    }
    if ($PrerequisitesOnly) {
        $verifyArguments += '--prerequisites-only'
    }
    # Windows PowerShell 5.1 treats redirected Cargo progress on stderr as
    # errors. Let Bash finish and use its exit status, keeping setup strict.
    & {
        $ErrorActionPreference = 'Continue'
        & $bash @verifyArguments
    }
    $exitCode = $LASTEXITCODE
}
catch {
    [Console]::Error.WriteLine("[verify-windows] $($_.Exception.Message)")
}
finally {
    $env:Path = $originalPath
    Pop-Location
    if ($shimDirectory) {
        Remove-Item -LiteralPath (Join-Path $shimDirectory 'python3') -ErrorAction SilentlyContinue
        Remove-Item -LiteralPath $shimDirectory -ErrorAction SilentlyContinue
    }
}
exit $exitCode
