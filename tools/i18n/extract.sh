#!/bin/bash
# extract.sh — the desktop app's translation files from its QML (UI audit ws10c, docs/I18N.md). Needs Qt's linguist
# tools of the app's Qt version (lupdate, lrelease: Arch qt6-tools, the KDE SDK, the Windows Qt bin dir); point QTBIN at
# their directory when they are not in /usr/lib/qt6/bin. Runs on a build machine, never on the laptop.
#
#   extract.sh [OUT.ts]        the full template: every qsTr() source in crates/app/qml (default
#                              /tmp/tinhat-i18n/tinhat.ts). Not committed: translators get it from a build.
#   extract.sh --en            refresh the committed English plural file crates/app/i18n/tinhat_en.ts (only qsTr(…, n)
#                              messages, forms filled from "(s)"/"{one|many}") and its compiled tinhat_en.qm, which
#                              the app embeds and always loads (without it English would read "3 member(s)").
#   extract.sh --pseudo DIR    template + a pseudo-locale .ts + its .qm in DIR, for a pseudo-locale run
#                              (TINHAT_I18N_QM=DIR/tinhat_pseudo.qm; test builds only).
set -euo pipefail
HERE=$(cd "$(dirname "$0")" && pwd)
REPO=$(cd "$HERE/../.." && pwd)
QTBIN=${QTBIN:-/usr/lib/qt6/bin}
LUPDATE=${LUPDATE:-$QTBIN/lupdate}
LRELEASE=${LRELEASE:-$QTBIN/lrelease}
QML=$REPO/crates/app/qml
for t in "$LUPDATE" "$LRELEASE"; do [ -x "$t" ] || { echo "extract.sh: no $t (set QTBIN)" >&2; exit 2; }; done

template() { # OUT.ts [extra lupdate flags]
  local out=$1; shift
  mkdir -p "$(dirname "$out")"
  # Th.qml is generated from tokens.json (theme data, not UI words); -locations none keeps the file stable across edits
  "$LUPDATE" -silent -extensions qml,js -source-language en -locations none -no-obsolete "$@" "$QML" -ts "$out"
}

case "${1:-}" in
  --en)
    TS=$REPO/crates/app/i18n/tinhat_en.ts
    QM=$REPO/crates/app/i18n/tinhat_en.qm
    template "$TS" -pluralonly -target-language en
    python3 "$HERE/ts_tool.py" fill-en "$TS"
    "$LRELEASE" -silent -removeidentical "$TS" -qm "$QM" 2>/dev/null || "$LRELEASE" -silent "$TS" -qm "$QM"
    echo "extract.sh --en: $(grep -c '<message numerus="yes"' "$TS") plural message(s) -> $TS, $(stat -c %s "$QM") bytes -> $QM"
    ;;
  --pseudo)
    DIR=${2:?usage: extract.sh --pseudo DIR}
    mkdir -p "$DIR"
    template "$DIR/tinhat.ts"
    python3 "$HERE/ts_tool.py" pseudo "$DIR/tinhat.ts" "$DIR/tinhat_pseudo.ts"
    "$LRELEASE" -silent "$DIR/tinhat_pseudo.ts" -qm "$DIR/tinhat_pseudo.qm"
    echo "extract.sh --pseudo: $(grep -c '<message' "$DIR/tinhat.ts") message(s); $DIR/tinhat_pseudo.qm $(stat -c %s "$DIR/tinhat_pseudo.qm") bytes"
    ;;
  -h|--help) sed -n '2,15p' "$0" ;;
  *)
    OUT=${1:-/tmp/tinhat-i18n/tinhat.ts}
    template "$OUT"
    echo "extract.sh: $(grep -c '<message' "$OUT") message(s) in $(grep -c '<context>' "$OUT") file context(s) -> $OUT"
    ;;
esac
