<#
.SYNOPSIS
    Day-0 binary installer for Selfware on Windows (x86_64).

.DESCRIPTION
    Downloads the Selfware release archive for Windows x86_64, verifies its
    SHA-256 digest before extracting, and preserves the full sibling bundle
    (selfware.exe, VC++ runtime DLLs, bin\llama-server.exe + DLLs, and
    models\*.gguf) inside -InstallDir so offline `selfware boot` and
    `selfware guide` work immediately.
#>
[CmdletBinding()]
param(
    [string]$Version = $(if ($env:SELFWARE_VERSION) { $env:SELFWARE_VERSION } else { "latest" }),
    [string]$InstallDir = $(if ($env:SELFWARE_INSTALL_DIR) { $env:SELFWARE_INSTALL_DIR } elseif ($env:LOCALAPPDATA) { Join-Path $env:LOCALAPPDATA "selfware" } else { Join-Path $HOME ".local\share\selfware" }),
    [Alias("ChecksumUrl")]
    [string]$ChecksumsUrl = $(if ($env:SELFWARE_CHECKSUMS_URL) { $env:SELFWARE_CHECKSUMS_URL } else { "" }),
    [string]$Sha256 = $(if ($env:SELFWARE_SHA256) { $env:SELFWARE_SHA256 } else { "" }),
    [string]$BaseUrl = $(if ($env:SELFWARE_BASE_URL) { $env:SELFWARE_BASE_URL } else { "" }),
    [string]$ApiUrl = $(if ($env:SELFWARE_API_URL) { $env:SELFWARE_API_URL } else { "https://api.github.com" }),
    [string]$Repo = $(if ($env:SELFWARE_REPO) { $env:SELFWARE_REPO } else { "architehc/selfware" }),
    [switch]$Hotpatch,
    [switch]$DryRun,
    [switch]$NoModifyPath,
    [switch]$AllowUnverified,
    [switch]$Help
)

$ErrorActionPreference = "Stop"
$ProgressPreference = "SilentlyContinue"

try {
    [Net.ServicePointManager]::SecurityProtocol = [Net.ServicePointManager]::SecurityProtocol -bor [Net.SecurityProtocolType]::Tls12
} catch {
    # Ignore on platforms where ServicePointManager TLS 1.2 is not applicable
}

function Show-Usage {
    @"
Usage: install.ps1 [OPTIONS]

Day-0 binary installer for Selfware on Windows (x86_64).
Verifies archive SHA-256 before Expand-Archive and preserves selfware.exe,
VC++ runtime DLLs (vcruntime140.dll, vcruntime140_1.dll, msvcp140.dll),
bin\llama-server.exe, and models\*.gguf inside -InstallDir.

Options:
  -Version <TAG|latest>     Release tag (e.g. v0.9.18) or 'latest'
                            (env: SELFWARE_VERSION, default: latest)
  -InstallDir <DIR>         Bundle installation directory
                            (env: SELFWARE_INSTALL_DIR, default: %LOCALAPPDATA%\selfware)
  -Sha256 <HEX>             Expected 64-char hex SHA-256 digest (highest precedence)
                            (env: SELFWARE_SHA256)
  -ChecksumsUrl <URL>       URL to SHA256SUMS or .sha256 manifest (alias: -ChecksumUrl)
                            (env: SELFWARE_CHECKSUMS_URL)
  -BaseUrl <URL>            Direct release asset base URL (<BaseUrl>/<asset>)
                            (env: SELFWARE_BASE_URL)
  -ApiUrl <URL>             GitHub Releases API base URL
                            (env: SELFWARE_API_URL, default: https://api.github.com)
  -Hotpatch                 Install selfware-windows-x86_64-hotpatch.zip (no GGUF weights)
  -DryRun                   Print resolved architecture, asset, URLs, and paths without downloading
  -NoModifyPath             Do not add -InstallDir to User PATH
  -AllowUnverified          Allow install ONLY when no checksum source exists
                            (a mismatched checksum ALWAYS fails closed)
  -Help                     Show this help message and exit
"@
}

if ($Help) {
    Show-Usage
    return
}

function Test-ValidSha256 {
    param([string]$Value)
    return ($Value -match '^[0-9a-fA-F]{64}$')
}

function Get-WebText {
    param([string]$Uri)
    $resp = Invoke-WebRequest -Uri $Uri -UseBasicParsing
    if ($resp.Content -is [byte[]]) {
        return [System.Text.Encoding]::UTF8.GetString($resp.Content).TrimStart([char]0xFEFF)
    }
    return ([string]$resp.Content).TrimStart([char]0xFEFF)
}

function Parse-ChecksumContent {
    param(
        [string]$Content,
        [string]$AssetName,
        [bool]$AllowBare = $false
    )
    $nonEmptyLines = @()
    foreach ($rawLine in ($Content -split "`r?`n")) {
        $line = $rawLine.Trim()
        if ([string]::IsNullOrWhiteSpace($line) -or $line.StartsWith("#")) {
            continue
        }
        $nonEmptyLines += $line
        if ($line -match '^([0-9a-fA-F]{64})\s+\*?(.+)$') {
            $hash = $Matches[1].ToLowerInvariant()
            $fileRef = $Matches[2].Trim()
            $baseRef = [System.IO.Path]::GetFileName($fileRef)
            if ($fileRef -eq $AssetName -or $baseRef -eq $AssetName) {
                return $hash
            }
        }
    }
    if ($AllowBare -and $nonEmptyLines.Count -eq 1 -and $nonEmptyLines[0] -match '^([0-9a-fA-F]{64})$') {
        return $Matches[1].ToLowerInvariant()
    }
    return $null
}

function Get-WindowsArch {
    try {
        $osArch = [System.Runtime.InteropServices.RuntimeInformation]::OSArchitecture.ToString()
        if (-not [string]::IsNullOrWhiteSpace($osArch)) {
            return $osArch.ToUpperInvariant()
        }
    } catch {
        # Fallback for older .NET Framework hosts
    }
    if ($env:PROCESSOR_ARCHITEW6432) {
        return $env:PROCESSOR_ARCHITEW6432.ToUpperInvariant()
    }
    if ($env:PROCESSOR_ARCHITECTURE) {
        return $env:PROCESSOR_ARCHITECTURE.ToUpperInvariant()
    }
    return "UNKNOWN"
}

$arch = Get-WindowsArch
if ($arch -notin @("X64", "AMD64")) {
    throw "Unsupported Windows architecture '$arch'. .github/workflows/release.yml currently publishes Windows x86_64 builds (selfware-windows-x86_64.zip) only; ARM64 native Windows release archives are not yet published."
}

$asset = if ($Hotpatch) {
    "selfware-windows-x86_64-hotpatch.zip"
} else {
    "selfware-windows-x86_64.zip"
}

$BaseUrl = $BaseUrl.TrimEnd("/")
$ApiUrl = $ApiUrl.TrimEnd("/")
$apiUrlExplicit = $PSBoundParameters.ContainsKey("ApiUrl") -or (-not [string]::IsNullOrWhiteSpace($env:SELFWARE_API_URL))

if (-not [string]::IsNullOrWhiteSpace($Sha256)) {
    $Sha256 = $Sha256.Trim().ToLowerInvariant()
    if (-not (Test-ValidSha256 $Sha256)) {
        throw "Invalid -Sha256 value (expected 64 hexadecimal characters): $Sha256"
    }
}

if (-not [string]::IsNullOrWhiteSpace($BaseUrl)) {
    $releaseBase = $BaseUrl
    $assetUrl = "$BaseUrl/$asset"
} elseif ($Version -eq "latest") {
    $releaseBase = "https://github.com/$Repo/releases/latest/download"
    $assetUrl = "$releaseBase/$asset"
} else {
    $releaseBase = "https://github.com/$Repo/releases/download/$Version"
    $assetUrl = "$releaseBase/$asset"
}

if ($DryRun) {
    $checksumSource = if (-not [string]::IsNullOrWhiteSpace($Sha256)) {
        "explicit -Sha256 ($Sha256)"
    } elseif (-not [string]::IsNullOrWhiteSpace($ChecksumsUrl)) {
        "explicit -ChecksumsUrl ($ChecksumsUrl)"
    } else {
        "auto ($assetUrl.sha256 -> $releaseBase/SHA256SUMS -> $ApiUrl/repos/$Repo/releases/...)"
    }

    Write-Host "Selfware Day-0 Installer (dry-run)"
    Write-Host "  OS:              windows"
    Write-Host "  Arch:            x86_64 ($arch)"
    Write-Host "  Repo:            $Repo"
    Write-Host "  Version:         $Version"
    Write-Host "  Asset:           $asset"
    Write-Host "  Download URL:    $assetUrl"
    Write-Host "  Checksum source: $checksumSource"
    Write-Host "  Install dir:     $InstallDir"
    Write-Host "  Modify PATH:     $(-not $NoModifyPath)"
    return
}

$tmpDir = Join-Path ([System.IO.Path]::GetTempPath()) ("selfware-install-" + [System.Guid]::NewGuid().ToString("N"))
New-Item -ItemType Directory -Path $tmpDir -Force | Out-Null

function Test-IsReparsePoint {
    param([System.IO.FileSystemInfo]$Item)
    if ($null -eq $Item) {
        return $false
    }
    return (($Item.Attributes -band [System.IO.FileAttributes]::ReparsePoint) -ne 0)
}

function Test-InstallEntryExists {
    param([Parameter(Mandatory = $true)][string]$LiteralPath)
    if (Test-Path -LiteralPath $LiteralPath) {
        return $true
    }
    $item = Get-Item -LiteralPath $LiteralPath -Force -ErrorAction SilentlyContinue
    return ($null -ne $item)
}

function Remove-ReparsePointLink {
    param([Parameter(Mandatory = $true)][string]$LiteralPath)
    $item = Get-Item -LiteralPath $LiteralPath -Force -ErrorAction Stop
    if (-not (Test-IsReparsePoint $item)) {
        throw "Refusing to unlink non-reparse path as reparse point: $LiteralPath"
    }
    if (($item.Attributes -band [System.IO.FileAttributes]::Directory) -ne 0) {
        try {
            [System.IO.Directory]::Delete($item.FullName, $false)
        } catch {
            [System.IO.File]::Delete($item.FullName)
        }
    } else {
        [System.IO.File]::Delete($item.FullName)
    }
}

function Remove-InstallEntrySafe {
    param([Parameter(Mandatory = $true)][string]$LiteralPath)
    if (-not (Test-InstallEntryExists -LiteralPath $LiteralPath)) {
        return
    }
    $item = Get-Item -LiteralPath $LiteralPath -Force -ErrorAction Stop
    if (Test-IsReparsePoint $item) {
        Remove-ReparsePointLink -LiteralPath $item.FullName
        return
    }
    if ($item.PSIsContainer) {
        foreach ($child in @(Get-ChildItem -LiteralPath $item.FullName -Force)) {
            Remove-InstallEntrySafe -LiteralPath $child.FullName
        }
        if (($item.Attributes -band [System.IO.FileAttributes]::ReadOnly) -ne 0) {
            $item.Attributes = $item.Attributes -band (-bnot [System.IO.FileAttributes]::ReadOnly)
        }
        [System.IO.Directory]::Delete($item.FullName, $false)
    } else {
        if (($item.Attributes -band [System.IO.FileAttributes]::ReadOnly) -ne 0) {
            $item.Attributes = $item.Attributes -band (-bnot [System.IO.FileAttributes]::ReadOnly)
        }
        [System.IO.File]::Delete($item.FullName)
    }
}

function Move-InstallEntrySafe {
    param(
        [Parameter(Mandatory = $true)][string]$SourcePath,
        [Parameter(Mandatory = $true)][string]$DestinationPath
    )
    $item = Get-Item -LiteralPath $SourcePath -Force -ErrorAction Stop
    if (Test-IsReparsePoint $item) {
        if (($item.Attributes -band [System.IO.FileAttributes]::Directory) -ne 0) {
            [System.IO.Directory]::Move($item.FullName, $DestinationPath)
        } else {
            [System.IO.File]::Move($item.FullName, $DestinationPath)
        }
        return
    }
    if ($item.PSIsContainer) {
        [System.IO.Directory]::Move($item.FullName, $DestinationPath)
    } else {
        [System.IO.File]::Move($item.FullName, $DestinationPath)
    }
}

$installCommitted = $false
$copyStarted = $false
$backupDir = $null
$createdWithoutBackup = @()

try {
    $apiDigest = $null
    $resolvedTag = $null

    function Invoke-ReleaseApiLookup {
        param(
            [string]$ApiBaseUrl,
            [string]$Repository,
            [string]$TargetVersion,
            [string]$AssetName,
            [string]$ExplicitBaseUrl
        )
        $result = @{
            Tag         = $null
            AssetUrl    = $null
            ReleaseBase = $null
            ApiDigest   = $null
        }
        $endpoint = if ($TargetVersion -eq "latest") {
            "$ApiBaseUrl/repos/$Repository/releases/latest"
        } else {
            "$ApiBaseUrl/repos/$Repository/releases/tags/$TargetVersion"
        }
        try {
            $headers = @{ "Accept" = "application/vnd.github+json"; "User-Agent" = "selfware-installer" }
            $resp = Invoke-RestMethod -Uri $endpoint -Headers $headers -UseBasicParsing
            if ($resp.tag_name) {
                $result.Tag = [string]$resp.tag_name
            }
            if ($resp.assets) {
                foreach ($item in $resp.assets) {
                    if ($item.name -eq $AssetName) {
                        if ([string]::IsNullOrWhiteSpace($ExplicitBaseUrl) -and $item.browser_download_url) {
                            $candidateUrl = [string]$item.browser_download_url
                            $result.AssetUrl = $candidateUrl
                            $lastSlash = $candidateUrl.LastIndexOf("/")
                            if ($lastSlash -gt 0) {
                                $result.ReleaseBase = $candidateUrl.Substring(0, $lastSlash)
                            }
                        }
                        if ($item.digest -and ($item.digest -match '^sha256:([0-9a-fA-F]{64})$')) {
                            $result.ApiDigest = $Matches[1].ToLowerInvariant()
                        }
                        break
                    }
                }
            }
            if ([string]::IsNullOrWhiteSpace($ExplicitBaseUrl) -and $TargetVersion -eq "latest" -and $result.Tag -and (-not $result.AssetUrl)) {
                $result.ReleaseBase = "https://github.com/$Repository/releases/download/$($result.Tag)"
                $result.AssetUrl = "$($result.ReleaseBase)/$AssetName"
            }
        } catch {
            # Handled via fail-closed checksum checks below
        }
        return $result
    }

    if ([string]::IsNullOrWhiteSpace($BaseUrl)) {
        $apiInfo = Invoke-ReleaseApiLookup -ApiBaseUrl $ApiUrl -Repository $Repo -TargetVersion $Version -AssetName $asset -ExplicitBaseUrl $BaseUrl
        if ($apiInfo.Tag) { $resolvedTag = $apiInfo.Tag }
        if ($apiInfo.AssetUrl) { $assetUrl = $apiInfo.AssetUrl }
        if ($apiInfo.ReleaseBase) { $releaseBase = $apiInfo.ReleaseBase }
        if ($apiInfo.ApiDigest) { $apiDigest = $apiInfo.ApiDigest }
    }

    $expectedSha = $null
    $checksumSource = $null

    if (-not [string]::IsNullOrWhiteSpace($Sha256)) {
        $expectedSha = $Sha256
        $checksumSource = "explicit -Sha256"
    } elseif (-not [string]::IsNullOrWhiteSpace($ChecksumsUrl)) {
        try {
            $manifestText = Get-WebText -Uri $ChecksumsUrl
        } catch {
            throw "Failed to download checksums from -ChecksumsUrl '$ChecksumsUrl': $($_.Exception.Message)"
        }
        $expectedSha = Parse-ChecksumContent -Content $manifestText -AssetName $asset -AllowBare $true
        if (-not $expectedSha) {
            throw "Could not find a valid SHA-256 entry for '$asset' in '$ChecksumsUrl'."
        }
        $checksumSource = "explicit -ChecksumsUrl ($ChecksumsUrl)"
    } else {
        # Sidecar <asset>.sha256
        try {
            $sidecarText = Get-WebText -Uri "$assetUrl.sha256"
            $expectedSha = Parse-ChecksumContent -Content $sidecarText -AssetName $asset -AllowBare $true
            if ($expectedSha) {
                $checksumSource = "sidecar ($assetUrl.sha256)"
            }
        } catch {
            # Continue to manifest fallback
        }

        # Manifest SHA256SUMS / SHA256SUMS.txt
        if (-not $expectedSha) {
            foreach ($manifestName in @("SHA256SUMS", "SHA256SUMS.txt")) {
                try {
                    $manifestText = Get-WebText -Uri "$releaseBase/$manifestName"
                    $expectedSha = Parse-ChecksumContent -Content $manifestText -AssetName $asset -AllowBare $false
                    if ($expectedSha) {
                        $checksumSource = "manifest ($releaseBase/$manifestName)"
                        break
                    }
                } catch {
                    # Try next candidate
                }
            }
        }

        # GitHub Release API assets[].digest
        if (-not $expectedSha) {
            if (-not $apiDigest -and (-not [string]::IsNullOrWhiteSpace($BaseUrl)) -and $apiUrlExplicit) {
                $apiInfo = Invoke-ReleaseApiLookup -ApiBaseUrl $ApiUrl -Repository $Repo -TargetVersion $Version -AssetName $asset -ExplicitBaseUrl $BaseUrl
                if ($apiInfo.ApiDigest) { $apiDigest = $apiInfo.ApiDigest }
            }
            if ($apiDigest) {
                $expectedSha = $apiDigest
                $checksumSource = "GitHub Releases API ($ApiUrl)"
            }
        }
    }

    if (-not $expectedSha) {
        if ($AllowUnverified) {
            Write-Warning "No SHA-256 checksum source found for $asset; proceeding only because -AllowUnverified was passed."
        } else {
            throw "No SHA-256 checksum found for $asset (checked -Sha256, -ChecksumsUrl, sidecar/SHA256SUMS, and GitHub API digest). Refusing to install unverified archive; pass -Sha256, -ChecksumsUrl, or -AllowUnverified."
        }
    }

    $archivePath = Join-Path $tmpDir $asset
    Write-Host "Downloading $assetUrl..."
    Invoke-WebRequest -Uri $assetUrl -OutFile $archivePath -UseBasicParsing

    $actualSha = (Get-FileHash -Path $archivePath -Algorithm SHA256).Hash.ToLowerInvariant()
    if ($expectedSha) {
        if ($actualSha -ne $expectedSha) {
            throw "SHA-256 checksum mismatch for $asset (source: $checksumSource). Expected: $expectedSha, Actual: $actualSha"
        }
        Write-Host "Verified SHA-256 ($checksumSource): $actualSha"
    }

    $stageDir = Join-Path $tmpDir "stage"
    New-Item -ItemType Directory -Path $stageDir -Force | Out-Null
    Expand-Archive -Path $archivePath -DestinationPath $stageDir -Force

    $stagedExe = Join-Path $stageDir "selfware.exe"
    if (-not (Test-Path -LiteralPath $stagedExe -PathType Leaf)) {
        throw "Extracted archive does not contain expected 'selfware.exe' binary at archive root."
    }

    $stagedBin = Join-Path $stageDir "bin"
    $stagedModels = Join-Path $stageDir "models"
    $hasStagedBin = Test-Path -LiteralPath $stagedBin -PathType Container
    # On -Hotpatch or whenever the staged archive has no models directory, leave
    # %InstallDir%\models completely untouched.
    $hasStagedModels = (-not $Hotpatch) -and (Test-Path -LiteralPath $stagedModels -PathType Container)

    $stagedEntries = @(
        Get-ChildItem -LiteralPath $stageDir -Force |
            Where-Object { $_.Name.ToLowerInvariant() -ne "models" -or $hasStagedModels }
    )

    New-Item -ItemType Directory -Path $InstallDir -Force | Out-Null
    if (-not (Test-Path -LiteralPath $InstallDir -PathType Container)) {
        throw "Install destination '$InstallDir' is not a directory."
    }

    # Atomic backup-and-rollback transaction mirroring scripts/install.sh:
    # move existing entries aside into .selfware-install-backup-$PID before copying
    # (handling junctions / reparse points without recursing into their targets),
    # commit only after all copies and post-copy checks succeed, and restore on error.
    $backupDir = Join-Path $InstallDir ".selfware-install-backup-$PID"
    if (Test-Path -LiteralPath $backupDir) {
        Remove-InstallEntrySafe -LiteralPath $backupDir
    }
    New-Item -ItemType Directory -Path $backupDir -Force | Out-Null

    foreach ($stagedEntry in $stagedEntries) {
        $entryName = $stagedEntry.Name
        $existingEntry = Join-Path $InstallDir $entryName
        if (Test-InstallEntryExists -LiteralPath $existingEntry) {
            $backupTarget = Join-Path $backupDir $entryName
            Move-InstallEntrySafe -SourcePath $existingEntry -DestinationPath $backupTarget
        } else {
            $createdWithoutBackup += $entryName
        }
    }

    $copyStarted = $true
    # Copy entire bundle preserving selfware.exe, vcruntime140.dll, vcruntime140_1.dll,
    # msvcp140.dll, bin\llama-server.exe + DLLs, and (when present) models\*.gguf together.
    foreach ($stagedEntry in $stagedEntries) {
        Copy-Item -LiteralPath $stagedEntry.FullName -Destination $InstallDir -Recurse -Force
    }

    $installedExe = Join-Path $InstallDir "selfware.exe"
    if (-not (Test-Path -LiteralPath $installedExe -PathType Leaf)) {
        throw "Post-install verification failed: missing '$installedExe'."
    }
    if ($hasStagedBin) {
        $installedBin = Join-Path $InstallDir "bin"
        if (-not (Test-Path -LiteralPath $installedBin -PathType Container)) {
            throw "Post-install verification failed: missing '$installedBin'."
        }
        $stagedLlama = Join-Path $stagedBin "llama-server.exe"
        if ((Test-Path -LiteralPath $stagedLlama -PathType Leaf) -and (-not (Test-Path -LiteralPath (Join-Path $installedBin "llama-server.exe") -PathType Leaf))) {
            throw "Post-install verification failed: missing 'bin\llama-server.exe' under '$InstallDir'."
        }
    }
    if ($hasStagedModels) {
        $installedModels = Join-Path $InstallDir "models"
        if (-not (Test-Path -LiteralPath $installedModels -PathType Container)) {
            throw "Post-install verification failed: missing '$installedModels'."
        }
    }

    $resolvedInstallDir = (Resolve-Path -LiteralPath $InstallDir).Path
    $pathUpdated = $false
    if (-not $NoModifyPath) {
        $userPath = [Environment]::GetEnvironmentVariable("Path", "User")
        $entries = @()
        if ($userPath) {
            $entries = @($userPath -split ";" | Where-Object { -not [string]::IsNullOrWhiteSpace($_) })
        }
        $normalizedTarget = $resolvedInstallDir.TrimEnd("\").ToLowerInvariant()
        $alreadyPresent = $false
        foreach ($entry in $entries) {
            if ($entry.TrimEnd("\").ToLowerInvariant() -eq $normalizedTarget) {
                $alreadyPresent = $true
                break
            }
        }
        if (-not $alreadyPresent) {
            $newEntries = @($entries + $resolvedInstallDir)
            [Environment]::SetEnvironmentVariable("Path", ($newEntries -join ";"), "User")
            $pathUpdated = $true
        }
        $sessionEntries = @($env:Path -split ";" | Where-Object { -not [string]::IsNullOrWhiteSpace($_) })
        $inSession = $false
        foreach ($entry in $sessionEntries) {
            if ($entry.TrimEnd("\").ToLowerInvariant() -eq $normalizedTarget) {
                $inSession = $true
                break
            }
        }
        if (-not $inSession) {
            $env:Path = "$resolvedInstallDir;$env:Path"
        }
    }

    $installCommitted = $true
    Remove-InstallEntrySafe -LiteralPath $backupDir
    $backupDir = $null

    if ($installCommitted) {
        Write-Host ""
        Write-Host "Installed Selfware bundle to: $resolvedInstallDir"
        if ($pathUpdated) {
            Write-Host "Added $resolvedInstallDir to your User PATH (open a new terminal if needed)."
        } elseif ($NoModifyPath) {
            Write-Host "Note: -NoModifyPath was set. Add $resolvedInstallDir to PATH to invoke selfware.exe directly:"
            Write-Host "  `$env:Path = `"$resolvedInstallDir;`$env:Path`""
        }

        Write-Host ""
        Write-Host "Next steps:"
        Write-Host "  selfware.exe --version"
        Write-Host "  selfware.exe boot --auto --guide"
        Write-Host "  selfware.exe guide --models"
        Write-Host "  selfware.exe doctor"
    }
} catch {
    throw
} finally {
    try {
        if ((-not $installCommitted) -and (-not [string]::IsNullOrWhiteSpace($backupDir)) -and (Test-Path -LiteralPath $backupDir)) {
            foreach ($backedUpItem in @(Get-ChildItem -LiteralPath $backupDir -Force)) {
                $restoreTarget = Join-Path $InstallDir $backedUpItem.Name
                if (Test-InstallEntryExists -LiteralPath $restoreTarget) {
                    Remove-InstallEntrySafe -LiteralPath $restoreTarget
                }
                Move-InstallEntrySafe -SourcePath $backedUpItem.FullName -DestinationPath $restoreTarget
            }
            if ($copyStarted) {
                foreach ($createdName in $createdWithoutBackup) {
                    $createdTarget = Join-Path $InstallDir $createdName
                    if (Test-InstallEntryExists -LiteralPath $createdTarget) {
                        Remove-InstallEntrySafe -LiteralPath $createdTarget
                    }
                }
            }
            if (@(Get-ChildItem -LiteralPath $backupDir -Force).Count -eq 0) {
                Remove-InstallEntrySafe -LiteralPath $backupDir
            }
        }
    } finally {
        if (Test-Path -LiteralPath $tmpDir) {
            try {
                Remove-InstallEntrySafe -LiteralPath $tmpDir
            } catch {
                # Best-effort temporary directory cleanup
            }
        }
    }
}
