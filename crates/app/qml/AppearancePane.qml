// AppearancePane.qml — Settings → Appearance (themes step 1b, contract THEMES-UI.md §2; the web's AppearancePane.tsx),
// in the Settings window's card system (SETTINGS-WINDOW.md §5): Theme (§3, full width, not in a card), Sounds and icons
// (§11), Layout, Buttons (11.0), Navigation, Motion, Performance (10.8.1), Clock. The theme gallery page (§4) replaces the
// pane while open; the Settings rail stays.
// Also home to what both share: the import dialog (§6), Rename (a prompt) and Remove (at once, with an Undo toast in the
// Settings window's strip, §5.2). Undo and an unanswered sound offer last while Settings is open (theme_store.rs end_session).
import QtQuick
import QtQuick.Layouts
import QtQuick.Controls as Controls
import org.kde.kirigami as Kirigami
import dev.tinhat.app   // Th: the active theme (docs/MIGRATING-THEME.md)

Item {
    id: pane
    property var app: null               // Main.qml root
    property var core: null              // AppCore
    property var sheet: null             // the Settings window (Undo lasts while it is open)
    property string title: qsTr("Appearance")
    property string description: ""
    readonly property alias page: page   // SettingsWindow: the search jump scrolls it
    readonly property var ctl: core ? core.c_themeCtl : null
    readonly property var st: {
        var _r = pane.ctl ? pane.ctl.stateRev : 0
        try { return pane.ctl && pane.ctl.stateJson.length > 0 ? JSON.parse(pane.ctl.stateJson) : ({}) } catch (e) { return ({}) }
    }
    readonly property var gallery0: pane.ctl ? JSON.parse(pane.ctl.galleryJson("", "all")) : ({ favourites: [], all: [] })
    property bool galleryOpen: false
    // ws10b: the installed spelling dictionaries, asked of the same checker the composer uses (Spelling section below)
    Loader {
        id: spellProbe
        active: pane.visible
        source: "ComposerSpellBackend.qml"
    }
    readonly property var spellLangs: spellProbe.status === Loader.Ready && spellProbe.item ? spellProbe.item.languages : []
    Connections {
        target: pane.sheet
        function onOpened() { if (pane.ctl) pane.ctl.endSession() }
        function onClosed() { pane.galleryOpen = false; if (pane.ctl) pane.ctl.endSession() }
    }

    // GUI-verification hook (screenshot automation without coordinate clicking, like Main.qml's --tinhat-pane):
    // --tinhat-themes=STEP[,STEP…] runs once, the first time the pane shows: `gallery` / `gallery:<query>` / `light` /
    // `dark` open the gallery (searching / filtered), `import` / `import:<file path>` the import dialog (with a file),
    // `mine:<file path>` saves that theme file to My themes (not applied).
    readonly property string guiHook: {
        var args = Qt.application.arguments
        for (var i = 0; i < args.length; i++)
            if (args[i].indexOf("--tinhat-themes=") === 0) return args[i].substring("--tinhat-themes=".length)
        return ""
    }
    property bool _hookDone: false
    onVisibleChanged: if (visible && pane.guiHook.length > 0 && !pane._hookDone) { pane._hookDone = true; Qt.callLater(pane.runHook) }
    function runHook() {
        var steps = pane.guiHook.split(",")
        for (var i = 0; i < steps.length; i++) {
            var st = steps[i], k = st.indexOf(":"), cmd = k < 0 ? st : st.substring(0, k), arg = k < 0 ? "" : st.substring(k + 1)
            if (cmd === "gallery") { pane.galleryOpen = true; if (arg.length > 0) gallery.setQuery(arg) }
            else if (cmd === "light" || cmd === "dark") { pane.galleryOpen = true; gallery.filter = cmd }
            else if (cmd === "import") pane.openImport(arg.length > 0 ? "file://" + arg : "")
            // 11.0 buttons (review captures): scroll the pane to the Buttons section
            else if (cmd === "buttons") Qt.callLater(function () { page.scrollToItem(buttonsSection) })
            else if (cmd === "layout") Qt.callLater(function () { page.scrollToItem(layoutSection) })   // 11.0 edit mode captures
            else if (cmd === "mine" && arg.length > 0) {
                var f = JSON.parse(pane.ctl.readFile("file://" + arg))
                var r = f.ok ? JSON.parse(pane.ctl.importText(f.text, f.name)) : f
                if (r.ok) pane.ctl.saveImported(JSON.stringify(r.doc), r.name, false)
                else console.log("[themes] gui hook: " + r.text)
            }
        }
    }

    /// THEMES-UI §12: the ☰ Theme menu's "More themes…" — the gallery, opened fresh (no search, All, at the top) like
    /// the web's, whose page mounts anew every time
    function openGalleryFresh() { gallery.reset(); pane.galleryOpen = true }
    function openImport(url) { importDialog.openWith(url || "") }
    function setPack(key, value) {
        var err = pane.ctl.applyPack(key, value)
        if (err.length > 0 && pane.app) pane.app.settingsToast(err, 6000)
    }
    // 11.0 step 5 (THEMES-UI §13.1, §14.5): Edit… (one of My themes: Save replaces it) / New theme from this… (any other
    // card: a copy, "‹name› (edited)"), Customize… (the theme on screen), Share to a room… — the editor works on the live
    // app, so the Settings sheet closes when it opens (Main.qml: AppCore.themeEditorOpened)
    function editTheme(id, name, mine) {
        var d = pane.core.c_editorCtl.docJson(id)
        if (d.length === 0) { pane.app.settingsToast(name + " can't be edited by this version of Tin Hat.", "long"); return }
        pane.core.openThemeEditor(d, mine ? id : "", name)
    }
    function shareTheme(id, name) {
        var d = pane.core.c_editorCtl.docJson(id)
        if (d.length > 0) pane.app.shareThemeToRoom(d, name)
    }
    // Customize… (the summary's, the gallery's) and the ☰ Theme menu's "Edit current theme…" (Main.qml editCurrentTheme,
    // THEMES-UI §12 amendment 2026-09-28): the theme on screen. Its base name is the theme's OWN name, like the web's
    // editCurrentTheme (doc.name) — Th.themeName is the preview's while an editor shows ("OLED (edited)"), and the ☰ row
    // is reachable with the editor open ("A new theme from OLED (edited)" on the desktop, "… from OLED" on the web).
    function customize() {
        var id = pane.ctl.effectiveTheme
        var mine = (pane.st.mine || []).some(function (m) { return m.id === id })
        var name = Th.themeName
        try { name = JSON.parse(pane.core.c_editorCtl.docJson(id)).name || name } catch (e) {}
        pane.editTheme(id, name, mine)
    }
    function rename(id, name) { renameDialog.themeId = id; renameDialog.oldName = name; renameField.text = name; renameDialog.open() }
    function remove(id, name) {
        var doc = pane.ctl.removeMine(id)
        if (doc.length === 0) return
        pane.app.settingsToast(name + " removed", 8000, "Undo", function () {
            var err = pane.ctl.restoreMine(doc)
            if (err.length > 0) pane.app.settingsToast(err, "long")
        })
    }

    // THE pane (SETTINGS-WINDOW.md §5: today's sections as cards; Theme keeps its picker full width, not in a card)
    SettingsPage {
        id: page
        anchors.fill: parent
        visible: !pane.galleryOpen
        app: pane.app
        title: pane.title
        description: pane.description

        SettingsSection {
            id: themeSection
            title: qsTr("Theme")
            plain: true
            anchorIds: ["appearance.theme", "appearance.customize-theme"]
            ThemeSection {
                Layout.fillWidth: true
                app: pane.app
                core: pane.core
                ctl: pane.ctl
                st: pane.st
                favourites: pane.gallery0.favourites
                libraryCount: pane.gallery0.all.length
                onOpenGallery: pane.galleryOpen = true
                onOpenImport: pane.openImport("")
                onRenameMine: (id, name) => pane.rename(id, name)
                onRemoveMine: (id, name) => pane.remove(id, name)
                onEditTheme: (id, name, mine) => pane.editTheme(id, name, mine)
                onShareTheme: (id, name) => pane.shareTheme(id, name)
                onCustomize: pane.customize()
            }
        }

        // 2026-10-31 App size (docs/UI-ZOOM.md; SETTINGS-WINDOW.md §5 card Size; the web's row points at the browser's zoom):
        // the same value as Ctrl+= / Ctrl+- / Ctrl+0 (Main.qml setUiScale). A drag applies on release — the window would
        // re-scale under the pointer mid-drag — an arrow key on its release, Plasma's wheel step at once (Basic has no
        // wheel here: its fractional wheel steps would snap back); the number follows the handle.
        SettingsSection {
            title: qsTr("Size")
            SettingsRow {
                app: pane.app
                anchorId: "appearance.app-size"
                label: qsTr("App size")
                description: "Makes everything in Tin Hat bigger or smaller on this device, on top of your system's scaling. Ctrl and + or − do the same, Ctrl and 0 sets it back."
                    + (pane.app.uiScaleLiveCapable ? "" : " On this computer a new size applies when Tin Hat restarts.")
                    + (pane.app.uiScalePending ? " Restart Tin Hat to see " + pane.app.uiScale + "%." : "")
                trailing: RowLayout {
                    spacing: Tokens.space5
                    ThSlider {
                        id: sizeSlider
                        Layout.preferredWidth: 200
                        from: 70; to: 200; stepSize: 10   // ui_scale.rs MIN / MAX / STEP
                        snapMode: Controls.Slider.SnapAlways
                        value: pane.app.uiScale
                        Accessible.name: "App size"
                        function commit() {
                            pane.app.setUiScale(Math.round(sizeSlider.value))
                            sizeSlider.value = Qt.binding(() => pane.app.uiScale)
                        }
                        onMoved: if (!sizeSlider.pressed) sizeSlider.commit()
                        onPressedChanged: if (!sizeSlider.pressed) sizeSlider.commit()
                    }
                    Controls.Label {
                        id: sizeValue
                        Layout.preferredWidth: sizeMetrics.width
                        horizontalAlignment: Text.AlignRight
                        textFormat: Text.PlainText
                        text: Math.round(sizeSlider.value) + "%"
                        color: Th.settingsRowLabelFg
                        font.features: ({ "tnum": 1 })
                        // measured in the label's own font (the person's text size reaches it through the window)
                        TextMetrics { id: sizeMetrics; text: "200%"; font: sizeValue.font }
                    }
                    ThButton {
                        app: pane.app
                        flat: true
                        text: qsTr("Reset")
                        enabled: pane.app.uiScale !== 100
                        Accessible.name: "Reset the app size to 100%"
                        onClicked: pane.app.setUiScale(100)
                    }
                }
            }
            // docs/UI-ZOOM.md "Change size instantly": only where the live change isn't on the proven list (Wayland).
            // 12.1.11: ON by default on Wayland (12.1.9's opt-in ran clean); off = restart-only. Kept per device.
            SettingsRow {
                app: pane.app
                visible: liveOffered
                readonly property bool liveOffered: pane.app.settings.uiScaleLiveOptInOffered()
                anchorId: "appearance.app-size-live"
                label: qsTr("Change size instantly")
                description: qsTr("A new size shows straight away. If Tin Hat ever closes when you change the size, turn this off: a new size then waits until Tin Hat restarts.")
                toggle: liveSw
                trailing: ThSwitch {
                    id: liveSw
                    Accessible.name: "Change size instantly"
                    checked: pane.app.settings.uiScaleLiveOptIn()
                    onToggled: pane.app.setUiScaleLiveOptIn(checked)
                }
            }
            // P22 (12.1.17): the text size and the density are the PERSON's, the same on every theme (they used to live
            // in the theme: switching theme changed your size). Steps, words and keys: tinhat_theme::personal and the
            // shared vectors testvectors/personal/ (the web's AppearancePane.tsx shows the same two rows)
            SettingsRow {
                app: pane.app
                anchorId: "appearance.text-size"
                label: qsTr("Text size")
                description: qsTr("Makes the words bigger or smaller, the same on every theme. App size makes everything bigger.")
                trailing: ThComboBox {
                    id: textSizeBox
                    Layout.preferredWidth: 240
                    Accessible.name: "Text size"
                    readonly property var sizes: [90, 100, 110, 125, 150]
                    model: sizes.map((n) => n + "%")
                    currentIndex: Math.max(0, sizes.indexOf(pane.app.personalLook.size))
                    onActivated: (i) => {
                        pane.app.setPersonalLook(textSizeBox.sizes[i], "")
                        currentIndex = Qt.binding(() => Math.max(0, textSizeBox.sizes.indexOf(pane.app.personalLook.size)))
                    }
                }
            }
            SettingsRow {
                app: pane.app
                anchorId: "appearance.density"
                label: qsTr("Density")
                // round 2: a layout that names its own density (the Handheld preset) is drawn with it; say so
                readonly property var layoutLabel: ({ compact: "Compact", normal: "Cozy", touch: "Comfortable" })[pane.app.layoutDensity]
                description: "How much room the room list and the chat leave between lines. Compact fits more; Comfortable is easier to tap."
                    + (layoutLabel ? " Your current layout uses " + layoutLabel + "; your choice here applies on your other layouts." : "")
                trailing: ThComboBox {
                    id: densityBox
                    Layout.preferredWidth: 240
                    Accessible.name: "Density"
                    readonly property var ids: ["compact", "normal", "touch"]
                    model: ["Compact", "Cozy", "Comfortable"]
                    currentIndex: Math.max(0, ids.indexOf(pane.app.personalLook.density))
                    onActivated: (i) => {
                        pane.app.setPersonalLook(0, densityBox.ids[i])
                        currentIndex = Qt.binding(() => Math.max(0, densityBox.ids.indexOf(pane.app.personalLook.density)))
                    }
                }
            }
        }

        // THEMES-UI §11: the sound pack and the icon style — their own settings, saved through the theme store like a
        // theme pick (the account, or this device with the override on)
        SettingsSection {
            title: qsTr("Sounds and icons")
            SettingsRow {
                app: pane.app
                anchorId: "appearance.sound-pack"
                label: qsTr("Sound pack")
                description: qsTr("Goose swaps the chimes you hear when someone joins or leaves a call. Every other sound stays the same.")
                trailing: [
                    // the pack in use plays its join chime (a second click while it plays stops it — AppCore.previewSound)
                    ThToolButton { app: pane.app; iconName: "media-playback-start"; tip: qsTr("Hear the join chime"); onClicked: if (pane.core) pane.core.previewSound("join") },
                    ThComboBox {
                        Layout.preferredWidth: 240
                        Accessible.name: "Sound pack"
                        model: ["Tin Hat", "Goose"]
                        currentIndex: pane.ctl && pane.ctl.soundPack === "goose" ? 1 : 0
                        onActivated: (i) => { pane.setPack("sounds", i === 1 ? "goose" : "default"); currentIndex = Qt.binding(() => pane.ctl && pane.ctl.soundPack === "goose" ? 1 : 0) }
                    }
                ]
            }
            SettingsRow {
                app: pane.app
                anchorId: "appearance.icon-pack"
                label: qsTr("Icon pack")
                description: qsTr("Two-tone icons light up in the theme's accent colour when you point at them or turn them on.")
                trailing: ThComboBox {
                    Layout.preferredWidth: 240
                    Accessible.name: "Icon style"
                    model: ["Two-tone", "One colour"]
                    currentIndex: pane.ctl && pane.ctl.iconStyle === "mono" ? 1 : 0
                    onActivated: (i) => { pane.setPack("icons", i === 1 ? "mono" : "duotone"); currentIndex = Qt.binding(() => pane.ctl && pane.ctl.iconStyle === "mono" ? 1 : 0) }
                }
            }
        }

        // 10.8: islands or the flat look (per device); 11.0 edit mode: the layouts (LayoutSection.qml)
        SettingsSection {
            id: layoutSection
            title: qsTr("Layout")
            SettingsRow {
                app: pane.app
                anchorId: "appearance.style"
                label: qsTr("Style")
                description: qsTr("Islands gives every part of the window its own rounded card; Flat puts them edge to edge, the way Tin Hat looked before.")
                trailing: ThComboBox {
                    Layout.preferredWidth: 240
                    Accessible.name: "Layout style"
                    model: ["Islands", "Flat"]
                    currentIndex: pane.app.layoutStyle === "flat" ? 1 : 0
                    onActivated: (i) => { pane.app.setLayoutStyle(i === 1 ? "flat" : "islands"); currentIndex = Qt.binding(() => pane.app.layoutStyle === "flat" ? 1 : 0) }
                }
            }
            LayoutSection { app: pane.app }
        }

        // 11.0: the button rows and your own button islands (ButtonsSettings.qml; the web's ButtonsSettings.tsx)
        ButtonsSettings { id: buttonsSection; Layout.fillWidth: true; app: pane.app }

        // the same setting as the ☰ menu's toggle, surfaced so the choice is discoverable
        SettingsSection {
            title: qsTr("Navigation")
            SettingsRow {
                app: pane.app
                anchorId: "appearance.navigation"
                label: qsTr("Navigation")
                description: qsTr("Corner dock hides the room list until you point at the corner — nice for OLED screens and small windows.")
                trailing: ThComboBox {
                    Layout.preferredWidth: 240
                    Accessible.name: "Navigation"
                    model: ["Sidebar (always visible)", "Corner dock (OLED-friendly)"]
                    currentIndex: pane.app.navMode === "corner" ? 1 : 0
                    onActivated: (i) => { pane.app.setNavMode(i === 1 ? "corner" : "persistent"); currentIndex = Qt.binding(() => pane.app.navMode === "corner" ? 1 : 0) }
                }
            }
        }

        // 12.3 (UI audit ws11): High contrast — follows the OS (Windows contrast themes; the Linux "high contrast" /
        // "more contrast" setting through the portal), or On / Off by hand (pref `high-contrast`, lowgpu::FollowPref).
        // While on, the high-contrast built-in is painted over your theme (AppCore.contrastTheme); your theme stays chosen.
        SettingsSection {
            title: qsTr("Contrast")
            SettingsRow {
                app: pane.app
                anchorId: "appearance.high-contrast"
                label: qsTr("High contrast")
                description: pane.app.highContrast
                    ? qsTr("On: strong borders and the clearest text, black on white or white on black. Your theme comes back when it's off.")
                    : qsTr("Strong borders and the clearest text, black on white or white on black. Follows your system's high contrast setting unless you choose here.")
                trailing: ThComboBox {
                    Layout.preferredWidth: 240
                    Accessible.name: "High contrast"
                    model: ["Follow the system", "On", "Off"]
                    currentIndex: pane.app.mHighContrastPref
                    onActivated: (i) => { pane.app.setHighContrastPref(i); currentIndex = Qt.binding(() => pane.app.mHighContrastPref) }
                }
            }
        }

        // 10.1 (TH-VIS-21); 12.3: Follow the system · On · Off (the OS setting followed live; Off keeps the motion)
        SettingsSection {
            title: qsTr("Motion")
            SettingsRow {
                app: pane.app
                anchorId: "appearance.reduce-motion"
                label: qsTr("Reduce motion")
                description: "Slides and fades become instant changes, and the game reel jumps straight to its result."
                    + (pane.app.mReduceMotionPref === 0 ? (pane.app.platformReducedMotion ? " Your system asks for less motion, so it's on now." : " Follows your system's setting unless you choose here.") : "")
                trailing: ThComboBox {
                    Layout.preferredWidth: 240
                    Accessible.name: "Reduce motion"
                    model: ["Follow the system", "On", "Off"]
                    currentIndex: pane.app.mReduceMotionPref
                    onActivated: (i) => { pane.app.setReduceMotionPref(i); currentIndex = Qt.binding(() => pane.app.mReduceMotionPref) }
                }
            }
            // 11.0 (GPU.md §2.6, both apps): the pref `gif-autoplay`, default on (ThGif)
            SettingsRow {
                app: pane.app
                anchorId: "appearance.gif-autoplay"
                label: qsTr("Play GIFs automatically")
                description: qsTr("GIFs play up to three times, then rest on their first frame. Point at one to play it again; with Reduce motion on, a click plays it once.")
                toggle: gifSw
                trailing: ThSwitch {
                    id: gifSw
                    Accessible.name: "Play GIFs automatically"
                    checked: Motion.gifAutoplay
                    onToggled: { Motion.gifAutoplay = checked; pane.app.settings.applyUiPref("gif-autoplay", checked ? "1" : "0") }
                }
            }
        }

        // ws10b (docs/SPELLCHECK.md, both apps): the composer's spell check — the pref `spell-check`, default on; the
        // language (`spell-lang`, "" = the system's) is the desktop's own row (the web checks in the browser's languages)
        SettingsSection {
            title: qsTr("Spelling")
            SettingsRow {
                app: pane.app
                anchorId: "appearance.spell-check"
                label: qsTr("Check spelling as you type")
                description: spellProbe.status === Loader.Error
                    ? qsTr("Spell check isn't available in this build of Tin Hat.")
                    : qsTr("Misspelled words in the message box get a wavy underline; right-click one for suggestions or to add it to your dictionary. Checked on this computer only.")
                toggle: spellSw
                trailing: ThSwitch {
                    id: spellSw
                    Accessible.name: "Check spelling as you type"
                    enabled: spellProbe.status !== Loader.Error
                    checked: pane.app.mSpellCheck && spellProbe.status !== Loader.Error
                    onToggled: { pane.app.mSpellCheck = checked; pane.app.settings.applyUiPref("spell-check", checked ? "1" : "0") }
                }
            }
            SettingsRow {
                app: pane.app
                label: qsTr("Spelling language")
                visible: spellProbe.status !== Loader.Error
                enabled: pane.app.mSpellCheck
                description: pane.spellLangs.length === 0
                    ? qsTr("No spelling dictionary is installed. On Linux, install your language's hunspell dictionary (for example hunspell-en_us).")
                    : qsTr("Automatic uses your system's language.")
                trailing: ThComboBox {
                    id: spellLangBox
                    Layout.preferredWidth: 240
                    Accessible.name: "Spelling language"
                    enabled: pane.app.mSpellCheck && spellLangBox.langs.length > 0
                    readonly property var langs: pane.spellLangs
                    model: ["Automatic"].concat(spellLangBox.langs.map(function (l) { return l.name }))
                    currentIndex: {
                        for (var i = 0; i < spellLangBox.langs.length; i++) if (spellLangBox.langs[i].code === pane.app.mSpellLang) return i + 1
                        return 0
                    }
                    onActivated: (i) => {
                        var code = i <= 0 ? "" : String(spellLangBox.langs[i - 1].code)
                        pane.app.mSpellLang = code
                        pane.app.settings.applyUiPref("spell-lang", code)
                    }
                }
            }
        }

        // 10.8.1 (GPU.md §1 amendment, both apps): the unfocused rules' master switch — the pref `call-unfocused-saver`, default OFF
        SettingsSection {
            title: qsTr("Performance")
            SettingsRow {
                app: pane.app
                anchorId: "appearance.gpu-saver"
                label: qsTr("Save GPU while Tin Hat isn't focused")
                description: qsTr("For lower-end PCs: while Tin Hat isn't the active window it pauses animations, previews and GIFs and shows cameras small.")
                toggle: saverSw
                trailing: ThSwitch {
                    id: saverSw
                    Accessible.name: "Save GPU while Tin Hat isn't focused"
                    checked: pane.app.mCallUnfocusedSaver
                    onToggled: { pane.app.mCallUnfocusedSaver = checked; pane.app.settings.applyUiPref("call-unfocused-saver", checked ? "1" : "0") }
                }
            }
            // chat backgrounds + particle effects (docs/AMBIENCE.md; the web's AppearancePane has the same rows + words)
            SettingsRow {
                app: pane.app
                anchorId: "appearance.chat-backgrounds"
                label: pane.app.ambience.word("backgrounds")
                description: pane.app.ambience.word("backgroundsHelp")
                toggle: bgSw
                trailing: ThSwitch {
                    id: bgSw
                    Accessible.name: pane.app.ambience.word("backgrounds")
                    checked: pane.app.mChatBackgrounds
                    onToggled: { pane.app.mChatBackgrounds = checked; pane.app.settings.applyUiPref(pane.app.ambience.prefKey("backgrounds"), checked ? "1" : "0") }
                }
            }
            // "Game art backgrounds" (the web's AppearancePane has the same row; words testvectors/gamebg/words.json).
            // Under "Show chat backgrounds" (greyed while that is off), as on the web.
            SettingsRow {
                id: gameArtRow
                app: pane.app
                anchorId: "appearance.chat-game-art"
                readonly property var w: JSON.parse(pane.app.gameArtWords)
                label: w.gameArt
                description: w.gameArtHelp
                toggle: gameArtSw
                enabled: pane.app.mChatBackgrounds
                trailing: ThSwitch {
                    id: gameArtSw
                    Accessible.name: gameArtRow.w.gameArt
                    enabled: pane.app.mChatBackgrounds
                    checked: pane.app.mChatBackgrounds && pane.app.mChatGameArt
                    onToggled: { pane.app.mChatGameArt = checked; pane.app.settings.applyUiPref("chat-game-art", checked ? "1" : "0") }
                }
            }
            SettingsRow {
                app: pane.app
                anchorId: "appearance.chat-effects"
                label: pane.app.ambience.word("effects")
                description: pane.app.ambience.word("effectsHelp")
                toggle: fxSw
                enabled: pane.app.mChatBackgrounds
                trailing: ThSwitch {
                    id: fxSw
                    Accessible.name: pane.app.ambience.word("effects")
                    enabled: pane.app.mChatBackgrounds
                    checked: pane.app.mChatBackgrounds && pane.app.mChatEffects
                    onToggled: { pane.app.mChatEffects = checked; pane.app.settings.applyUiPref(pane.app.ambience.prefKey("effects"), checked ? "1" : "0") }
                }
            }
            SettingsRow {
                app: pane.app
                anchorId: "appearance.chat-effects-pause"
                readonly property bool rowOn: pane.app.ambience.pauseRowEnabled(pane.app.mChatEffectsPause, pane.app.mCallUnfocusedSaver)
                label: pane.app.ambience.word("pause")
                description: rowOn ? pane.app.ambience.word("pauseHelp") : pane.app.ambience.word("pauseSaver")
                toggle: pauseSw
                enabled: rowOn && pane.app.mChatBackgrounds && pane.app.mChatEffects
                trailing: ThSwitch {
                    id: pauseSw
                    Accessible.name: pane.app.ambience.word("pause")
                    enabled: parent.enabled
                    checked: pane.app.ambience.pauseRowChecked(pane.app.mChatEffectsPause, pane.app.mCallUnfocusedSaver)
                    onToggled: { pane.app.mChatEffectsPause = checked; pane.app.settings.applyUiPref(pane.app.ambience.prefKey("pause"), checked ? "1" : "0") }
                }
            }
        }

        SettingsSection {
            title: qsTr("Clock")
            SettingsRow {
                app: pane.app
                anchorId: "appearance.clock"
                label: qsTr("Clock")
                description: qsTr("Message times in chat. System follows your desktop's setting.")
                trailing: ThComboBox {
                    Layout.preferredWidth: 240
                    readonly property var modes: ["system", "12", "24"]
                    Accessible.name: "Clock"
                    model: ["System", "12-hour", "24-hour"]
                    currentIndex: Math.max(0, modes.indexOf(pane.app.clockMode))
                    onActivated: (i) => { pane.app.setClockMode(modes[i]); currentIndex = Qt.binding(() => Math.max(0, modes.indexOf(pane.app.clockMode))) }
                }
            }
        }
    }

    ThemeGalleryPage {
        id: gallery
        anchors.fill: parent
        anchors.leftMargin: 28
        anchors.rightMargin: Tokens.space8
        anchors.topMargin: 20
        anchors.bottomMargin: Tokens.space4
        visible: pane.galleryOpen
        focus: pane.galleryOpen
        app: pane.app
        core: pane.core
        ctl: pane.ctl
        st: pane.st
        libraryCount: pane.gallery0.all.length
        onBack: pane.galleryOpen = false
        onOpenImport: (url) => pane.openImport(url)
        onRenameMine: (id, name) => pane.rename(id, name)
        onRemoveMine: (id, name) => pane.remove(id, name)
        onEditTheme: (id, name, mine) => pane.editTheme(id, name, mine)
        onShareTheme: (id, name) => pane.shareTheme(id, name)
        onCustomize: pane.customize()
    }

    ThemeImportDialog {
        id: importDialog
        app: pane.app
        ctl: pane.ctl
        onSaved: (id, name, used) => pane.app.settingsToast(name + " saved to My themes", "short")
    }

    // Rename… (THEMES-UI §5.2): "Rename theme", the name (1–80 characters), Save / Cancel. Renaming the theme in use
    // re-applies it (theme_store.rs rename_mine), so the new name shows and syncs.
    ThPromptDialog {
        id: renameDialog
        property string themeId: ""
        property string oldName: ""
        title: qsTr("Rename theme")
        preferredWidth: 360
        standardButtons: Kirigami.Dialog.Save | Kirigami.Dialog.Cancel
        onOpened: { renameField.forceActiveFocus(); renameField.selectAll() }
        onAccepted: pane.doRename()
        ThTextField {
            id: renameField
            Layout.fillWidth: true
            maximumLength: 80
            Accessible.name: "Theme name"
            onAccepted: { pane.doRename(); renameDialog.close() }
        }
    }
    function doRename() {
        var n = renameField.text.trim()
        // A25.6: an empty name used to close the dialog silently (web AppearancePane.tsx: the same words)
        if (n.length < 1) { pane.app.settingsToast("A theme needs a name — it keeps “" + renameDialog.oldName + "”.", "long"); return }
        if (n.length > 80 || n === renameDialog.oldName) return
        var err = pane.ctl.renameMine(renameDialog.themeId, n)
        if (err.length > 0) pane.app.settingsToast(err, "long")
    }
}
