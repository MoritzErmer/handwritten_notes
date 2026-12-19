# Arbeitsweise in diesem Repository

## Builds und Releases: Raspberry Pi statt GitHub Actions

Gilt für alle Repositories von MoritzErmer (Stand 18.12.2026), auch für automatisierte Sitzungen
wie Claude Code:

- GitHub Actions wird nicht für Builds oder Releases genutzt, das Freikontingent ist aufgebraucht.
  Gebaut und veröffentlicht wird lokal auf Moritz' Raspberry Pi 5 (`raspi-5`), der mit einem
  Fine-grained Token Zugriff auf alle seine Repos hat.
- Eingerichtet wird der Pi mit `release/pi/setup.sh` aus `MoritzErmer/Custom-Launcher` (Daten und
  Protokolle in `~/.glas-build` auf dem Pi). Je Repo läuft dort ein systemd-Timer, der neue Commits
  baut und das Release veröffentlicht; alle Timer teilen sich die Sperre `~/.glas-build/machine.lock`.
  Derzeit baut der Pi die Android-App (Custom-Launcher, jeder Push auf `main`) und Glasdesktop
  (Windows-Desktop, jeder Merge auf den Default-Branch).
- Ist der Pi nicht erreichbar, wird stattdessen lokal auf Moritz' Windows-Laptop gebaut und
  veröffentlicht, ebenfalls ohne GitHub Actions (für Glasdesktop gibt es dafür
  `scripts/local-release-setup.ps1` und `scripts/local-release.mjs` im Repo Windows-Desktop).
- Workflows unter `.github/workflows/` starten nur mit `workflow_dispatch` (von Hand), nie mit `push`,
  `pull_request`, `schedule` oder ähnlichen Auslösern. Neue Workflows nur so anlegen.
- Grüne GitHub-Checks sind kein Merge-Kriterium mehr: vor Push oder Merge lokal bauen und testen.
- Bei Repos, die auf dem Pi bauen, endet jede fertige App-Änderung in einem Release. Commits mit
  `[skip ci]` baut der Pi nicht, deshalb `[skip ci]` nur für reine Doku-Änderungen verwenden.
- Dieses Repo baut noch nicht auf dem Pi. Braucht es Builds oder Releases, bekommt es einen eigenen
  Timer auf dem Pi nach dem Muster von `release/pi/setup.sh`, keinen automatisch startenden Workflow.
- Alle Workflows unter `.github/workflows/` starten seit 18.12.2026 nur noch mit `workflow_dispatch`.
- Der Windows-Installer dieses Repos braucht MSYS2 (GTK für Windows) und lässt sich deshalb nicht auf dem
  Pi bauen. Gebaut und veröffentlicht wird auf Moritz' Windows-Laptop in der MSYS2-UCRT64-Shell mit
  `scripts/local-release.sh` (ohne Option: nur bauen, `--publish`: bauen und Release von `main`
  veröffentlichen; Voraussetzungen stehen oben im Skript). Ablauf: PR-Branch lokal bauen, mergen,
  dann auf `main` `scripts/local-release.sh --publish-only` (oder `--publish`).
