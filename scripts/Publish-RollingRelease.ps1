param([string]$Repository, [string]$Commit, [string]$Version, [string]$Executable)

function Invoke-ReleaseApi($Method, $Endpoint, [hashtable]$Fields, [string]$Upload, [string]$Filter) {
    $ghArguments = @('api', '--method', $Method, $Endpoint)
    if ($Filter) { $ghArguments += @('--paginate', '--jq', $Filter) }
    if ($Upload) {
        $ghArguments += @('--header', 'Content-Type: application/octet-stream', '--input', $Upload)
    }
    foreach ($key in $Fields.Keys) {
        $value = $Fields[$key]
        if ($value -is [bool]) {
            $ghArguments += @('-F', "$key=$($value.ToString().ToLowerInvariant())")
        } else {
            $ghArguments += @('-f', "$key=$value")
        }
    }
    $json = & gh @ghArguments
    if ($LASTEXITCODE -ne 0) { throw "GitHub API $Method $Endpoint failed with exit code $LASTEXITCODE" }
    if ($json) { $json | ConvertFrom-Json }
}

function Publish-RollingRelease($Repository, $Commit, $Version, $Executable) {
    if ($Commit -cnotmatch '^[a-f0-9]{40}$' -or $Version -notmatch '^\d{4}\.\d{2}\.\d{2}\.\d+$') {
        throw 'Expected the build commit and Moscow release version'
    }
    $repo = "repos/$Repository"
    $releases = "$repo/releases"
    $name = 'MPEI-Lite-Win.exe'
    $backupName = 'MPEI-Lite-Win-previous.exe'
    $pendingName = "MPEI-Lite-Win-pending-$Version.exe"

    function Rename-Asset($asset, $assetName) {
        Invoke-ReleaseApi PATCH "$releases/assets/$($asset.id)" @{ name = $assetName; label = $asset.label } | Out-Null
    }
    function Remove-Asset($asset) {
        Invoke-ReleaseApi DELETE "$releases/assets/$($asset.id)" | Out-Null
    }
    function Test-AssetIdentity($asset) {
        $asset.state -eq 'uploaded' -and
            $asset.label -cmatch '^[a-f0-9]{40} \d{4}\.\d{2}\.\d{2}\.\d+ (sha256:[a-f0-9]{64})$' -and
            $asset.digest -ceq $Matches[1]
    }
    function Complete-Publication($asset, [bool]$rename) {
        if (!(Test-AssetIdentity $asset)) { throw 'Cannot recover an asset without its verified build identity' }
        $assetCommit, $assetVersion, $assetDigest = $asset.label.Split(' ')
        $tag = Invoke-ReleaseApi GET "$repo/git/matching-refs/tags/latest" |
            Where-Object ref -eq 'refs/tags/latest'
        if (!$tag) {
            Invoke-ReleaseApi POST "$repo/git/refs" @{ ref = 'refs/tags/latest'; sha = $assetCommit } | Out-Null
        } elseif ($tag.object.type -ne 'commit' -or $tag.object.sha -ne $assetCommit) {
            Invoke-ReleaseApi PATCH "$repo/git/refs/tags/latest" @{ sha = $assetCommit; force = $true } | Out-Null
        }
        $tag = Invoke-ReleaseApi GET "$repo/git/matching-refs/tags/latest" |
            Where-Object ref -eq 'refs/tags/latest'
        if ($tag.object.type -ne 'commit' -or $tag.object.sha -ne $assetCommit) { throw 'Latest tag verification failed' }

        $metadata = @{
            name = 'MPEI Lite Win'
            body = "Standalone Windows x64 build for manual installation.`n`nVersion: $assetVersion`nCommit: $assetCommit`nDigest: $assetDigest"
            draft = $false
            make_latest = 'true'
        }
        # A draft can be published with its final asset already named. For an existing
        # release, install the canonical asset only after the tag and metadata agree.
        if ($rename -and $release.draft) { Rename-Asset $asset $name }
        $updated = Invoke-ReleaseApi PATCH $releasePath $metadata
        if ($updated.tag_name -ne 'latest' -or $updated.draft -or $updated.body -ne $metadata.body) {
            throw 'Latest release metadata verification failed'
        }
        if ($rename -and !$release.draft) { Rename-Asset $asset $name }
        $release.draft = $false
    }

    $head = Invoke-ReleaseApi GET "$repo/git/ref/heads/main"
    if ($head.object.sha -ne $Commit) { Write-Output 'A newer revision is on main.'; return }
    $file = (Resolve-Path -LiteralPath $Executable).Path
    $digest = 'sha256:' + (Get-FileHash -LiteralPath $file).Hash.ToLowerInvariant()
    $build = "$Commit $Version $digest"

    $release = Invoke-ReleaseApi GET "${releases}?per_page=100" -Filter '.[] | select(.tag_name == "latest")'
    if (!$release) {
        $release = Invoke-ReleaseApi POST $releases @{ tag_name = 'latest'; target_commitish = $Commit; draft = $true }
    }
    $releasePath = "$releases/$($release.id)"
    $assets = Invoke-ReleaseApi GET "$releasePath/assets"
    $current = $assets | Where-Object name -eq $name
    $backup = $assets | Where-Object name -eq $backupName
    $pending = $assets | Where-Object name -eq $pendingName
    $olderPending = $assets | Where-Object {
        $_.name -like 'MPEI-Lite-Win-pending*.exe' -and $_.name -ne $pendingName
    }

    if ($current.label -eq $build -and (Test-AssetIdentity $current)) {
        if ($release.draft) { Complete-Publication $current $false }
        if ($backup) { Remove-Asset $backup }
        if ($pending) { Remove-Asset $pending }
    } else {
        # Keep older staged and backup assets until the current main build is ready.
        # A newer workflow may lack permission to move a ref to an older build.
        if ($pending.label -ne $build -or !(Test-AssetIdentity $pending)) {
            if ($pending) { Remove-Asset $pending }
            $label = [Uri]::EscapeDataString($build)
            $pending = Invoke-ReleaseApi POST "https://uploads.github.com/$releasePath/assets?name=$pendingName&label=$label" -Upload $file
            if ($pending.label -ne $build -or !(Test-AssetIdentity $pending)) {
                Remove-Asset $pending
                throw 'Uploaded asset digest or build identity does not match the binary'
            }
        }

        $head = Invoke-ReleaseApi GET "$repo/git/ref/heads/main"
        if ($head.object.sha -ne $Commit) { Write-Output 'A newer revision is on main.'; return }
        if ($current) {
            if ($backup) { Remove-Asset $backup }
            Rename-Asset $current $backupName
            $backup = $current
        }
        Complete-Publication $pending $true
        if ($backup) { Remove-Asset $backup }
    }
    foreach ($asset in $olderPending) { Remove-Asset $asset }
}

if ($MyInvocation.InvocationName -ne '.') {
    $ErrorActionPreference = 'Stop'
    $PSNativeCommandUseErrorActionPreference = $false
    Publish-RollingRelease $Repository $Commit $Version $Executable
}
