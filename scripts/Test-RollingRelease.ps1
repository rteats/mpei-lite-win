$ErrorActionPreference = 'Stop'
. "$PSScriptRoot/Publish-RollingRelease.ps1"

function Assert($Condition, [string]$Message) {
    if (!$Condition) { throw $Message }
}

$old = 'a' * 40
$new = 'b' * 40
$next = 'c' * 40
$exe = [IO.Path]::GetTempFileName()
$assetName = 'MPEI-Lite-Win.exe'

function Reset-Fixture($head) {
    $script:fixture = @{
        Head = $head; Tag = $null; Release = $null
        Assets = @{}; NextId = 0; Calls = 0; Cut = -1; CorruptUpload = $false
    }
}

function Assert-PublicAssetConsistent {
    if (!$fixture.Release -or $fixture.Release.draft) { return }
    $public = @($fixture.Assets.Values | Where-Object name -eq $assetName)
    if (!$public.Count) { return }
    Assert ($public.Count -eq 1) 'More than one canonical executable'
    $commit, $version, $digest = $public[0].label.Split(' ')
    Assert ($fixture.Tag -eq $commit) 'The canonical executable and latest tag disagree'
    Assert ($fixture.Release.body.Contains("Commit: $commit")) 'Release notes have the wrong commit'
    Assert ($fixture.Release.body.Contains("Version: $version")) 'Release notes have the wrong version'
    Assert ($fixture.Release.body.Contains($public[0].digest)) 'Release notes have the wrong digest'
    Assert ($public[0].digest -eq $digest) 'Canonical asset digest does not match the digest recorded at staging'
}

# Store the mutation before optionally losing the response, as on cancellation or a dropped connection.
function Invoke-ReleaseApi($Method, $Endpoint, $Fields, $Upload, $Filter) {
    if ($Method -eq 'GET') {
        switch -Wildcard ($Endpoint) {
            'repos/example/app/git/ref/heads/main' { return @{ object = @{ sha = $fixture.Head } } }
            'repos/example/app/git/matching-refs/tags/latest' {
                if ($fixture.Tag) { return @{ ref = 'refs/tags/latest'; object = @{ sha = $fixture.Tag; type = 'commit' } } }
                return
            }
            'repos/example/app/releases?per_page=100' {
                Assert ($Filter -like '*tag_name*latest*') 'Missing rolling release filter'
                return $fixture.Release
            }
            'repos/example/app/releases/1/assets' { return @($fixture.Assets.Values) }
            default { throw "Unexpected GET $Endpoint" }
        }
    }

    $result = switch -Regex ("$Method $Endpoint") {
        '^(POST repos/example/app/git/refs|PATCH repos/example/app/git/refs/tags/latest)$' {
            # A workflow with contents:write can be denied when pointing a ref
            # at an older commit with different workflow files.
            if ($Fields.sha -ne $fixture.Head) {
                throw 'Simulated GitHub 403: ref target differs in workflow files from main'
            }
            $fixture.Tag = $Fields.sha
        }
        '^POST repos/example/app/releases$' {
            $fixture.Release = @{ id = 1; tag_name = 'latest'; draft = $true }
            $fixture.Release.Clone()
        }
        '^PATCH repos/example/app/releases/1$' {
            Assert (!$Fields.ContainsKey('target_commitish')) 'The tag already supplies the release target'
            foreach ($key in $Fields.Keys) { $fixture.Release[$key] = $Fields[$key] }
            $fixture.Release.Clone()
        }
        '^POST https://uploads.github.com/repos/example/app/releases/1/assets\?name=([^&]+)&label=(.+)$' {
            $id = ++$fixture.NextId
            $name = $Matches[1]
            $label = [Uri]::UnescapeDataString($Matches[2])
            $digest = 'sha256:' + (Get-FileHash -LiteralPath $Upload).Hash.ToLowerInvariant()
            if ($fixture.CorruptUpload) { $digest = 'sha256:' + ('0' * 64) }
            $fixture.Assets[$id] = @{ id = $id; name = $name; label = $label; state = 'uploaded'; digest = $digest }
            $fixture.Assets[$id].Clone()
        }
        '^PATCH repos/example/app/releases/assets/(\d+)$' {
            $id = [int]$Matches[1]
            Assert (!(@($fixture.Assets.Values | Where-Object { $_.id -ne $id -and $_.name -eq $Fields.name }).Count)) 'Asset name collision'
            $fixture.Assets[$id].name = $Fields.name
        }
        '^DELETE repos/example/app/releases/assets/(\d+)$' { $fixture.Assets.Remove([int]$Matches[1]) }
        default { throw "Unexpected mutation $Method $Endpoint" }
    }
    Assert-PublicAssetConsistent
    $fixture.Calls++
    if ($fixture.Calls -eq $fixture.Cut) { throw 'Simulated interruption' }
    $result
}

function Publish-Fixture($commit, $version) {
    [IO.File]::WriteAllText($exe, "$commit $version")
    Publish-RollingRelease -Repository 'example/app' -Commit $commit -Version $version -Executable $exe
}

function Assert-Finished($commit) {
    Assert (!$fixture.Release.draft) 'The release was left as a draft'
    Assert ($fixture.Assets.Count -eq 1) 'Staging or backup assets were left behind'
    Assert ($fixture.Tag -eq $commit) 'The latest tag did not advance to the requested commit'
    Assert-PublicAssetConsistent
}

try {
    Reset-Fixture $old
    $fixture.Tag = $new
    Publish-Fixture $old '2026.12.04.1'
    Assert-Finished $old
    $firstPublishCalls = $fixture.Calls
    for ($cut = 1; $cut -le $firstPublishCalls; $cut++) {
        Reset-Fixture $old
        $fixture.Tag = $new
        $fixture.Cut = $cut
        try { Publish-Fixture $old '2026.12.04.1'; throw 'Interruption was not reached' }
        catch { if ($_.Exception.Message -ne 'Simulated interruption') { throw } }
        Publish-Fixture $old '2026.12.04.1'
        Assert-Finished $old
    }

    Reset-Fixture $old
    Publish-Fixture $old '2026.12.04.1'
    $fixture.Head = $new
    $fixture.Calls = 0
    Publish-Fixture $new '2026.12.04.2'
    Assert-Finished $new
    $replacementCalls = $fixture.Calls
    for ($cut = 1; $cut -le $replacementCalls; $cut++) {
        Reset-Fixture $old
        Publish-Fixture $old '2026.12.04.1'
        $fixture.Head = $new
        $fixture.Cut = $fixture.Calls + $cut
        try { Publish-Fixture $new '2026.12.04.2'; throw 'Interruption was not reached' }
        catch { if ($_.Exception.Message -ne 'Simulated interruption') { throw } }
        Assert-PublicAssetConsistent
        $fixture.Head = $next
        Publish-Fixture $next '2026.12.04.3'
        Assert-Finished $next
    }

    $fixture.Head = $old
    $fixture.CorruptUpload = $true
    try { Publish-Fixture $old '2026.12.04.4'; throw 'Digest mismatch was accepted' }
    catch { if ($_.Exception.Message -notlike '*digest*does not match*') { throw } }
    Assert ($fixture.Tag -eq $next) 'A bad upload moved the latest tag'
    Assert-PublicAssetConsistent
    $calls = $fixture.Calls
    Publish-Fixture $new '2026.12.04.5'
    Assert ($fixture.Calls -eq $calls) 'A stale workflow mutated the release'

    Reset-Fixture $old
    $fixture.CorruptUpload = $true
    $fixture.Cut = 2
    try { Publish-Fixture $old '2026.12.04.1'; throw 'Interruption was not reached' }
    catch { if ($_.Exception.Message -ne 'Simulated interruption') { throw } }
    $fixture.CorruptUpload = $false
    Publish-Fixture $old '2026.12.04.1'
    Assert-Finished $old

    Reset-Fixture $old
    Publish-Fixture $old '2026.12.04.1'
    $fixture.Head = $new
    $fixture.Cut = $fixture.Calls + 2
    try { Publish-Fixture $new '2026.12.04.2'; throw 'Interruption was not reached' }
    catch { if ($_.Exception.Message -ne 'Simulated interruption') { throw } }
    $fixture.Head = $next
    $fixture.CorruptUpload = $true
    try { Publish-Fixture $next '2026.12.04.3'; throw 'Digest mismatch was accepted' }
    catch { if ($_.Exception.Message -notlike '*digest*does not match*') { throw } }
    Assert (@($fixture.Assets.Values | Where-Object name -eq 'MPEI-Lite-Win-previous.exe').Count -eq 1) 'Recovery lost the previous executable'
    Assert (@($fixture.Assets.Values | Where-Object name -eq 'MPEI-Lite-Win-pending-2026.12.04.2.exe').Count -eq 1) 'Recovery lost the older staged executable'
    $fixture.CorruptUpload = $false
    Publish-Fixture $next '2026.12.04.3'
    Assert-Finished $next
    "Rolling publisher passed $firstPublishCalls first-publish and $replacementCalls replacement interruption cases."
} finally {
    Remove-Item -LiteralPath $exe -Force
}
