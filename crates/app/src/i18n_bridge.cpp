// i18n_bridge.cpp — translator loading at start-up (UI audit ws10c, 2026-12-06; docs/I18N.md; the rules: i18n.rs).
// GUI thread, plain extern "C" (no Q_OBJECT, no moc; the shape of theme_bridge.cpp). Called once, after
// QGuiApplication exists and before the first QML engine loads anything, so every qsTr() binding reads the installed
// translators from its first evaluation (no retranslate pass needed).
//
// Order (Qt searches the LAST installed translator first):
//   1. the English plural forms (tinhat_en.qm, embedded by i18n.rs): the source text is English, but a qsTr("%n
//      member(s)", "", n) needs its two English forms from a .qm, or English would read "3 member(s)";
//   2. a test build's override file (TINHAT_I18N_QM, the pseudo-locale run): searched first.
// No other language is shipped in this round; when one is, it goes in at 2 (picked from QLocale().uiLanguages()).

#include <QCoreApplication>
#include <QString>
#include <QTranslator>

extern "C" {

// en_qm/en_len: the embedded English plural file (static data: QTranslator keeps the pointer, never copies it).
// override_path: a .qm file to search first (nullptr = none). Returns a bit mask: 1 = English plurals installed,
// 2 = override installed, -1 = no application object yet.
int tinhat_i18n_install(const unsigned char *en_qm, int en_len, const char *override_path) {
    QCoreApplication *app = QCoreApplication::instance();
    if (!app) return -1;
    int done = 0;
    if (en_qm && en_len > 0) {
        auto *en = new QTranslator(app);
        if (en->load(en_qm, en_len)) {
            QCoreApplication::installTranslator(en);
            done |= 1;
        } else {
            delete en;
        }
    }
    if (override_path && *override_path) {
        auto *over = new QTranslator(app);
        if (over->load(QString::fromUtf8(override_path))) {
            QCoreApplication::installTranslator(over);
            done |= 2;
        } else {
            delete over;
        }
    }
    return done;
}

}  // extern "C"
