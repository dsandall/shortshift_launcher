# shortshift installer for Windows: downloads shortshift.exe, checks its sha256 and starts it.
#
#   irm https://github.com/dsandall/shortshift_launcher/releases/latest/download/install.ps1 | iex
#
# A file a browser downloads carries the "from the internet" mark, so Windows SmartScreen
# stops the unsigned exe ("Windows protected your PC"). A file fetched here has no mark,
# so the installer window opens straight away. It is the same shortshift.exe as the
# download button; the installer copies itself to %LOCALAPPDATA%\Programs\shortshift.
# SHORTSHIFT_VERSION=vX.Y.Z picks an older release; SHORTSHIFT_RELEASE_URL another site.
# Runs under `iex` in the caller's session: no `exit` (it would close their window).
& {
    $ErrorActionPreference = 'Stop'
    $ProgressPreference = 'SilentlyContinue'   # Windows PowerShell's progress bar slows downloads ~10x
    [Net.ServicePointManager]::SecurityProtocol = [Net.ServicePointManager]::SecurityProtocol -bor [Net.SecurityProtocolType]::Tls12

    $ver = if ($env:SHORTSHIFT_VERSION) { $env:SHORTSHIFT_VERSION } else { 'latest' }
    if ($env:SHORTSHIFT_RELEASE_URL) {
        $url = "$($env:SHORTSHIFT_RELEASE_URL.TrimEnd('/'))/$ver/shortshift.exe"
    } else {
        $releases = 'https://github.com/dsandall/shortshift_launcher/releases'
        if ($ver -eq 'latest') { $url = "$releases/latest/download/shortshift.exe" }
        else {
            if (-not $ver.StartsWith('v')) { $ver = "v$ver" }
            $url = "$releases/download/$ver/shortshift.exe"
        }
    }
    $dir = Join-Path $env:TEMP "shortshift-install"
    $exe = Join-Path $dir 'shortshift.exe'

    try {
        New-Item -ItemType Directory -Force -Path $dir | Out-Null
        Write-Host "==> Downloading $url"
        Invoke-WebRequest -UseBasicParsing -Uri $url -OutFile $exe
        # to a file: the site serves .sha256 as binary, which Windows PowerShell returns as bytes
        Invoke-WebRequest -UseBasicParsing -Uri "$url.sha256" -OutFile "$exe.sha256"
        $want = ((Get-Content -Raw "$exe.sha256") -split '\s+')[0].ToLower()
        $got = (Get-FileHash -Algorithm SHA256 -Path $exe).Hash.ToLower()
        if ($want -ne $got) {
            Remove-Item -Force $exe
            Write-Host "!!  The download is damaged (sha256 $got, expected $want). Run the command again." -ForegroundColor Yellow
            return
        }
        Write-Host '==> Starting the installer: click Install in its window.'
        # its own process and console, so it opens the installer window even when shortshift
        # is already set up (typed in this terminal, it would print the command's help)
        Start-Process -FilePath $exe
    } catch {
        Write-Host "!!  $($_.Exception.Message)" -ForegroundColor Yellow
        Write-Host "    Download it by hand instead: $url" -ForegroundColor Yellow
    }
}
