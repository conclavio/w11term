"""Select Latest from verified releases in main's first-parent order."""

import json
import os
import subprocess
from time import sleep


ARCHIVE = "w11term-windows-x64.zip"
REQUIRED_ASSETS = {ARCHIVE, f"{ARCHIVE}.sha256"}
PUBLISHED_RELEASE_ATTEMPTS = 6
PUBLISHED_RELEASE_RETRY_SECONDS = 5


def ready_to_promote(release, tag):
    if release is None or release["tag_name"] != tag or release["draft"] or release["prerelease"]:
        return False
    assets = {
        asset["name"]
        for asset in release["assets"]
        if asset["state"] == "uploaded" and asset["size"] > 0
    }
    return REQUIRED_ASSETS <= assets


def newest_release(history, tag_targets, published_commit, fetch_release):
    published_tag = f"build-{published_commit[:12]}"
    if published_commit not in history or tag_targets.get(published_tag) != published_commit:
        raise SystemExit(f"Published tag {published_tag} does not match its first-parent main commit")

    for commit in history:
        tag = f"build-{commit[:12]}"
        if commit == published_commit:
            break
        if tag_targets.get(tag) == commit and ready_to_promote(fetch_release(tag), tag):
            return tag

    # The release endpoint can lag behind the successful publish request.
    for attempt in range(PUBLISHED_RELEASE_ATTEMPTS):
        if ready_to_promote(fetch_release(published_tag), published_tag):
            return published_tag
        if attempt + 1 < PUBLISHED_RELEASE_ATTEMPTS:
            sleep(PUBLISHED_RELEASE_RETRY_SECONDS)
    raise SystemExit(f"Published release {published_tag} is not visible with both uploaded assets")


def output(*command):
    return subprocess.check_output(command, encoding="utf-8")


def release_by_tag(repo, tag):
    result = subprocess.run(
        ["gh", "api", "--include", f"repos/{repo}/releases/tags/{tag}"],
        capture_output=True,
        encoding="utf-8",
    )
    headers, _, body = result.stdout.partition("\n\n")
    if result.returncode:
        status = headers.split(maxsplit=2)
        if len(status) >= 2 and status[0].startswith("HTTP/") and status[1] == "404":
            return None
        raise SystemExit(result.stderr.strip() or f"Could not read GitHub release {tag}")
    return json.loads(body)


def choose_release(published_commit, fetch_release):
    refs = output(
        "git",
        "for-each-ref",
        "--format=%(refname:strip=2)%09%(objectname)%09%(*objectname)",
        "refs/tags/build-*",
    )
    targets = {}
    for line in refs.splitlines():
        tag, target, peeled = line.split("\t")
        targets[tag] = peeled or target
    history = output("git", "rev-list", "--first-parent", "refs/remotes/origin/main")
    return newest_release(history.splitlines(), targets, published_commit, fetch_release)


def main():
    repo = os.environ["GH_REPO"]
    latest = choose_release(os.environ["GITHUB_SHA"], lambda tag: release_by_tag(repo, tag))
    subprocess.run(["gh", "release", "edit", latest, "--latest"], check=True)


if __name__ == "__main__":
    main()
