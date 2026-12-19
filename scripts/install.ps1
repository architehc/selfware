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
    [string]$FromArchive = $(if ($env:SELFWARE_FROM_ARCHIVE) { $env:SELFWARE_FROM_ARCHIVE } else { "" }),
    [string]$BaseUrl = $(if ($env:SELFWARE_BASE_URL) { $env:SELFWARE_BASE_URL } else { "" }),
    [string]$ApiUrl = $(if ($env:SELFWARE_API_URL) { $env:SELFWARE_API_URL } else { "https://api.github.com" }),
    [string]$Repo = $(if ($env:SELFWARE_GITHUB_REPO) { $env:SELFWARE_GITHUB_REPO } elseif ($env:SELFWARE_REPO) { $env:SELFWARE_REPO } else { "architehc/selfware" }),
    [switch]$Hotpatch,
    [switch]$DryRun,
    [switch]$NoModifyPath,
    [switch]$AllowUnverified,
    [switch]$AllowUnverifiedCosign,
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
  -Version <TAG|latest>     Release tag (e.g. v0.9.19) or 'latest'
                            (env: SELFWARE_VERSION, default: latest)
  -InstallDir <DIR>         Bundle installation directory
                            (env: SELFWARE_INSTALL_DIR, default: %LOCALAPPDATA%\selfware)
  -Sha256 <HEX>             Expected 64-char hex SHA-256 digest (highest precedence)
                            (env: SELFWARE_SHA256)
  -FromArchive <FILE>       Install offline from a pre-staged local .zip archive
                            (requires -Sha256, -ChecksumsUrl, verified cosign
                            .sig+.pem, or -AllowUnverified; env: SELFWARE_FROM_ARCHIVE)
  -ChecksumsUrl <URL>       URL to SHA256SUMS or .sha256 manifest (alias: -ChecksumUrl)
                            (env: SELFWARE_CHECKSUMS_URL)
  -BaseUrl <URL>            Direct release asset base URL (<BaseUrl>/<asset>)
                            (env: SELFWARE_BASE_URL)
  -ApiUrl <URL>             GitHub Releases API base URL
                            (env: SELFWARE_API_URL, default: https://api.github.com)
  -Hotpatch                 Install selfware-windows-x86_64-hotpatch.zip (no GGUF weights)
  -DryRun                   Print resolved architecture, asset, URLs, and paths without downloading
  -NoModifyPath             Do not add -InstallDir to User PATH
  -AllowUnverified          Allow install ONLY when no trusted checksum/signature
                            source exists (env: SELFWARE_ALLOW_UNVERIFIED=1; a
                            mismatched checksum ALWAYS fails closed)
  -AllowUnverifiedCosign    Skip cosign signature check ONLY when paired with an
                            explicit caller-pinned -Sha256 <64-hex>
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

$asset = if (-not [string]::IsNullOrWhiteSpace($FromArchive)) {
    [System.IO.Path]::GetFileName($FromArchive)
} elseif ($Hotpatch) {
    "selfware-windows-x86_64-hotpatch.zip"
} else {
    "selfware-windows-x86_64.zip"
}

$BaseUrl = $BaseUrl.TrimEnd("/")
$ApiUrl = $ApiUrl.TrimEnd("/")
$installerScriptPath = $PSCommandPath
$versionExplicit = $PSBoundParameters.ContainsKey("Version") -or (-not [string]::IsNullOrWhiteSpace($env:SELFWARE_VERSION))
$installDirExplicit = $PSBoundParameters.ContainsKey("InstallDir") -or (-not [string]::IsNullOrWhiteSpace($env:SELFWARE_INSTALL_DIR))
$apiUrlExplicit = $PSBoundParameters.ContainsKey("ApiUrl") -or (-not [string]::IsNullOrWhiteSpace($env:SELFWARE_API_URL))

if ($Repo -notmatch '^[A-Za-z0-9_.-]+/[A-Za-z0-9_.-]+$') {
    throw "Invalid GitHub repository slug '$Repo' (expected <owner>/<repo>)."
}
$cosignBin = if (-not [string]::IsNullOrWhiteSpace($env:SELFWARE_COSIGN_BIN)) { $env:SELFWARE_COSIGN_BIN } else { "cosign" }
$cosignOidcIssuer = if (-not [string]::IsNullOrWhiteSpace($env:SELFWARE_COSIGN_OIDC_ISSUER)) { $env:SELFWARE_COSIGN_OIDC_ISSUER } else { "https://token.actions.githubusercontent.com" }
$cosignIdentityRegexp = if (-not [string]::IsNullOrWhiteSpace($env:SELFWARE_COSIGN_IDENTITY_REGEXP)) {
    $env:SELFWARE_COSIGN_IDENTITY_REGEXP
} else {
    "^https://github\.com/$([regex]::Escape($Repo))/\.github/workflows/release\.yml@refs/(tags/v.+|heads/main)$"
}
$allowUnverifiedFlag = $AllowUnverified.IsPresent -or ($env:SELFWARE_ALLOW_UNVERIFIED -eq "1")
$allowUnverifiedCosignFlag = $AllowUnverifiedCosign.IsPresent -or ($env:SELFWARE_ALLOW_UNVERIFIED_COSIGN -eq "1")
$callerPinnedSha256 = $false

if (-not [string]::IsNullOrWhiteSpace($Sha256)) {
    $Sha256 = $Sha256.Trim().ToLowerInvariant()
    if (-not (Test-ValidSha256 $Sha256)) {
        throw "Invalid -Sha256 value (expected 64 hexadecimal characters): $Sha256"
    }
    $callerPinnedSha256 = $true
}

if ($allowUnverifiedCosignFlag -and (-not $callerPinnedSha256)) {
    throw "-AllowUnverifiedCosign requires an explicit caller-pinned -Sha256 <64-hex> digest."
}

if (-not [string]::IsNullOrWhiteSpace($FromArchive)) {
    $releaseBase = "local"
    $assetUrl = "file://$FromArchive"
} elseif (-not [string]::IsNullOrWhiteSpace($BaseUrl)) {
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
    } elseif (-not [string]::IsNullOrWhiteSpace($FromArchive)) {
        "local -FromArchive ($FromArchive; requires cosign .sig+.pem or -AllowUnverified)"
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
    Write-Host "  Cosign identity: $cosignIdentityRegexp"
    Write-Host "  Install dir:     $InstallDir"
    Write-Host "  Modify PATH:     $(-not $NoModifyPath)"
    return
}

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

function Format-PsQuote {
    param([AllowEmptyString()][string]$Value)
    if ([string]::IsNullOrEmpty($Value)) {
        return "''"
    }
    if ($Value -match '^[A-Za-z0-9_./:\\@=-]+$') {
        return $Value
    }
    return "'" + ($Value -replace "'", "''") + "'"
}

function Format-InstallerRerunCommand {
    param(
        [string]$Mode = "Full",
        [string]$ScriptPath,
        [string]$Repository,
        [string]$TargetVersion,
        [bool]$IsVersionExplicit,
        [string]$TargetInstallDir,
        [bool]$IsInstallDirExplicit,
        [string]$ArchiveSource,
        [string]$AssetBaseUrl,
        [string]$ReleaseApiUrl,
        [bool]$IsApiUrlExplicit,
        [string]$ManifestUrl,
        [string]$PinnedSha256,
        [bool]$IsCallerPinnedSha256,
        [bool]$IsHotpatch,
        [bool]$SkipModifyPath,
        [bool]$IsAllowUnverified,
        [bool]$IsAllowUnverifiedCosign
    )
    $parts = New-Object System.Collections.Generic.List[string]
    if ((-not [string]::IsNullOrWhiteSpace($ScriptPath)) -and (Test-Path -LiteralPath $ScriptPath -PathType Leaf)) {
        [void]$parts.Add("pwsh -NoProfile -ExecutionPolicy Bypass -File $(Format-PsQuote $ScriptPath)")
    } else {
        $remotePs1Url = if ($TargetVersion -ne "latest") {
            "https://github.com/$Repository/releases/download/$TargetVersion/install.ps1"
        } else {
            "https://github.com/$Repository/releases/latest/download/install.ps1"
        }
        [void]$parts.Add("& ([scriptblock]::Create((irm $remotePs1Url)))")
    }
    if ($IsVersionExplicit -or ($TargetVersion -ne "latest")) {
        [void]$parts.Add("-Version $(Format-PsQuote $TargetVersion)")
    }
    if (-not [string]::IsNullOrWhiteSpace($ArchiveSource)) {
        [void]$parts.Add("-FromArchive $(Format-PsQuote $ArchiveSource)")
    }
    if (-not [string]::IsNullOrWhiteSpace($AssetBaseUrl)) {
        [void]$parts.Add("-BaseUrl $(Format-PsQuote $AssetBaseUrl)")
    }
    if ($IsApiUrlExplicit) {
        [void]$parts.Add("-ApiUrl $(Format-PsQuote $ReleaseApiUrl)")
    }
    if (-not [string]::IsNullOrWhiteSpace($ManifestUrl)) {
        [void]$parts.Add("-ChecksumsUrl $(Format-PsQuote $ManifestUrl)")
    }
    if ($IsCallerPinnedSha256 -and ($Mode -ne "WithoutSha")) {
        [void]$parts.Add("-Sha256 $(Format-PsQuote $PinnedSha256)")
    }
    if ($Mode -eq "UserLocal") {
        [void]$parts.Add('-InstallDir "$env:LOCALAPPDATA\selfware\bin"')
    } elseif ($IsInstallDirExplicit) {
        [void]$parts.Add("-InstallDir $(Format-PsQuote $TargetInstallDir)")
    }
    if ($IsHotpatch) {
        [void]$parts.Add("-Hotpatch")
    }
    if ($SkipModifyPath) {
        [void]$parts.Add("-NoModifyPath")
    }
    if ($IsAllowUnverified) {
        [void]$parts.Add("-AllowUnverified")
    }
    if ($IsAllowUnverifiedCosign -and ($Mode -ne "WithoutSha")) {
        [void]$parts.Add("-AllowUnverifiedCosign")
    }
    return ($parts -join " ")
}

function Assert-InstallerPrerequisites {
    param(
        [string]$ArchiveSource,
        [string]$ManifestUrl,
        [string]$RerunCmd
    )
    $missingItems = New-Object System.Collections.Generic.List[string]
    $recoveryLines = New-Object System.Collections.Generic.List[string]

    if ([string]::IsNullOrWhiteSpace($ArchiveSource) -or (-not [string]::IsNullOrWhiteSpace($ManifestUrl))) {
        if ($null -eq (Get-Command Invoke-WebRequest -ErrorAction SilentlyContinue)) {
            [void]$missingItems.Add("Invoke-WebRequest (Microsoft.PowerShell.Utility)")
            [void]$recoveryLines.Add("  Import-Module Microsoft.PowerShell.Utility")
        }
    }

    if ($null -eq (Get-Command Get-FileHash -ErrorAction SilentlyContinue)) {
        [void]$missingItems.Add("Get-FileHash (SHA-256 cmdlet in Microsoft.PowerShell.Utility)")
        [void]$recoveryLines.Add("  Import-Module Microsoft.PowerShell.Utility")
    }

    if ($null -eq (Get-Command Expand-Archive -ErrorAction SilentlyContinue)) {
        [void]$missingItems.Add("Expand-Archive (Microsoft.PowerShell.Archive)")
        [void]$recoveryLines.Add("  Install-Module -Name Microsoft.PowerShell.Archive -Scope CurrentUser -Force; Import-Module Microsoft.PowerShell.Archive")
    }

    $zipTypeReady = $false
    try {
        if ($null -eq ("System.IO.Compression.ZipFile" -as [type])) {
            Add-Type -AssemblyName System.IO.Compression.FileSystem -ErrorAction SilentlyContinue
        }
    } catch {
        # Handled below via type check
    }
    if ($null -ne ("System.IO.Compression.ZipFile" -as [type])) {
        $zipTypeReady = $true
    }
    if (-not $zipTypeReady) {
        [void]$missingItems.Add("System.IO.Compression.ZipFile (.NET compression assembly)")
        [void]$recoveryLines.Add("  winget install --exact --id Microsoft.PowerShell")
    }

    if ($missingItems.Count -gt 0) {
        $uniqueRecovery = @($recoveryLines | Select-Object -Unique)
        $msg = @(
            "Missing required PowerShell installer prerequisite(s): $($missingItems -join ', ').",
            "No files were downloaded and no system changes were made.",
            "",
            "Install or enable the missing prerequisite(s) and re-run:",
            ($uniqueRecovery -join [Environment]::NewLine),
            "  $RerunCmd"
        ) -join [Environment]::NewLine
        throw $msg
    }
}

function Assert-InstallDirWritable {
    param(
        [string]$TargetDir,
        [string]$UserLocalCmd,
        [string]$FullCmd
    )
    if ([string]::IsNullOrWhiteSpace($TargetDir)) {
        throw "-InstallDir must not be empty."
    }

    $normTarget = $TargetDir
    while (($normTarget.Length -gt 1) -and ($normTarget -notmatch '^[A-Za-z]:[\\/]$') -and ($normTarget.EndsWith("\") -or $normTarget.EndsWith("/"))) {
        $normTarget = $normTarget.Substring(0, $normTarget.Length - 1)
    }

    $failureReason = $null
    $checkedPath = $normTarget

    if (Test-InstallEntryExists -LiteralPath $normTarget) {
        $existingTarget = Get-Item -LiteralPath $normTarget -Force -ErrorAction Stop
        if (Test-IsReparsePoint $existingTarget) {
            throw "Refusing to install into reparse point / symbolic link destination '$TargetDir'."
        }
        if (-not $existingTarget.PSIsContainer) {
            $failureReason = "'$normTarget' exists and is not a directory"
        }
    }

    if ($null -eq $failureReason) {
        $ancestor = $normTarget
        while (-not (Test-InstallEntryExists -LiteralPath $ancestor)) {
            $parent = Split-Path -Parent $ancestor
            if ([string]::IsNullOrWhiteSpace($parent) -or ($parent -eq $ancestor)) {
                $ancestor = (Get-Location).Path
                break
            }
            $ancestor = $parent
        }
        $checkedPath = $ancestor
        $ancestorItem = Get-Item -LiteralPath $ancestor -Force -ErrorAction SilentlyContinue
        if ($null -eq $ancestorItem) {
            $failureReason = "ancestor '$ancestor' does not exist"
        } elseif ((Test-IsReparsePoint $ancestorItem) -and (-not (Test-Path -LiteralPath $ancestor -PathType Container))) {
            $failureReason = "ancestor '$ancestor' is a broken reparse point / symbolic link"
        } elseif (-not $ancestorItem.PSIsContainer) {
            $failureReason = "ancestor '$ancestor' exists and is not a directory"
        } else {
            $probePath = Join-Path $ancestor (".selfware-write-probe-" + [System.Guid]::NewGuid().ToString("N"))
            try {
                $probeStream = [System.IO.FileStream]::new(
                    $probePath,
                    [System.IO.FileMode]::CreateNew,
                    [System.IO.FileAccess]::Write,
                    [System.IO.FileShare]::None,
                    1,
                    [System.IO.FileOptions]::DeleteOnClose
                )
                $probeStream.Dispose()
            } catch {
                $failureReason = "current user does not have write permission on '$checkedPath' ($($_.Exception.Message))"
            }
        }
    }

    if ($null -ne $failureReason) {
        $msg = @(
            "Install directory '$TargetDir' is not writable ($failureReason).",
            "No files were downloaded and no system changes were made.",
            "",
            "Choose one of these copyable recovery options:",
            "",
            "  1. User-local install (Recommended - no Administrator elevation required):",
            "     $UserLocalCmd",
            "",
            "  2. System-wide install from an elevated (Run as Administrator) PowerShell prompt:",
            "     $FullCmd"
        ) -join [Environment]::NewLine
        throw $msg
    }
}

function Format-MissingCosignRecoveryMessage {
    param(
        [string]$AssetName,
        [string]$CosignExecutable,
        [string]$Repository,
        [string]$TargetVersion,
        [string]$ResolvedReleaseTag,
        [string]$ObservedDigest,
        [string]$ObservedDigestSource,
        [string]$FullCmd,
        [string]$WithoutShaCmd
    )
    $releasePage = if (-not [string]::IsNullOrWhiteSpace($ResolvedReleaseTag)) {
        "https://github.com/$Repository/releases/tag/$ResolvedReleaseTag"
    } elseif ($TargetVersion -eq "latest") {
        "https://github.com/$Repository/releases/latest"
    } else {
        "https://github.com/$Repository/releases/tag/$TargetVersion"
    }

    $lines = New-Object System.Collections.Generic.List[string]
    [void]$lines.Add("Cannot cryptographically verify remote release archive '$AssetName': '$CosignExecutable' is not installed and no explicit -Sha256 <64-hex> pin was supplied.")
    [void]$lines.Add("Stopped before downloading $AssetName (0 archive bytes transferred).")
    [void]$lines.Add("")
    [void]$lines.Add("Choose one of these copyable recovery options:")
    [void]$lines.Add("")
    [void]$lines.Add("  1. Install Sigstore cosign (Recommended) and re-run:")
    [void]$lines.Add("     winget install --exact --id Sigstore.Cosign")
    [void]$lines.Add("     # Or with Scoop: scoop install cosign")
    [void]$lines.Add("     $FullCmd")
    [void]$lines.Add("")
    [void]$lines.Add("  2. Or verify the SHA-256 checksum out-of-band ($releasePage) and pin it explicitly:")
    if (-not [string]::IsNullOrWhiteSpace($ObservedDigest)) {
        $srcLabel = if (-not [string]::IsNullOrWhiteSpace($ObservedDigestSource)) { $ObservedDigestSource } else { "remote manifest" }
        [void]$lines.Add("     Observed digest from ${srcLabel}:")
        [void]$lines.Add("       $ObservedDigest (unauthenticated remote digest - verify out-of-band before pinning)")
    }
    [void]$lines.Add("     $WithoutShaCmd -Sha256 <64-hex> -AllowUnverifiedCosign")
    return ($lines -join [Environment]::NewLine)
}

$rerunFullCmd = Format-InstallerRerunCommand `
    -Mode "Full" `
    -ScriptPath $installerScriptPath `
    -Repository $Repo `
    -TargetVersion $Version `
    -IsVersionExplicit $versionExplicit `
    -TargetInstallDir $InstallDir `
    -IsInstallDirExplicit $installDirExplicit `
    -ArchiveSource $FromArchive `
    -AssetBaseUrl $BaseUrl `
    -ReleaseApiUrl $ApiUrl `
    -IsApiUrlExplicit $apiUrlExplicit `
    -ManifestUrl $ChecksumsUrl `
    -PinnedSha256 $Sha256 `
    -IsCallerPinnedSha256 $callerPinnedSha256 `
    -IsHotpatch $Hotpatch.IsPresent `
    -SkipModifyPath $NoModifyPath.IsPresent `
    -IsAllowUnverified $allowUnverifiedFlag `
    -IsAllowUnverifiedCosign $allowUnverifiedCosignFlag

$rerunUserLocalCmd = Format-InstallerRerunCommand `
    -Mode "UserLocal" `
    -ScriptPath $installerScriptPath `
    -Repository $Repo `
    -TargetVersion $Version `
    -IsVersionExplicit $versionExplicit `
    -TargetInstallDir $InstallDir `
    -IsInstallDirExplicit $installDirExplicit `
    -ArchiveSource $FromArchive `
    -AssetBaseUrl $BaseUrl `
    -ReleaseApiUrl $ApiUrl `
    -IsApiUrlExplicit $apiUrlExplicit `
    -ManifestUrl $ChecksumsUrl `
    -PinnedSha256 $Sha256 `
    -IsCallerPinnedSha256 $callerPinnedSha256 `
    -IsHotpatch $Hotpatch.IsPresent `
    -SkipModifyPath $NoModifyPath.IsPresent `
    -IsAllowUnverified $allowUnverifiedFlag `
    -IsAllowUnverifiedCosign $allowUnverifiedCosignFlag

$rerunWithoutShaCmd = Format-InstallerRerunCommand `
    -Mode "WithoutSha" `
    -ScriptPath $installerScriptPath `
    -Repository $Repo `
    -TargetVersion $Version `
    -IsVersionExplicit $versionExplicit `
    -TargetInstallDir $InstallDir `
    -IsInstallDirExplicit $installDirExplicit `
    -ArchiveSource $FromArchive `
    -AssetBaseUrl $BaseUrl `
    -ReleaseApiUrl $ApiUrl `
    -IsApiUrlExplicit $apiUrlExplicit `
    -ManifestUrl $ChecksumsUrl `
    -PinnedSha256 $Sha256 `
    -IsCallerPinnedSha256 $callerPinnedSha256 `
    -IsHotpatch $Hotpatch.IsPresent `
    -SkipModifyPath $NoModifyPath.IsPresent `
    -IsAllowUnverified $allowUnverifiedFlag `
    -IsAllowUnverifiedCosign $allowUnverifiedCosignFlag

Assert-InstallerPrerequisites -ArchiveSource $FromArchive -ManifestUrl $ChecksumsUrl -RerunCmd $rerunFullCmd
Assert-InstallDirWritable -TargetDir $InstallDir -UserLocalCmd $rerunUserLocalCmd -FullCmd $rerunFullCmd

$tmpDir = Join-Path ([System.IO.Path]::GetTempPath()) ("selfware-install-" + [System.Guid]::NewGuid().ToString("N"))
New-Item -ItemType Directory -Path $tmpDir -Force | Out-Null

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

function Assert-NoReparsePointsInTree {
    param([Parameter(Mandatory = $true)][string]$LiteralPath)
    $rootItem = Get-Item -LiteralPath $LiteralPath -Force -ErrorAction Stop
    if (Test-IsReparsePoint $rootItem) {
        throw "Refusing unsafe reparse point / symbolic link in bundle: $($rootItem.FullName)"
    }
    if ($rootItem.PSIsContainer) {
        foreach ($child in @(Get-ChildItem -LiteralPath $rootItem.FullName -Force)) {
            Assert-NoReparsePointsInTree -LiteralPath $child.FullName
        }
    }
}

function Sync-FileDurable {
    param([Parameter(Mandatory = $true)][string]$LiteralPath)
    $item = Get-Item -LiteralPath $LiteralPath -Force -ErrorAction Stop
    if ((Test-IsReparsePoint $item) -or $item.PSIsContainer) {
        return
    }
    $wasReadOnly = (($item.Attributes -band [System.IO.FileAttributes]::ReadOnly) -ne 0)
    if ($wasReadOnly) {
        $item.Attributes = $item.Attributes -band (-bnot [System.IO.FileAttributes]::ReadOnly)
    }
    $fs = [System.IO.FileStream]::new(
        $item.FullName,
        [System.IO.FileMode]::Open,
        [System.IO.FileAccess]::ReadWrite,
        [System.IO.FileShare]::ReadWrite
    )
    try {
        $fs.Flush($true)
    } finally {
        $fs.Dispose()
        if ($wasReadOnly) {
            $item.Attributes = $item.Attributes -bor [System.IO.FileAttributes]::ReadOnly
        }
    }
}

function Sync-TreeDurable {
    param([Parameter(Mandatory = $true)][string]$LiteralPath)
    if (-not (Test-InstallEntryExists -LiteralPath $LiteralPath)) {
        return
    }
    $item = Get-Item -LiteralPath $LiteralPath -Force -ErrorAction Stop
    if (Test-IsReparsePoint $item) {
        return
    }
    if ($item.PSIsContainer) {
        foreach ($child in @(Get-ChildItem -LiteralPath $item.FullName -Force)) {
            Sync-TreeDurable -LiteralPath $child.FullName
        }
    } else {
        Sync-FileDurable -LiteralPath $item.FullName
    }
}

function Copy-BackupTreeDurable {
    param(
        [Parameter(Mandatory = $true)][string]$SourcePath,
        [Parameter(Mandatory = $true)][string]$DestinationPath
    )
    $item = Get-Item -LiteralPath $SourcePath -Force -ErrorAction Stop
    if (Test-IsReparsePoint $item) {
        throw "Refusing to copy reparse point into file backup tree: $($item.FullName)"
    }
    if ($item.PSIsContainer) {
        New-Item -ItemType Directory -Path $DestinationPath -Force | Out-Null
        foreach ($child in @(Get-ChildItem -LiteralPath $item.FullName -Force)) {
            if (-not (Test-IsReparsePoint $child)) {
                Copy-BackupTreeDurable -SourcePath $child.FullName -DestinationPath (Join-Path $DestinationPath $child.Name)
            }
        }
    } else {
        $destParent = Split-Path -Parent $DestinationPath
        if ($destParent -and (-not (Test-Path -LiteralPath $destParent -PathType Container))) {
            New-Item -ItemType Directory -Path $destParent -Force | Out-Null
        }
        [System.IO.File]::Copy($item.FullName, $DestinationPath, $true)
        Sync-FileDurable -LiteralPath $DestinationPath
    }
}

try {
    if (([System.Environment]::OSVersion.Platform -eq [System.PlatformID]::Win32NT) -and ($null -eq ("SelfwareNativeMove" -as [type]))) {
        Add-Type -TypeDefinition @"
using System;
using System.Runtime.InteropServices;
public static class SelfwareNativeMove {
    public const uint MOVEFILE_REPLACE_EXISTING = 0x00000001;
    public const uint MOVEFILE_WRITE_THROUGH    = 0x00000008;
    [DllImport("kernel32.dll", SetLastError = true, CharSet = CharSet.Unicode)]
    [return: MarshalAs(UnmanagedType.Bool)]
    public static extern bool MoveFileExW(string lpExistingFileName, string lpNewFileName, uint dwFlags);
}
"@ -ErrorAction Stop
    }
} catch {
    # Fallback to [System.IO.File]::Replace / [System.IO.File]::Move when P/Invoke compilation is unavailable
}

function Replace-FileAtomicDurable {
    param(
        [Parameter(Mandatory = $true)][string]$SourcePath,
        [Parameter(Mandatory = $true)][string]$DestinationPath
    )
    Sync-FileDurable -LiteralPath $SourcePath
    if (Test-InstallEntryExists -LiteralPath $DestinationPath) {
        $destItem = Get-Item -LiteralPath $DestinationPath -Force -ErrorAction Stop
        if (Test-IsReparsePoint $destItem) {
            throw "Refusing non-atomic replacement of reparse point / symbolic link '$DestinationPath' with regular file; leaving existing entry untouched."
        }
        if ($destItem.PSIsContainer) {
            throw "Refusing non-atomic replacement of directory '$DestinationPath' with regular file; leaving existing directory untouched."
        }
        if (($destItem.Attributes -band [System.IO.FileAttributes]::ReadOnly) -ne 0) {
            $destItem.Attributes = $destItem.Attributes -band (-bnot [System.IO.FileAttributes]::ReadOnly)
        }
        if (([System.Environment]::OSVersion.Platform -eq [System.PlatformID]::Win32NT) -and ($null -ne ("SelfwareNativeMove" -as [type]))) {
            $flags = [SelfwareNativeMove]::MOVEFILE_REPLACE_EXISTING -bor [SelfwareNativeMove]::MOVEFILE_WRITE_THROUGH
            if (-not [SelfwareNativeMove]::MoveFileExW($SourcePath, $DestinationPath, $flags)) {
                $win32Err = [System.Runtime.InteropServices.Marshal]::GetLastWin32Error()
                try {
                    [System.IO.File]::Replace($SourcePath, $DestinationPath, [NullString]::Value, $true)
                } catch {
                    try {
                        [System.IO.File]::Replace($SourcePath, $DestinationPath, $null, $true)
                    } catch {
                        throw "Atomic file replacement failed for '$DestinationPath' (Win32 error $win32Err): $($_.Exception.Message)"
                    }
                }
            }
        } else {
            # On POSIX (Linux/macOS pwsh), rename(2) via File::Move(..., overwrite: true) is atomic in-place replacement;
            # .NET 8+ UnixFileSystem.ReplaceFile throws ArgumentException when PowerShell coerces $null -> "".
            [System.IO.File]::Move($SourcePath, $DestinationPath, $true)
        }
    } else {
        $destParent = Split-Path -Parent $DestinationPath
        if ($destParent -and (-not (Test-Path -LiteralPath $destParent -PathType Container))) {
            New-Item -ItemType Directory -Path $destParent -Force | Out-Null
        }
        if (([System.Environment]::OSVersion.Platform -eq [System.PlatformID]::Win32NT) -and ($null -ne ("SelfwareNativeMove" -as [type]))) {
            $flags = [SelfwareNativeMove]::MOVEFILE_REPLACE_EXISTING -bor [SelfwareNativeMove]::MOVEFILE_WRITE_THROUGH
            if (-not [SelfwareNativeMove]::MoveFileExW($SourcePath, $DestinationPath, $flags)) {
                [System.IO.File]::Move($SourcePath, $DestinationPath)
            }
        } else {
            [System.IO.File]::Move($SourcePath, $DestinationPath)
        }
    }
    Sync-FileDurable -LiteralPath $DestinationPath
}

function Assert-CompatibleInstallTree {
    param(
        [Parameter(Mandatory = $true)][System.IO.FileSystemInfo]$StagedItem,
        [Parameter(Mandatory = $true)][string]$DestinationPath
    )
    if (-not (Test-InstallEntryExists -LiteralPath $DestinationPath)) {
        return
    }
    $destItem = Get-Item -LiteralPath $DestinationPath -Force -ErrorAction Stop
    if (Test-IsReparsePoint $destItem) {
        throw "Refusing to overwrite reparse point / symbolic link '$DestinationPath'; leaving existing entry untouched."
    }
    if ($StagedItem.PSIsContainer -and (-not $destItem.PSIsContainer)) {
        throw "Refusing non-atomic replacement of regular file '$DestinationPath' with directory; leaving existing file untouched."
    }
    if ((-not $StagedItem.PSIsContainer) -and $destItem.PSIsContainer) {
        throw "Refusing non-atomic replacement of directory '$DestinationPath' with regular file; leaving existing directory untouched."
    }
    if ($StagedItem.PSIsContainer -and $destItem.PSIsContainer) {
        foreach ($child in @(Get-ChildItem -LiteralPath $StagedItem.FullName -Force)) {
            Assert-CompatibleInstallTree -StagedItem $child -DestinationPath (Join-Path $DestinationPath $child.Name)
        }
    }
}

function Install-StagedDirectoryInPlace {
    param(
        [Parameter(Mandatory = $true)][string]$StagedDir,
        [Parameter(Mandatory = $true)][string]$LiveDir,
        [Parameter(Mandatory = $true)][string]$ReferenceDir
    )
    $stalePaths = New-Object System.Collections.Generic.List[string]

    foreach ($stagedChild in @(Get-ChildItem -LiteralPath $StagedDir -Force)) {
        $liveChildPath = Join-Path $LiveDir $stagedChild.Name
        $refChildPath = Join-Path $ReferenceDir $stagedChild.Name
        if ($stagedChild.PSIsContainer) {
            if (Test-InstallEntryExists -LiteralPath $liveChildPath) {
                $existingChild = Get-Item -LiteralPath $liveChildPath -Force -ErrorAction Stop
                if (Test-IsReparsePoint $existingChild) {
                    throw "Refusing non-atomic replacement of reparse point / symbolic link '$liveChildPath' with directory; leaving existing entry untouched."
                }
                if (-not $existingChild.PSIsContainer) {
                    throw "Refusing non-atomic replacement of regular file '$liveChildPath' with directory; leaving existing file untouched."
                }
                $nestedStale = Install-StagedDirectoryInPlace -StagedDir $stagedChild.FullName -LiveDir $liveChildPath -ReferenceDir $refChildPath
                foreach ($sp in $nestedStale) {
                    [void]$stalePaths.Add($sp)
                }
            } else {
                Move-InstallEntrySafe -SourcePath $stagedChild.FullName -DestinationPath $liveChildPath
                Sync-TreeDurable -LiteralPath $liveChildPath
            }
        } else {
            Replace-FileAtomicDurable -SourcePath $stagedChild.FullName -DestinationPath $liveChildPath
        }
    }

    foreach ($liveChild in @(Get-ChildItem -LiteralPath $LiveDir -Force)) {
        $refCandidate = Join-Path $ReferenceDir $liveChild.Name
        if (-not (Test-InstallEntryExists -LiteralPath $refCandidate)) {
            [void]$stalePaths.Add($liveChild.FullName)
        }
    }
    return ,$stalePaths.ToArray()
}

function Restore-BackupEntryInPlace {
    param(
        [Parameter(Mandatory = $true)][string]$BackupPath,
        [Parameter(Mandatory = $true)][string]$RestoreTarget
    )
    $backupItem = Get-Item -LiteralPath $BackupPath -Force -ErrorAction Stop
    if (-not $backupItem.PSIsContainer) {
        Replace-FileAtomicDurable -SourcePath $backupItem.FullName -DestinationPath $RestoreTarget
        return
    }

    if (-not (Test-InstallEntryExists -LiteralPath $RestoreTarget)) {
        Move-InstallEntrySafe -SourcePath $backupItem.FullName -DestinationPath $RestoreTarget
        Sync-TreeDurable -LiteralPath $RestoreTarget
        return
    }

    $liveItem = Get-Item -LiteralPath $RestoreTarget -Force -ErrorAction Stop
    if ((Test-IsReparsePoint $liveItem) -or (-not $liveItem.PSIsContainer)) {
        throw "Refusing destructive directory rollback over non-directory or reparse point '$RestoreTarget'; preserving backup at '$BackupPath'."
    }

    $backupChildren = @(Get-ChildItem -LiteralPath $backupItem.FullName -Force)
    $expectedNames = @{}
    foreach ($child in $backupChildren) {
        $expectedNames[$child.Name] = $true
    }
    foreach ($child in $backupChildren) {
        Restore-BackupEntryInPlace -BackupPath $child.FullName -RestoreTarget (Join-Path $RestoreTarget $child.Name)
    }
    foreach ($liveChild in @(Get-ChildItem -LiteralPath $RestoreTarget -Force)) {
        if (-not $expectedNames.ContainsKey($liveChild.Name)) {
            Remove-InstallEntrySafe -LiteralPath $liveChild.FullName
        }
    }
    if (@(Get-ChildItem -LiteralPath $backupItem.FullName -Force).Count -eq 0) {
        if (($backupItem.Attributes -band [System.IO.FileAttributes]::ReadOnly) -ne 0) {
            $backupItem.Attributes = $backupItem.Attributes -band (-bnot [System.IO.FileAttributes]::ReadOnly)
        }
        [System.IO.Directory]::Delete($backupItem.FullName, $false)
    }
}

$installCommitted = $false
$copyStarted = $false
$backupDir = $null
$destStageDir = $null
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

    function Resolve-BoundedArchiveLimit {
        param(
            [string]$EnvValue,
            [int64]$HardMax
        )
        if ([string]::IsNullOrWhiteSpace($EnvValue)) {
            return $HardMax
        }
        $trimmed = $EnvValue.Trim()
        $parsed = [int64]0
        if ((-not [int64]::TryParse($trimmed, [ref]$parsed)) -or $parsed -le 0 -or $parsed -gt $HardMax) {
            return $HardMax
        }
        return $parsed
    }

    function Assert-CompressedArchiveSize {
        param(
            [string]$LiteralPath,
            [string]$Label,
            [int64]$MaxBytes
        )
        $item = Get-Item -LiteralPath $LiteralPath -Force -ErrorAction Stop
        if ($item.Length -le 0) {
            throw "Refusing empty archive '$Label' (0 bytes)."
        }
        if ($item.Length -gt $MaxBytes) {
            throw "Refusing archive '$Label': compressed archive size ($($item.Length) bytes) exceeds $MaxBytes-byte safety limit."
        }
    }

    function Assert-BoundedZipArchive {
        param(
            [string]$ArchiveFile,
            [string]$AssetLabel,
            [int64]$MaxArchiveBytes,
            [int64]$MaxUncompressedBytes,
            [int]$MaxEntries
        )
        Assert-CompressedArchiveSize -LiteralPath $ArchiveFile -Label $AssetLabel -MaxBytes $MaxArchiveBytes
        Add-Type -AssemblyName System.IO.Compression.FileSystem
        $zip = [System.IO.Compression.ZipFile]::OpenRead($ArchiveFile)
        try {
            $entryCount = $zip.Entries.Count
            if ($entryCount -le 0) {
                throw "Refusing archive '$AssetLabel': archive contains 0 entries."
            }
            if ($entryCount -gt $MaxEntries) {
                throw "Refusing archive '$AssetLabel': entry count ($entryCount) exceeds $MaxEntries-entry safety limit."
            }
            $declaredTotal = [int64]0
            $actualTotal = [int64]0
            $buffer = New-Object byte[] 65536
            foreach ($entry in $zip.Entries) {
                $rawName = $entry.FullName
                $normName = $rawName.Replace("\", "/")
                if ([string]::IsNullOrWhiteSpace($normName) -or $normName.StartsWith("/") -or ($normName.Split("/")[0] -like "*:*")) {
                    throw "Refusing archive '$AssetLabel': unsafe rooted or drive-qualified path '$rawName'."
                }
                foreach ($seg in $normName.Split("/")) {
                    if ($seg -eq "..") {
                        throw "Refusing archive '$AssetLabel': path traversal entry '$rawName' is not allowed."
                    }
                }
                $unixMode = (($entry.ExternalAttributes -shr 16) -band 0xF000)
                if ($unixMode -eq 0xA000) {
                    throw "Refusing archive '$AssetLabel': unsafe symbolic link entry '$rawName'."
                }
                if ($entry.Length -lt 0 -or $entry.Length -gt $MaxUncompressedBytes) {
                    throw "Refusing archive '$AssetLabel': uncompressed payload exceeds $MaxUncompressedBytes-byte safety limit."
                }
                $declaredTotal += $entry.Length
                if ($declaredTotal -gt $MaxUncompressedBytes) {
                    throw "Refusing archive '$AssetLabel': uncompressed payload ($declaredTotal bytes) exceeds $MaxUncompressedBytes-byte safety limit."
                }
                if (-not $normName.EndsWith("/")) {
                    $stream = $entry.Open()
                    try {
                        while ($true) {
                            $read = $stream.Read($buffer, 0, $buffer.Length)
                            if ($read -le 0) {
                                break
                            }
                            $actualTotal += $read
                            if ($actualTotal -gt $MaxUncompressedBytes) {
                                throw "Refusing archive '$AssetLabel': decompressed stream exceeds $MaxUncompressedBytes-byte safety limit."
                            }
                        }
                    } finally {
                        $stream.Dispose()
                    }
                }
            }
        } finally {
            $zip.Dispose()
        }
    }

    $maxArchiveBytes = Resolve-BoundedArchiveLimit -EnvValue $env:SELFWARE_MAX_ARCHIVE_BYTES -HardMax 536870912L
    $maxUncompressedBytes = Resolve-BoundedArchiveLimit -EnvValue $env:SELFWARE_MAX_UNCOMPRESSED_BYTES -HardMax 1610612736L
    $maxArchiveEntries = [int](Resolve-BoundedArchiveLimit -EnvValue $env:SELFWARE_MAX_ARCHIVE_ENTRIES -HardMax 256L)

    $expectedSha = $null
    $checksumSource = $null
    $callerTrustPin = $false
    $localSidecarPresent = $false
    $archivePath = Join-Path $tmpDir $asset

    if (-not [string]::IsNullOrWhiteSpace($FromArchive)) {
        if (-not (Test-InstallEntryExists -LiteralPath $FromArchive)) {
            throw "-FromArchive file does not exist or is not a regular file: $FromArchive"
        }
        $fromArchiveItem = Get-Item -LiteralPath $FromArchive -Force -ErrorAction Stop
        if (Test-IsReparsePoint $fromArchiveItem) {
            throw "Refusing reparse point / symbolic link for -FromArchive: $FromArchive"
        }
        if ($fromArchiveItem.PSIsContainer) {
            throw "-FromArchive file does not exist or is not a regular file: $FromArchive"
        }
        Assert-CompressedArchiveSize -LiteralPath $fromArchiveItem.FullName -Label $FromArchive -MaxBytes $maxArchiveBytes
        if (-not [string]::IsNullOrWhiteSpace($Sha256)) {
            $expectedSha = $Sha256
            $checksumSource = "explicit -Sha256"
            $callerTrustPin = $true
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
            $callerTrustPin = $true
        } elseif (Test-InstallEntryExists -LiteralPath "$FromArchive.sha256") {
            $localSidecarItem = Get-Item -LiteralPath "$FromArchive.sha256" -Force -ErrorAction Stop
            if (Test-IsReparsePoint $localSidecarItem) {
                throw "Refusing reparse point / symbolic link for local SHA-256 sidecar: $FromArchive.sha256"
            }
            if ($localSidecarItem.PSIsContainer) {
                throw "Local SHA-256 sidecar is not a regular file: $FromArchive.sha256"
            }
            $localSidecarPresent = $true
            $localSidecarText = Get-Content -LiteralPath "$FromArchive.sha256" -Raw -Encoding UTF8
            $expectedSha = if ($null -ne $localSidecarText) {
                Parse-ChecksumContent -Content $localSidecarText -AssetName $asset -AllowBare $true
            } else {
                $null
            }
            if (-not $expectedSha) {
                throw "Could not find a valid SHA-256 entry for '$asset' in local sidecar '$FromArchive.sha256'."
            }
            $checksumSource = "local sidecar ($FromArchive.sha256)"
        }
        [System.IO.File]::Copy($fromArchiveItem.FullName, $archivePath, $true)
    } else {
        if ([string]::IsNullOrWhiteSpace($BaseUrl)) {
            $apiInfo = Invoke-ReleaseApiLookup -ApiBaseUrl $ApiUrl -Repository $Repo -TargetVersion $Version -AssetName $asset -ExplicitBaseUrl $BaseUrl
            if ($apiInfo.Tag) { $resolvedTag = $apiInfo.Tag }
            if ($apiInfo.AssetUrl) { $assetUrl = $apiInfo.AssetUrl }
            if ($apiInfo.ReleaseBase) { $releaseBase = $apiInfo.ReleaseBase }
            if ($apiInfo.ApiDigest) { $apiDigest = $apiInfo.ApiDigest }
        }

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
            if ($allowUnverifiedFlag) {
                Write-Warning "No SHA-256 checksum source found for $asset; proceeding only because -AllowUnverified was passed."
            } else {
                throw "No SHA-256 checksum found for $asset (checked -Sha256, -ChecksumsUrl, sidecar/SHA256SUMS, and GitHub API digest). Refusing to install unverified archive; pass -Sha256 <64-hex> (or -ChecksumsUrl <URL> when cosign is installed), or -AllowUnverified."
            }
        }

        if ((-not $allowUnverifiedFlag) -and (-not $allowUnverifiedCosignFlag) -and (-not $callerPinnedSha256)) {
            $preDownloadCosignCmd = Get-Command $cosignBin -ErrorAction SilentlyContinue
            if ($null -eq $preDownloadCosignCmd) {
                throw (Format-MissingCosignRecoveryMessage `
                    -AssetName $asset `
                    -CosignExecutable $cosignBin `
                    -Repository $Repo `
                    -TargetVersion $Version `
                    -ResolvedReleaseTag $resolvedTag `
                    -ObservedDigest $expectedSha `
                    -ObservedDigestSource $checksumSource `
                    -FullCmd $rerunFullCmd `
                    -WithoutShaCmd $rerunWithoutShaCmd)
            }
        }

        Write-Host "Downloading $assetUrl..."
        Invoke-WebRequest -Uri $assetUrl -OutFile $archivePath -UseBasicParsing
        Assert-CompressedArchiveSize -LiteralPath $archivePath -Label $asset -MaxBytes $maxArchiveBytes
    }

    $actualSha = (Get-FileHash -Path $archivePath -Algorithm SHA256).Hash.ToLowerInvariant()
    if ($expectedSha) {
        if ($actualSha -ne $expectedSha) {
            throw "SHA-256 checksum mismatch for $asset (source: $checksumSource). Expected: $expectedSha, Actual: $actualSha"
        }
        Write-Host "Verified SHA-256 ($checksumSource): $actualSha"
    }

    if (-not [string]::IsNullOrWhiteSpace($FromArchive)) {
        $cosignVerified = $false
        $localSigSrc = "$FromArchive.sig"
        $localPemSrc = "$FromArchive.pem"
        if (Test-InstallEntryExists -LiteralPath $localSigSrc) {
            $localSigItem = Get-Item -LiteralPath $localSigSrc -Force -ErrorAction Stop
            if (Test-IsReparsePoint $localSigItem) {
                throw "Refusing reparse point / symbolic link for cosign signature sidecar: $localSigSrc"
            }
        }
        if (Test-InstallEntryExists -LiteralPath $localPemSrc) {
            $localPemItem = Get-Item -LiteralPath $localPemSrc -Force -ErrorAction Stop
            if (Test-IsReparsePoint $localPemItem) {
                throw "Refusing reparse point / symbolic link for cosign certificate sidecar: $localPemSrc"
            }
        }
        if ((Test-Path -LiteralPath $localSigSrc -PathType Leaf) -and (Test-Path -LiteralPath $localPemSrc -PathType Leaf)) {
            $cosignCmd = Get-Command $cosignBin -ErrorAction SilentlyContinue
            if ($allowUnverifiedCosignFlag) {
                Write-Warning "Skipping local cosign signature verification because -AllowUnverifiedCosign was paired with explicit -Sha256 ($expectedSha)."
            } elseif ($null -ne $cosignCmd) {
                $sigPath = Join-Path $tmpDir "$asset.sig"
                $pemPath = Join-Path $tmpDir "$asset.pem"
                [System.IO.File]::Copy((Get-Item -LiteralPath $localSigSrc -Force).FullName, $sigPath, $true)
                [System.IO.File]::Copy((Get-Item -LiteralPath $localPemSrc -Force).FullName, $pemPath, $true)
                if (((Get-Item -LiteralPath $sigPath).Length -le 0) -or ((Get-Item -LiteralPath $pemPath).Length -le 0)) {
                    throw "Empty local cosign signature or certificate sidecar ($localSigSrc / $localPemSrc); refusing to extract unverified archive."
                }
                $cosignArgs = @(
                    "verify-blob",
                    "--signature", $sigPath,
                    "--certificate", $pemPath,
                    "--certificate-oidc-issuer", $cosignOidcIssuer,
                    "--certificate-identity-regexp", $cosignIdentityRegexp,
                    $archivePath
                )
                $prevEap = $ErrorActionPreference
                $ErrorActionPreference = "Continue"
                try {
                    $cosignOutput = & $cosignCmd.Source @cosignArgs 2>&1
                    $cosignExit = $LASTEXITCODE
                } finally {
                    $ErrorActionPreference = $prevEap
                }
                if ($cosignExit -ne 0) {
                    throw "Cosign cryptographic signature verification failed for $asset (expected OIDC issuer '$cosignOidcIssuer', identity '$cosignIdentityRegexp'): $($cosignOutput -join ' ')"
                }
                $cosignVerified = $true
                Write-Host "Verified cosign keyless signature ($Repo)"
            }
        }

        if ((-not $callerTrustPin) -and (-not $cosignVerified)) {
            if ($allowUnverifiedFlag) {
                if ($localSidecarPresent) {
                    Write-Warning "Local sidecar ($FromArchive.sha256) matched, but -FromArchive '$asset' has no caller-pinned -Sha256/-ChecksumsUrl or verified cosign signature; proceeding unverified only because -AllowUnverified was passed."
                } else {
                    Write-Warning "Installing local -FromArchive '$asset' without SHA-256 trust pin or verified cosign signature; proceeding unverified only because -AllowUnverified was passed."
                }
            } else {
                if ($localSidecarPresent) {
                    throw "Refusing to install local archive '$FromArchive': unauthenticated local sidecar '$FromArchive.sha256' is not an independent trust root without verified cosign '$FromArchive.sig' + '$FromArchive.pem'. Pass an explicit -Sha256 <64-hex>, -ChecksumsUrl <URL>, stage valid .sig/.pem with cosign installed, or pass -AllowUnverified."
                } else {
                    throw "Refusing to install unverified local archive '$FromArchive' (-FromArchive): no -Sha256, -ChecksumsUrl, or verified cosign signature bundle ($FromArchive.sig + $FromArchive.pem) was provided. Pass -Sha256 <64-hex>, -ChecksumsUrl <URL>, or -AllowUnverified."
                }
            }
        }
    } else {
        $cosignCmd = Get-Command $cosignBin -ErrorAction SilentlyContinue
        if ($allowUnverifiedCosignFlag) {
            Write-Warning "Skipping cosign signature verification because -AllowUnverifiedCosign was paired with explicit -Sha256 ($expectedSha)."
        } elseif ($null -ne $cosignCmd) {
            $sigUrl = "$assetUrl.sig"
            $pemUrl = "$assetUrl.pem"
            $sigPath = Join-Path $tmpDir "$asset.sig"
            $pemPath = Join-Path $tmpDir "$asset.pem"
            try {
                Invoke-WebRequest -Uri $sigUrl -OutFile $sigPath -UseBasicParsing
            } catch {
                throw "Missing cosign signature bundle ($sigUrl); refusing to extract unverified release archive: $($_.Exception.Message)"
            }
            if ((-not (Test-Path -LiteralPath $sigPath -PathType Leaf)) -or ((Get-Item -LiteralPath $sigPath).Length -le 0)) {
                throw "Empty cosign signature bundle ($sigUrl); refusing to extract unverified release archive."
            }
            try {
                Invoke-WebRequest -Uri $pemUrl -OutFile $pemPath -UseBasicParsing
            } catch {
                throw "Missing cosign keyless certificate ($pemUrl); refusing to extract unverified release archive: $($_.Exception.Message)"
            }
            if ((-not (Test-Path -LiteralPath $pemPath -PathType Leaf)) -or ((Get-Item -LiteralPath $pemPath).Length -le 0)) {
                throw "Empty cosign keyless certificate ($pemUrl); refusing to extract unverified release archive."
            }
            $cosignArgs = @(
                "verify-blob",
                "--signature", $sigPath,
                "--certificate", $pemPath,
                "--certificate-oidc-issuer", $cosignOidcIssuer,
                "--certificate-identity-regexp", $cosignIdentityRegexp,
                $archivePath
            )
            $prevEap = $ErrorActionPreference
            $ErrorActionPreference = "Continue"
            try {
                $cosignOutput = & $cosignCmd.Source @cosignArgs 2>&1
                $cosignExit = $LASTEXITCODE
            } finally {
                $ErrorActionPreference = $prevEap
            }
            if ($cosignExit -ne 0) {
                throw "Cosign cryptographic signature verification failed for $asset (expected OIDC issuer '$cosignOidcIssuer', identity '$cosignIdentityRegexp'): $($cosignOutput -join ' ')"
            }
            Write-Host "Verified cosign keyless signature ($Repo)"
        } elseif ($callerPinnedSha256) {
            Write-Warning "'$cosignBin' is not installed; relying on explicit caller-pinned -Sha256 ($expectedSha). Install sigstore cosign for keyless OIDC signature verification."
        } elseif ($allowUnverifiedFlag) {
            Write-Warning "'$cosignBin' is not installed; proceeding without cosign signature verification only because -AllowUnverified was passed."
        } else {
            throw (Format-MissingCosignRecoveryMessage `
                -AssetName $asset `
                -CosignExecutable $cosignBin `
                -Repository $Repo `
                -TargetVersion $Version `
                -ResolvedReleaseTag $resolvedTag `
                -ObservedDigest $expectedSha `
                -ObservedDigestSource $checksumSource `
                -FullCmd $rerunFullCmd `
                -WithoutShaCmd $rerunWithoutShaCmd)
        }
    }

    Assert-BoundedZipArchive -ArchiveFile $archivePath -AssetLabel $asset -MaxArchiveBytes $maxArchiveBytes -MaxUncompressedBytes $maxUncompressedBytes -MaxEntries $maxArchiveEntries
    $stageDir = Join-Path $tmpDir "stage"
    New-Item -ItemType Directory -Path $stageDir -Force | Out-Null
    Expand-Archive -Path $archivePath -DestinationPath $stageDir -Force
    Assert-NoReparsePointsInTree -LiteralPath $stageDir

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

    if (Test-InstallEntryExists -LiteralPath $InstallDir) {
        $installDirItem = Get-Item -LiteralPath $InstallDir -Force -ErrorAction Stop
        if (Test-IsReparsePoint $installDirItem) {
            throw "Refusing to install into reparse point / symbolic link destination '$InstallDir'."
        }
    }
    New-Item -ItemType Directory -Path $InstallDir -Force | Out-Null
    if (-not (Test-Path -LiteralPath $InstallDir -PathType Container)) {
        throw "Install destination '$InstallDir' is not a directory."
    }

    # Stage-flush-swap transaction mirroring scripts/install.sh without an empty-path window:
    # 1. Stage all new bundle entries into .selfware-install-stage.$PID inside $InstallDir FIRST
    #    and flush every staged file stream (`Flush($true)`) while existing live paths remain untouched.
    # 2. Snapshot existing non-reparse entries into .selfware-install-backup-$PID without moving
    #    live files off their installed paths during Copy-Item.
    # 3. Atomically replace existing regular files via `[System.IO.File]::Replace` and swap
    #    pre-staged same-volume directories (`bin`, `models`) with immediate adjacent moves.
    # 4. Flush live entries, verify post-install invariants, and remove $backupDir only after commit.
    $destStageDir = Join-Path $InstallDir ".selfware-install-stage.$PID"
    if (Test-InstallEntryExists -LiteralPath $destStageDir) {
        $staleStageItem = Get-Item -LiteralPath $destStageDir -Force -ErrorAction Stop
        if (Test-IsReparsePoint $staleStageItem) {
            throw "Refusing symbolic link / reparse point at staging path '$destStageDir'."
        }
        Remove-InstallEntrySafe -LiteralPath $destStageDir
    }
    New-Item -ItemType Directory -Path $destStageDir -Force | Out-Null

    foreach ($stagedEntry in $stagedEntries) {
        Copy-Item -LiteralPath $stagedEntry.FullName -Destination (Join-Path $destStageDir $stagedEntry.Name) -Recurse -Force
    }
    Assert-NoReparsePointsInTree -LiteralPath $destStageDir
    Sync-TreeDurable -LiteralPath $destStageDir

    $backupDir = Join-Path $InstallDir ".selfware-install-backup-$PID"
    if (Test-InstallEntryExists -LiteralPath $backupDir) {
        $staleBackupItem = Get-Item -LiteralPath $backupDir -Force -ErrorAction Stop
        if (Test-IsReparsePoint $staleBackupItem) {
            throw "Refusing symbolic link / reparse point at backup path '$backupDir'."
        }
        Remove-InstallEntrySafe -LiteralPath $backupDir
    }
    New-Item -ItemType Directory -Path $backupDir -Force | Out-Null

    foreach ($stagedEntry in $stagedEntries) {
        Assert-CompatibleInstallTree -StagedItem $stagedEntry -DestinationPath (Join-Path $InstallDir $stagedEntry.Name)
    }

    foreach ($stagedEntry in $stagedEntries) {
        $entryName = $stagedEntry.Name
        $existingEntry = Join-Path $InstallDir $entryName
        if (Test-InstallEntryExists -LiteralPath $existingEntry) {
            $backupTarget = Join-Path $backupDir $entryName
            Copy-BackupTreeDurable -SourcePath $existingEntry -DestinationPath $backupTarget
        } else {
            $createdWithoutBackup += $entryName
        }
    }

    $copyStarted = $true
    $stalePathsToPrune = New-Object System.Collections.Generic.List[string]
    # Atomically swap pre-staged, flushed bundle entries preserving selfware.exe, vcruntime140.dll,
    # vcruntime140_1.dll, msvcp140.dll, bin\llama-server.exe + DLLs, and (when present) models\*.gguf
    # without moving existing live directories, files, or reparse points away before replacement.
    foreach ($stagedEntry in $stagedEntries) {
        $entryName = $stagedEntry.Name
        $destStagedPath = Join-Path $destStageDir $entryName
        $destPath = Join-Path $InstallDir $entryName

        if (-not $stagedEntry.PSIsContainer) {
            Replace-FileAtomicDurable -SourcePath $destStagedPath -DestinationPath $destPath
        } else {
            if (Test-InstallEntryExists -LiteralPath $destPath) {
                $destItem = Get-Item -LiteralPath $destPath -Force -ErrorAction Stop
                if (Test-IsReparsePoint $destItem) {
                    throw "Refusing non-atomic replacement of reparse point / symbolic link '$destPath' with directory '$entryName'; leaving existing entry untouched."
                }
                if (-not $destItem.PSIsContainer) {
                    throw "Refusing non-atomic replacement of regular file '$destPath' with directory '$entryName'; leaving existing file untouched."
                }
                $dirStale = Install-StagedDirectoryInPlace -StagedDir $destStagedPath -LiveDir $destPath -ReferenceDir $stagedEntry.FullName
                foreach ($sp in $dirStale) {
                    [void]$stalePathsToPrune.Add($sp)
                }
            } else {
                Move-InstallEntrySafe -SourcePath $destStagedPath -DestinationPath $destPath
            }
            Sync-TreeDurable -LiteralPath $destPath
        }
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
    foreach ($stagedEntry in $stagedEntries) {
        $verifyTarget = Join-Path $InstallDir $stagedEntry.Name
        if ($stagedEntry.PSIsContainer) {
            if (-not (Test-Path -LiteralPath $verifyTarget -PathType Container)) {
                throw "Post-install verification failed: missing directory '$verifyTarget'."
            }
        } else {
            if (-not (Test-Path -LiteralPath $verifyTarget -PathType Leaf)) {
                throw "Post-install verification failed: missing file '$verifyTarget'."
            }
        }
    }

    foreach ($stalePath in $stalePathsToPrune) {
        if (Test-InstallEntryExists -LiteralPath $stalePath) {
            Remove-InstallEntrySafe -LiteralPath $stalePath
        }
    }
    Remove-InstallEntrySafe -LiteralPath $destStageDir
    $destStageDir = $null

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
            $rollbackFailed = $false
            if ($copyStarted) {
                foreach ($backedUpItem in @(Get-ChildItem -LiteralPath $backupDir -Force)) {
                    $restoreTarget = Join-Path $InstallDir $backedUpItem.Name
                    try {
                        Restore-BackupEntryInPlace -BackupPath $backedUpItem.FullName -RestoreTarget $restoreTarget
                    } catch {
                        $rollbackFailed = $true
                        Write-Warning "Rollback failed for '$restoreTarget'; preserving backup inside '$backupDir': $($_.Exception.Message)"
                    }
                }
                foreach ($createdName in $createdWithoutBackup) {
                    $createdTarget = Join-Path $InstallDir $createdName
                    if (Test-InstallEntryExists -LiteralPath $createdTarget) {
                        Remove-InstallEntrySafe -LiteralPath $createdTarget
                    }
                }
            }
            if (-not $rollbackFailed) {
                Remove-InstallEntrySafe -LiteralPath $backupDir
            }
        }
        if ((-not [string]::IsNullOrWhiteSpace($destStageDir)) -and (Test-InstallEntryExists -LiteralPath $destStageDir)) {
            $stageCleanupItem = Get-Item -LiteralPath $destStageDir -Force -ErrorAction SilentlyContinue
            if (($null -ne $stageCleanupItem) -and (-not (Test-IsReparsePoint $stageCleanupItem))) {
                Remove-InstallEntrySafe -LiteralPath $destStageDir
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
