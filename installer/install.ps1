[CmdletBinding()]
param(
    [switch]$Interactive,
    [switch]$Uninstall
)

$ErrorActionPreference = "Stop"

$Repo = "pace-lang/pace"
$InstallDir = "$env:USERPROFILE\.pace"
$BinDir = "$InstallDir\bin"

if ($Uninstall) {
    Write-Host "-> Uninstalling Pace Toolchain..." -ForegroundColor Cyan
    if ($Interactive) {
        $Title = "Uninstall Pace"
        $Message = "Are you sure you want to remove $InstallDir?"
        $Choices = [System.Management.Automation.Host.ChoiceDescription[]]@(
            "&Yes",
            "&No"
        )
        $Decision = $Host.UI.PromptForChoice($Title, $Message, $Choices, 1)
        if ($Decision -ne 0) {
            Write-Host "Uninstall cancelled." -ForegroundColor Gray
            exit
        }
    }

    if (Test-Path $InstallDir) {
        Remove-Item -Recurse -Force $InstallDir
        Write-Host "✅ Pace Toolchain removed from $InstallDir" -ForegroundColor Green
    } else {
        Write-Host "Pace Toolchain is not installed at $InstallDir" -ForegroundColor Gray
    }
    Write-Host "⚠️  Note: You may need to manually remove the PATH entry from your environment variables." -ForegroundColor Yellow
    exit
}

Write-Host "✨ Installing Pace Toolchain..." -ForegroundColor Cyan

# Detect Architecture
$Arch = $env:PROCESSOR_ARCHITECTURE
$ArchName = "x86_64"
if ($Arch -eq "ARM64") {
    $ArchName = "aarch64"
} elseif ($Arch -ne "AMD64") {
    Write-Error "Unsupported architecture: $Arch"
    exit 1
}

# Fetch latest release version
Write-Host "-> Detecting latest version..." -ForegroundColor Gray
$LatestRelease = "v0.1.0"
try {
    $ApiResponse = Invoke-RestMethod -Uri "https://api.github.com/repos/$Repo/releases/latest" -UseBasicParsing
    $LatestRelease = $ApiResponse.tag_name
} catch {
    Write-Warning "Could not determine the latest release version from GitHub API. Falling back to $LatestRelease."
}

if ($Interactive) {
    $Title = "Install Pace"
    $Message = "Install Pace $LatestRelease to $InstallDir?"
    $Choices = [System.Management.Automation.Host.ChoiceDescription[]]@(
        "&Yes",
        "&No"
    )
    $Decision = $Host.UI.PromptForChoice($Title, $Message, $Choices, 0)
    if ($Decision -ne 0) {
        Write-Host "Installation cancelled." -ForegroundColor Gray
        exit
    }
}

$FileName = "pace-${LatestRelease}-windows-${ArchName}.exe"
$DownloadUrl = "https://github.com/$Repo/releases/download/$LatestRelease/$FileName"

Write-Host "-> Downloading Pace $LatestRelease for windows-$ArchName..." -ForegroundColor Gray

# Create temp dir for download
$TempDir = Join-Path $env:TEMP "pace-installer-$(New-Guid)"
New-Item -ItemType Directory -Force -Path $TempDir | Out-Null

try {
    $ExePath = Join-Path $TempDir $FileName
    $ChecksumPath = "$ExePath.sha256"

    Invoke-WebRequest -Uri $DownloadUrl -OutFile $ExePath -UseBasicParsing
    Invoke-WebRequest -Uri "$DownloadUrl.sha256" -OutFile $ChecksumPath -UseBasicParsing

    $ExpectedHash = ((Get-Content -Path $ChecksumPath -Raw).Trim() -split '\s+')[0].ToLowerInvariant()
    if ($ExpectedHash -notmatch '^[0-9a-f]{64}$') {
        throw "Invalid SHA-256 checksum format in $ChecksumPath"
    }
    $ActualHash = (Get-FileHash -Path $ExePath -Algorithm SHA256).Hash.ToLowerInvariant()
    if ($ActualHash -ne $ExpectedHash) {
        throw "SHA-256 checksum mismatch for $FileName (expected $ExpectedHash, got $ActualHash)"
    }
    Write-Host "-> Verified SHA-256 checksum." -ForegroundColor Gray

    Write-Host "-> Installing toolchain..." -ForegroundColor Gray
    if (-not (Test-Path $BinDir)) {
        New-Item -ItemType Directory -Force -Path $BinDir | Out-Null
    }

    $TargetExe = Join-Path $BinDir "pace.exe"
    $OldExe = Join-Path $BinDir "pace.exe.old"
    if (Test-Path $OldExe) {
        Remove-Item -Path $OldExe -Force -ErrorAction SilentlyContinue
    }
    if (Test-Path $TargetExe) {
        # Rename running binary aside so in-place `pace upgrade` succeeds on Windows
        Move-Item -Path $TargetExe -Destination $OldExe -Force
    }
    Move-Item -Path $ExePath -Destination $TargetExe -Force
    if (Test-Path $OldExe) {
        Remove-Item -Path $OldExe -Force -ErrorAction SilentlyContinue
    }

} catch {
    Write-Error "❌ Error during installation: $_"
    exit 1
} finally {
    # Clean up
    if (Test-Path $TempDir) {
        Remove-Item -Recurse -Force $TempDir
    }
}

Write-Host "-> Configuring PATH..." -ForegroundColor Gray
# Check if BinDir is already in User Path
$UserPath = [Environment]::GetEnvironmentVariable("Path", "User")
$BinDirPattern = [regex]::Escape($BinDir)

if ([string]::IsNullOrWhiteSpace($UserPath) -or ($UserPath -notmatch "(^|;)$BinDirPattern($|;)")) {
    $UpdatePath = $true
    if ($Interactive) {
        $Title = "Update PATH"
        $Message = "Do you want to automatically add Pace to your user PATH variable?"
        $Choices = [System.Management.Automation.Host.ChoiceDescription[]]@(
            "&Yes",
            "&No"
        )
        $Decision = $Host.UI.PromptForChoice($Title, $Message, $Choices, 0)
        if ($Decision -ne 0) {
            $UpdatePath = $false
        }
    }

    if ($UpdatePath) {
        $NewPath = if ([string]::IsNullOrWhiteSpace($UserPath)) {
            $BinDir
        } elseif ($UserPath.EndsWith(";")) {
            "$UserPath$BinDir"
        } else {
            "$UserPath;$BinDir"
        }
        [Environment]::SetEnvironmentVariable("Path", $NewPath, "User")
        # Also update current session path so it works immediately (in theory)
        $env:Path = if ([string]::IsNullOrWhiteSpace($env:Path)) {
            $BinDir
        } elseif ($env:Path.EndsWith(";")) {
            "$env:Path$BinDir"
        } else {
            "$env:Path;$BinDir"
        }
        
        Write-Host ""
        Write-Host "✅ Pace Toolchain installed successfully!" -ForegroundColor Green
        Write-Host "Please restart your PowerShell terminal for the PATH changes to take full effect." -ForegroundColor Yellow
    } else {
        Write-Host ""
        Write-Host "✅ Pace Toolchain installed successfully!" -ForegroundColor Green
        Write-Host "⚠️  You chose not to update PATH automatically." -ForegroundColor Yellow
        Write-Host "Please add the following path to your environment variables:"
        Write-Host "    $BinDir"
    }
} else {
    Write-Host ""
    Write-Host "✅ Pace Toolchain installed successfully!" -ForegroundColor Green
    Write-Host "PATH is already configured." -ForegroundColor Gray
}

# Check for C compiler
$compilerFound = $false
foreach ($cmd in @("cc", "gcc", "clang", "cl.exe")) {
    if (Get-Command $cmd -ErrorAction SilentlyContinue) {
        $compilerFound = $true
        break
    }
}

if (-not $compilerFound) {
    Write-Host ""
    Write-Host "⚠️  WARNING: A C compiler (cl.exe, gcc, or clang) was not found in your PATH." -ForegroundColor Yellow
    Write-Host "Pace requires a C compiler to link executables." -ForegroundColor Yellow
    Write-Host "Please install Visual Studio Build Tools, MSYS2, or MinGW before running Pace projects." -ForegroundColor Yellow
}

Write-Host ""
Write-Host "Try running:"
Write-Host "    pace --version" -ForegroundColor Cyan
Write-Host "    pace new hello" -ForegroundColor Cyan
