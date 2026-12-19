#!/usr/bin/env bash
# Baut den Windows-Installer lokal und veröffentlicht ihn als GitHub-Release, ohne GitHub Actions.
#
# Läuft in der MSYS2-UCRT64-Shell auf Moritz' Windows-Laptop (der Raspberry Pi kann keine Windows-Builds).
# Macht dasselbe wie früher .github/workflows/build_win_installer.yml.
#
# Voraussetzungen (einmalig): MSYS2 unter C:\msys64, darin `pacman -S --needed just`, dann im Repo
# `just prerequisites-win` (installiert GTK, Rust u. a.), Inno Setup 6 (`winget install -e --id JRSoftware.InnoSetup`)
# und die GitHub-CLI `gh`, angemeldet (`gh auth login`).
#
# Aus PowerShell starten (aus Git Bash fehlen Windows-Variablen wie COMSPEC), z. B.
#   C:\msys64\msys2_shell.cmd -ucrt64 -defterm -no-start -here -c "scripts/local-release.sh"
#
# Aufruf im Repo-Ordner:
#   scripts/local-release.sh                 nur bauen (prüft, dass der aktuelle Stand baut)
#   scripts/local-release.sh --publish       bauen und als Release veröffentlichen (nur auf main)
#   scripts/local-release.sh --publish-only  den zuletzt gebauten Installer veröffentlichen, Ziel ist der aktuelle Commit
set -euo pipefail

repo="MoritzErmer/handwritten_notes"
mode="build"
case "${1:-}" in
    --publish) mode="publish" ;;
    --publish-only) mode="publish-only" ;;
    "") ;;
    *) echo "Unbekannte Option: $1" >&2; exit 2 ;;
esac

export PATH="/c/Users/$(whoami)/.cargo/bin:/c/Program Files (x86)/Inno Setup 6:/c/Users/$(whoami)/AppData/Local/Programs/Inno Setup 6:/c/Program Files/GitHub CLI:$PATH"
cd "$(git rev-parse --show-toplevel)"

for tool in just meson cargo iscc gh; do
    command -v "$tool" >/dev/null || { echo "Fehlt: $tool (siehe Voraussetzungen oben)" >&2; exit 1; }
done

if [[ "$mode" != "build" ]]; then
    branch=$(git rev-parse --abbrev-ref HEAD)
    if [[ "$branch" != "main" ]]; then
        echo "Veröffentlicht wird nur von main (aktuell: $branch)." >&2
        exit 1
    fi
    git fetch -q origin main
    if [[ "$(git rev-parse HEAD)" != "$(git rev-parse origin/main)" ]]; then
        echo "Lokales main ist nicht auf dem Stand von origin/main." >&2
        exit 1
    fi
fi

# Die Build-Nummer zählt die Releases weiter (Tags build-<n>), der Updater vergleicht sie.
last=$(gh release list -R "$repo" --limit 100 --json tagName --jq '.[].tagName' \
    | sed -n 's/^build-\([0-9]\+\)$/\1/p' | sort -n | tail -1)
build_number=$(( ${last:-0} + 1 ))
installer_name="rnote-win-installer-build-${build_number}-x86_64"
installer="_mesonbuild/${installer_name}.exe"

if [[ "$mode" != "publish-only" ]]; then
    rm -rf _mesonbuild
    just ci=true setup-win-installer "$installer_name"
    # neben der App installiert, der Updater vergleicht sie mit dem neuesten Release
    echo "$build_number" > _mesonbuild/build-info.txt
    just ci=true build
    just ci=true build-win-installer
    echo "Installer gebaut: $installer"
else
    installer=$(ls -t _mesonbuild/rnote-win-installer-build-*-x86_64.exe | head -1)
    built_number=$(basename "$installer" | sed -n 's/^rnote-win-installer-build-\([0-9]\+\)-x86_64\.exe$/\1/p')
    if [[ "$built_number" != "$build_number" ]]; then
        echo "Der gebaute Installer hat Build $built_number, erwartet $build_number. Bitte neu bauen." >&2
        exit 1
    fi
fi

[[ "$mode" == "build" ]] && exit 0

sha=$(git rev-parse HEAD)
version=$(grep -m1 '^version' Cargo.toml | cut -d '"' -f2)
cp "$installer" Rnote-Setup.exe
{
    echo "Rnote ${version}, Build ${build_number} (${sha::7})"
    echo
    git log -1 --pretty=%B
} > notes.md
gh release create "build-${build_number}" Rnote-Setup.exe -R "$repo" \
    --target "$sha" \
    --title "Rnote ${version} (Build ${build_number})" \
    --notes-file notes.md \
    --latest
rm -f Rnote-Setup.exe notes.md
echo "Release build-${build_number} veröffentlicht."
