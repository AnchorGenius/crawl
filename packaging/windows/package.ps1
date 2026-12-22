param(
    [Parameter(Mandatory = $true)]
    [string]$RuneBin,

    [Parameter(Mandatory = $true)]
    [string]$CliBin,

    [string]$Version = "0.4.1",

    [string]$OutDir = "dist-windows"
)

$ErrorActionPreference = "Stop"

$RepoRoot = (Resolve-Path (Join-Path $PSScriptRoot "..\..")).Path
$ResolvedRune = (Resolve-Path $RuneBin).Path
$ResolvedCli = (Resolve-Path $CliBin).Path
$OutPath = if ([System.IO.Path]::IsPathRooted($OutDir)) { $OutDir } else { Join-Path $RepoRoot $OutDir }
$StageDir = Join-Path $OutPath "stage"

if (Test-Path $OutPath) {
    Remove-Item -Recurse -Force $OutPath
}
New-Item -ItemType Directory -Force -Path $StageDir | Out-Null

Copy-Item $ResolvedRune (Join-Path $StageDir "ag-crawl-rune.exe")
Copy-Item $ResolvedCli (Join-Path $StageDir "ag-crawl.exe")
Copy-Item (Join-Path $RepoRoot "clients\rune\assets\app-icon.ico") (Join-Path $StageDir "app-icon.ico")
Copy-Item (Join-Path $RepoRoot "LICENSE") (Join-Path $StageDir "LICENSE")
Copy-Item (Join-Path $RepoRoot "README.md") (Join-Path $StageDir "README.md")
$LicenseTxt = Join-Path $OutPath "LICENSE.txt"
(Get-Content -Raw (Join-Path $RepoRoot "LICENSE")) -replace "`r?`n", "`r`n" | Set-Content -NoNewline -Encoding UTF8 $LicenseTxt

# 1. Standalone double-clickable desktop executable (no extraction needed).
$StandaloneExe = Join-Path $OutPath "AnchorGenius-Crawl-$Version-x86_64.exe"
Copy-Item $ResolvedRune $StandaloneExe

# 2. Portable ZIP archive (desktop + CLI + icon + docs).
$PortableZip = Join-Path $OutPath "AnchorGenius-Crawl-$Version-x86_64-pc-windows-msvc.zip"
Compress-Archive -Path (Join-Path $StageDir "*") -DestinationPath $PortableZip

# 3. Native Windows Setup installer (.exe) built with Inno Setup 6.
$Iscc = $null
$CmdIscc = Get-Command "ISCC.exe" -ErrorAction SilentlyContinue
if ($CmdIscc) {
    $Iscc = $CmdIscc.Source
}
if (-not $Iscc) {
    foreach ($Candidate in @(
        "C:\Program Files (x86)\Inno Setup 6\ISCC.exe",
        "C:\Program Files\Inno Setup 6\ISCC.exe"
    )) {
        if (Test-Path $Candidate) {
            $Iscc = $Candidate
            break
        }
    }
}
if (-not $Iscc) {
    throw "ISCC.exe (Inno Setup 6) not found on PATH or standard install locations."
}

$IssPath = Join-Path $PSScriptRoot "installer.iss"
& $Iscc "/DAppVersion=$Version" "/DStageDir=$StageDir" "/DLicensePath=$LicenseTxt" "/DOutputDir=$OutPath" $IssPath
if ($LASTEXITCODE -ne 0) {
    throw "ISCC.exe failed with exit code $LASTEXITCODE"
}

$SetupExe = Join-Path $OutPath "AnchorGenius-Crawl-$Version-x86_64-setup.exe"
foreach ($Artifact in @($SetupExe, $StandaloneExe, $PortableZip)) {
    if (-not (Test-Path $Artifact)) {
        throw "Expected Windows release artifact missing: $Artifact"
    }
    $SizeMB = [math]::Round((Get-Item $Artifact).Length / 1MB, 2)
    Write-Host "Built: $Artifact ($SizeMB MB)"
}

Remove-Item -Recurse -Force $StageDir
Remove-Item -Force $LicenseTxt
