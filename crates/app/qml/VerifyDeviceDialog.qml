// VerifyDeviceDialog — "Verify this device".
//
// Two ways in, and the ORDER matters. Pasting a Security Key means going to another
// client, digging the key out of Secure Backup settings, and typing it across — which
// is the step people abandon, leaving them unverified, unable to read encrypted
// history, and nagged forever. So the default offer is the one that needs nothing but
// a device you're already signed in to: compare seven emoji, tap "They match", done.
// The Security Key stays as the fallback for when there IS no second device.
//
// Driven entirely by `sasState`, set by the login controller:
//   ""  choose a method   ·  "waiting" asking your other device  ·  "emoji" compare
//   "confirming" waiting on the other side  ·  "done"  ·  "cancelled"
// 2026-09-25 (shared spec with Tin Hat Web): while "waiting" as the requester, `sasCanStart` means
// the other device offers QR too and lets its user pick (Element Classic / Element Web) — we wait
// for its start and offer "Start emoji comparison" (S2). On the verifier side (sasIncoming) the
// title stays "Verify the other device" for the whole flow (S7).
//
// Content is a plain Column with explicit widths, NOT a ColumnLayout: a Layout as a
// Controls.Dialog content child reported no height here and the dialog opened invisible
// (it "did nothing" on click). Every working dialog in this app uses the Column shape.
import QtQuick
import QtQuick.Controls as Controls
import QtQuick.Dialogs
import org.kde.kirigami as Kirigami
import dev.tinhat.app   // Th: the dialog.* tokens

ThDialog {
    id: dlg
    property var app: null
    FallbackTheme { id: fallbackTheme }
    readonly property var theme: app || fallbackTheme

    property bool busy: false
    property string status: ""
    property string sasState: ""
    property string sasEmoji: "[]"
    property string sasNote: ""
    property string sasPeer: ""
    property bool sasIncoming: false
    property bool sasCanStart: false
    property string recoveryKey: ""
    property bool firstDevice: false        // F2: recovery-done is a new account's first Security Key
    property bool canBootstrap: false
    property bool keyPathOpen: false
    // Secret Storage but no identity (a moved server, moved.rs): no other device can vouch, the Security Key first
    property bool keyFirst: false
    // 12.0.1: "Lost your Security Key? Start over" (start_over.rs; Tin Hat Web's same panel)
    property bool startOverOpen: false
    property string startOverNote: ""       // why it didn't happen ("" = nothing to say); nothing changed then
    // fix/recovery-escape-desktop (2026-10-26): the screens that carry the way out — login.offersStartOver
    // (start_over::offers_start_over, the web's offersStartOver: same table, same tests)
    property bool offersStartOver: false
    // fix/verify-request: "This device's clock is about N … off …" from login.checkClock() ("" = fine). Shown on every
    // screen, never blocks (the other device's SDK drops a request from a wrong clock without a word).
    property string clockNote: ""
    signal clockCheckRequested()

    signal verifyRequested(string key)      // Security-Key path (fallback)
    signal useAnotherDeviceRequested()      // start emoji verification
    signal sasAccepted()                    // accept an incoming request
    signal sasConfirmed()                   // "they match"
    signal sasMismatched()                  // "they don't match" (tells the other side why)
    signal sasCancelled()                   // cancel / dismissed
    signal startComparisonRequested()       // S2 "Start emoji comparison" (requester, waiting)
    signal setUpRecoveryRequested(string password) // no device can vouch — create recovery instead
    signal startOverRequested(string password)     // no key, no device: a new identity + Security Key
    signal sasResetRequested()              // back to the first screen (sends the cancel if a request is live)
    signal saveKeyRequested(string fileUrl) // L1 A28.1: "Save as file…" (Main.qml: login.saveRecoveryKey); keySavedToFile() after
    // L1 A28.1: a saved file counts as "saved somewhere safe" (Tin Hat Web's keySaved: copied or downloaded)
    function keySavedToFile() { savedCheck.checked = true }

    // The ways out on the screens after "Use another device" (waiting on it, cancelled / timed out / nothing could
    // vouch) — before, those offered only Cancel / Try again (a friend's phone, 2026-10-26; the web's wayOut). Each one
    // ends the request on screen and opens the first screen at that option.
    // The password field is emptied on the way (Astra review 2026-10-26): Start over opens under the pointer, held,
    // and never with a password left from an earlier try.
    function wayOut(to) {
        soPwField.text = ""
        dlg.sasResetRequested()
        dlg.keyPathOpen = to === "key" || dlg.keyPathOpen
        dlg.startOverOpen = to === "start-over"
    }

    // named clearForm, NOT reset: "reset" collides with QQC2 Dialog's built-in
    // reset() signal (qt.qml.invalidOverride at every load)
    function clearForm() { secKeyField.text = ""; showKeyBox.checked = false; pwField.text = ""; soPwField.text = ""; dlg.keyPathOpen = false; dlg.startOverOpen = false }

    // Hold (same rule as Tin Hat Web's S9 hold, SHEET_HOLD_MS; adversarial review 2026-09-25): the dialog is
    // centred, so the NEXT state's buttons appear where the pointer just was — in the real app a double click on
    // "Start emoji comparison" (90-250 ms apart) landed its second click on "They match" and confirmed emoji nobody
    // had looked at (3/3). The action buttons stay disabled for HOLD_MS after the dialog opens or its state (or
    // Start button / direction) changes.
    readonly property int holdMs: 1000
    property bool held: false
    // (+ the emoji themselves: new emoji under the pointer are a new layout too — the web's holdKey is the same)
    readonly property string holdKey: dlg.sasState + "|" + (dlg.sasCanStart ? 1 : 0) + "|" + (dlg.sasIncoming ? 1 : 0) + "|" + dlg.sasEmoji
    function _hold() { dlg.held = true; holdTimer.restart() }
    onHoldKeyChanged: if (dlg.opened) dlg._hold()
    onOpened: { dlg._hold(); dlg.clockCheckRequested() }
    // the Security Key and the password never stay in the fields once the dialog closes (they used to outlive a
    // sign-out and fill the next session's dialog)
    onClosed: dlg.clearForm()
    Timer { id: holdTimer; interval: dlg.holdMs; onTriggered: dlg.held = false }

    readonly property var emojiList: {
        try { return JSON.parse(dlg.sasEmoji || "[]") } catch (e) { return [] }
    }

    // S7: an incoming flow is about the OTHER device from the request to done/cancelled.
    // F2: sas_policy::FIRST_DEVICE_TITLE (web FIRST_DEVICE_TITLE)
    title: (dlg.firstDevice && dlg.sasState === "recovery-done") ? qsTr("Your Security Key")
           : (dlg.sasIncoming && dlg.sasState !== "" && dlg.sasState.indexOf("recovery") !== 0)
           ? qsTr("Verify the other device") : qsTr("Verify this device")
    modal: true
    // D3 (QA 12.1.11): the theme's veil, the web's (dialog.overlay.bg). The style's own veil is 7 % black under Fusion
    // (the style Qt picks on a Linux desktop without KDE) — invisible on a dark theme, so nothing showed the sheet was
    // still modal, and the click that closed it (it is consumed, on the web too) looked lost.
    Controls.Overlay.modal: ThVeil { color: Th.dialogOverlayBg }
    parent: Controls.Overlay.overlay
    anchors.centerIn: parent
    readonly property real boxWidth: Math.min(Kirigami.Units.gridUnit * 26,
                                              (parent ? parent.width : Kirigami.Units.gridUnit * 26) - Kirigami.Units.gridUnit * 2)
    implicitWidth: dlg.boxWidth
    // 10.1 (TH-SET-24 / TH-FIRST-06): the one-time recovery key can't be closed away until
    // the user says they have it somewhere (Escape still works; this is a nudge, not a lock).
    standardButtons: (dlg.sasState === "recovery-done" && !savedCheck.checked) ? Controls.Dialog.NoButton : Controls.Dialog.Close
    // L1 A28.0: the key is shown once, so until "I've saved this key" is ticked neither Escape nor a click outside closes
    // this screen: Escape asks first (keyAsk, the web's KEY_SKIP_* words). Closing it is not a cancel: it used to go
    // through sasCancelled and log "You cancelled" over a key that was made; it goes back to the first screen instead.
    readonly property bool keyUnsaved: dlg.sasState === "recovery-done" && !savedCheck.checked
    // the shot guard: a Security Key on screen (the state only, never the key)
    readonly property bool _keyOnScreen: dlg.visible && dlg.sasState === "recovery-done"
    on_KeyOnScreenChanged: console.log("[shot-guard] security key " + (dlg._keyOnScreen ? "SHOWN" : "hidden"))
    closePolicy: dlg.keyUnsaved ? Controls.Popup.NoAutoClose : (Controls.Popup.CloseOnEscape | Controls.Popup.CloseOnPressOutside)
    onRejected: {
        if (dlg.sasState === "recovery-done") dlg.sasResetRequested()
        else if (dlg.sasState !== "" && dlg.sasState !== "done") dlg.sasCancelled()
    }
    // the window-keys rule (scripts/qml-window-keys-check.py): only while the window that shows the sheet has the focus
    readonly property bool keysHere: dlg.visible && dlg.contentItem.Window.activeFocusItem !== null
    Shortcut {
        sequences: [StandardKey.Cancel]
        enabled: dlg.keysHere && dlg.keyUnsaved && !keyAsk.visible
        onActivated: keyAsk.open()
    }
    ConfirmDialog {
        id: keyAsk
        app: dlg.app
        dialogTitle: "Close without saving your key?"
        message: "You won't see it again. Without it, you can't read your messages if you sign in on a new device."
        confirmText: "Close anyway"
        cancelText: "Go back"
        destructive: true
        onConfirmed: dlg.reject()
    }
    // D3 (QA 12.1.11): verifying ANOTHER device is over at "done" (this side gets no keys; the requester's sheet closes
    // when its keys arrive, Main.qml onMVerifiedChanged). The finished sheet used to stay open and modal, and the next
    // click (Join in the call banner) only closed it. It closes now, as Close at "done" did (no cancel, no reset: the
    // driver still counts a done flow as live); Main.qml toasts the note. The rule = sas_policy::done_closes (the web's
    // sasPolicy.sasDoneCloses, shared vectors); scripts/dialog-first-click.sh drives this sheet through it.
    // (visible, not opened: opened is false during an enter transition; Astra review)
    onSasStateChanged: if (dlg.visible && dlg.sasIncoming && dlg.sasState === "done") dlg.close()

    Column {
        width: dlg.boxWidth - dlg.leftPadding - dlg.rightPadding
        spacing: Kirigami.Units.largeSpacing

        // fix/verify-request: a wrong clock breaks emoji verification in both directions; say so on every screen
        Controls.Label {
            width: parent.width
            visible: dlg.clockNote.length > 0 && dlg.sasState !== "recovery-done"
            textFormat: Text.PlainText
            wrapMode: Text.WordWrap
            color: Th.dialogErrorFg
            text: dlg.clockNote
        }

        // ---- Method chooser (idle) ----
        Column {
            width: parent.width
            spacing: Kirigami.Units.smallSpacing
            visible: dlg.sasState === "" && !dlg.keyFirst

            Controls.Label {
                width: parent.width
                wrapMode: Text.WordWrap
                text: "Verifying proves this really is you, so encrypted messages can be "
                      + "read here and others stop seeing warnings about you."
            }
            ThButton {
                width: parent.width
                text: qsTr("Use another device")
                highlighted: true
                enabled: !dlg.busy
                onClicked: dlg.useAnotherDeviceRequested()
            }
            Controls.Label {
                width: parent.width
                wrapMode: Text.WordWrap
                color: Th.dialogHintFg
                text: qsTr("Compare seven emoji with a device you're already signed in to. Nothing to type.")
            }
            ThButton {
                width: parent.width
                flat: true
                text: dlg.keyPathOpen ? qsTr("Hide the Security Key option")
                                      : qsTr("No other device? Use your Security Key")   // start_over::USE_KEY
                onClicked: dlg.keyPathOpen = !dlg.keyPathOpen
            }
        }

        // ---- Security Key (fallback) ----
        Column {
            width: parent.width
            spacing: Kirigami.Units.smallSpacing
            visible: dlg.sasState === "" && (dlg.keyPathOpen || dlg.keyFirst)

            Controls.Label {
                width: parent.width
                wrapMode: Text.WordWrap
                visible: dlg.keyFirst
                text: qsTr("Unlock your encrypted messages on this device with your Security Key.")
            }
            Controls.Label {
                width: parent.width
                wrapMode: Text.WordWrap
                color: Th.dialogHintFg
                text: dlg.keyFirst
                      ? "It's the key you saved when you first signed in. If your server moved to a new address, "
                        + "this brings your messages back and makes this device your new verified one."
                      : "It's the Security Key you saved when you first set up encryption (Tin Hat shows it "
                        + "only once, so look where you keep it: a password manager, a note, a printout)."
            }
            ThTextField {
                id: secKeyField
                width: parent.width
                placeholderText: qsTr("Security Key (e.g. EsTx …)")
                echoMode: showKeyBox.checked ? TextInput.Normal : TextInput.Password
                enabled: !dlg.busy
                onAccepted: if (text.length > 0) dlg.verifyRequested(text)
            }
            // A28.2: check a typed key letter by letter (the web: the same box and words)
            Controls.CheckBox {
                id: showKeyBox
                text: "Show the key"
                enabled: !dlg.busy
            }
            ThButton {
                width: parent.width
                text: dlg.busy ? (dlg.keyFirst ? qsTr("Unlocking…") : qsTr("Verifying…"))
                               : (dlg.keyFirst ? qsTr("Unlock with Security Key") : qsTr("Verify with Security Key"))
                highlighted: dlg.keyFirst
                enabled: !dlg.busy && secKeyField.text.length > 0
                onClicked: dlg.verifyRequested(secKeyField.text)
            }
            Controls.Label {
                textFormat: Text.PlainText   // security review 2026-10-26 (M7): never markup
                width: parent.width
                wrapMode: Text.WordWrap
                visible: dlg.status.length > 0
                text: dlg.status
                color: dlg.busy ? Th.dialogFg : Th.dialogErrorFg
            }
        }

        // ---- Start over ----
        // 12.0.1: no Security Key and no other signed-in device — the way out (start_over.rs). Before this, such an
        // account could sign in but never unlock or verify anything again, and nobody could help.
        // fix/recovery-escape-desktop (2026-10-26): on the first screen itself, under the Security Key option — it used
        // to sit INSIDE the Security Key panel, so someone without the key never saw it. Same order as before: another
        // device, the Security Key, then Start over. A verified device sees it with the Security Key panel only, as
        // before (offersStartOver).
        Column {
            width: parent.width
            spacing: Kirigami.Units.smallSpacing
            visible: dlg.sasState === "" && (dlg.offersStartOver || dlg.keyPathOpen || dlg.keyFirst)
            ThButton {
                width: parent.width
                flat: true
                text: dlg.startOverOpen ? qsTr("Never mind, I'll keep looking") : qsTr("Lost your Security Key? Start over")   // start_over::LINK
                onClicked: dlg.startOverOpen = !dlg.startOverOpen
            }
            Column {
                width: parent.width
                spacing: Kirigami.Units.smallSpacing
                visible: dlg.startOverOpen
                Controls.Label {
                    width: parent.width
                    wrapMode: Text.WordWrap
                    font.bold: true
                    text: qsTr("Start over with a new Security Key")
                }
                Controls.Label {
                    width: parent.width
                    wrapMode: Text.WordWrap
                    color: Th.dialogHintFg
                    text: "Only for when no other device is signed in and your Security Key is gone. Messages from "
                          + "before stay locked, unless a device that still has them signs in again. People who "
                          + "verified you will see that your security changed, and may verify you again."
                }
                ThTextField {
                    id: soPwField
                    width: parent.width
                    placeholderText: qsTr("Account password")
                    echoMode: TextInput.Password
                    // the hold (held) here too: the ways out land on this form where their button was
                    enabled: !dlg.busy && !dlg.held
                    onAccepted: if (text.length > 0 && !dlg.held) dlg.startOverRequested(text)
                }
                ThButton {
                    width: parent.width
                    text: qsTr("Start over")
                    enabled: !dlg.busy && !dlg.held && soPwField.text.length > 0
                    onClicked: dlg.startOverRequested(soPwField.text)
                }
                Controls.Label {
                    textFormat: Text.PlainText   // security review 2026-10-26 (M7): never markup
                    width: parent.width
                    wrapMode: Text.WordWrap
                    visible: dlg.startOverNote.length > 0
                    text: dlg.startOverNote
                    color: Th.dialogErrorFg
                }
            }
        }

        // ---- Waiting on the other device ----
        Column {
            width: parent.width
            spacing: Kirigami.Units.largeSpacing
            visible: dlg.sasState === "waiting" || dlg.sasState === "confirming"

            ThBusyIndicator {   // 11.0 (GPU.md §2.5): still — it steps as the verification moves on
                anchors.horizontalCenter: parent.horizontalCenter
                running: parent.visible
                size: 48
                color: Th.loaderSpinnerFg
                progress: dlg.sasState
            }
            Controls.Label {
                textFormat: Text.PlainText   // security review 2026-10-26 (M7): never markup
                width: parent.width
                wrapMode: Text.WordWrap
                horizontalAlignment: Text.AlignHCenter
                text: dlg.sasNote
            }
            ThButton {
                width: parent.width
                visible: dlg.sasIncoming && dlg.sasState === "waiting"
                enabled: !dlg.held
                highlighted: true
                text: qsTr("Accept")
                onClicked: dlg.sasAccepted()
            }
            // S2: the other device lets its user choose the method, so we don't start on our own —
            // but the user can (hidden again once a comparison exists).
            ThButton {
                width: parent.width
                visible: !dlg.sasIncoming && dlg.sasState === "waiting" && dlg.sasCanStart
                enabled: !dlg.held
                highlighted: true
                text: qsTr("Start emoji comparison")
                onClicked: dlg.startComparisonRequested()
            }
            ThButton {
                width: parent.width
                flat: true
                enabled: !dlg.held
                text: qsTr("Cancel")
                onClicked: dlg.sasCancelled()
            }
            // the ways out (offersStartOver: not while another device's request is answered)
            ThButton {
                width: parent.width
                flat: true
                visible: dlg.offersStartOver && dlg.sasState === "waiting"
                enabled: !dlg.held && !dlg.busy
                text: qsTr("No other device? Use your Security Key")
                onClicked: dlg.wayOut("key")
            }
            ThButton {
                width: parent.width
                flat: true
                visible: dlg.offersStartOver && dlg.sasState === "waiting"
                enabled: !dlg.held && !dlg.busy
                text: qsTr("Lost your Security Key? Start over")
                onClicked: dlg.wayOut("start-over")
            }
        }

        // ---- Emoji comparison ----
        Column {
            width: parent.width
            spacing: Kirigami.Units.largeSpacing
            visible: dlg.sasState === "emoji"

            Controls.Label {
                textFormat: Text.PlainText   // security review 2026-10-26 (M7): never markup
                width: parent.width
                wrapMode: Text.WordWrap
                text: dlg.sasPeer.length > 0
                      ? "Confirm these emoji appear in the same order on " + dlg.sasPeer + "."
                      : dlg.sasNote
            }
            Grid {
                anchors.horizontalCenter: parent.horizontalCenter
                columns: 4
                spacing: Kirigami.Units.largeSpacing
                Repeater {
                    model: dlg.emojiList
                    delegate: Column {
                        required property var modelData
                        spacing: 0
                        Controls.Label {
                            textFormat: Text.PlainText   // security review 2026-10-26 (M7): never markup
                            anchors.horizontalCenter: parent.horizontalCenter
                            text: parent.modelData.e
                            font.pointSize: 24 * Th.textScale
                        }
                        Controls.Label {
                            textFormat: Text.PlainText   // security review 2026-10-26 (M7): never markup
                            anchors.horizontalCenter: parent.horizontalCenter
                            text: parent.modelData.name
                            color: Th.dialogHintFg
                        }
                    }
                }
            }
            ThButton {
                width: parent.width
                highlighted: true
                enabled: !dlg.held
                text: qsTr("They match")
                onClicked: dlg.sasConfirmed()
            }
            ThButton {
                width: parent.width
                flat: true
                enabled: !dlg.held
                text: qsTr("They don't match")
                onClicked: dlg.sasMismatched()
            }
        }

        // ---- Terminal states ----
        Column {
            width: parent.width
            spacing: Kirigami.Units.smallSpacing
            visible: dlg.sasState === "done" || dlg.sasState === "cancelled"

            Controls.Label {
                textFormat: Text.PlainText   // security review 2026-10-26 (M7): never markup
                width: parent.width
                wrapMode: Text.WordWrap
                text: dlg.sasNote
                color: dlg.sasState === "done" ? Th.dialogSuccessFg
                                               : Th.dialogErrorFg
            }
            ThButton {
                width: parent.width
                visible: dlg.sasState === "cancelled"
                enabled: !dlg.held
                text: "Try again"
                onClicked: dlg.useAnotherDeviceRequested()
            }
            // Offered when nothing can vouch for this device. Without it such an account
            // is a dead end — no key to recover with, and no verified device to compare
            // emoji against.
            // Uploading cross-signing keys is a protected action, so the server asks
            // for the password. Nothing else here needs it, which is why it lives with
            // this button rather than in the main flow.
            Controls.Label {
                width: parent.width
                wrapMode: Text.WordWrap
                visible: dlg.sasState === "cancelled" && dlg.canBootstrap
                color: Th.dialogHintFg
                text: qsTr("Setting this up needs your account password — the server asks for it before it will trust new keys.")
            }
            ThTextField {
                id: pwField
                width: parent.width
                visible: dlg.sasState === "cancelled" && dlg.canBootstrap
                placeholderText: qsTr("Account password")
                echoMode: TextInput.Password
                onAccepted: if (text.length > 0) dlg.setUpRecoveryRequested(text)
            }
            ThButton {
                width: parent.width
                visible: dlg.sasState === "cancelled" && dlg.canBootstrap
                highlighted: true
                enabled: pwField.text.length > 0
                text: qsTr("Set up encryption on this device")
                onClicked: dlg.setUpRecoveryRequested(pwField.text)
            }
            ThButton {
                width: parent.width
                flat: true
                visible: dlg.offersStartOver && dlg.sasState === "cancelled"
                enabled: !dlg.held && !dlg.busy
                text: qsTr("No other device? Use your Security Key")
                onClicked: dlg.wayOut("key")
            }
            ThButton {
                width: parent.width
                flat: true
                visible: dlg.offersStartOver && dlg.sasState === "cancelled"
                enabled: !dlg.held && !dlg.busy
                text: qsTr("Lost your Security Key? Start over")
                onClicked: dlg.wayOut("start-over")
            }
        }

        // ---- Recovery setup ----
        Column {
            width: parent.width
            spacing: Kirigami.Units.largeSpacing
            visible: dlg.sasState === "recovery-working"
            ThBusyIndicator {   // 11.0 (GPU.md §2.5): still — it steps with each recovery note
                anchors.horizontalCenter: parent.horizontalCenter
                running: parent.visible
                size: 48
                color: Th.loaderSpinnerFg
                progress: dlg.sasNote
            }
            Controls.Label {
                textFormat: Text.PlainText   // security review 2026-10-26 (M7): never markup
                width: parent.width
                wrapMode: Text.WordWrap
                horizontalAlignment: Text.AlignHCenter
                text: dlg.sasNote
            }
        }

        Column {
            width: parent.width
            spacing: Kirigami.Units.smallSpacing
            visible: dlg.sasState === "recovery-done"
            Controls.Label {
                textFormat: Text.PlainText   // security review 2026-10-26 (M7): never markup
                width: parent.width
                wrapMode: Text.WordWrap
                text: dlg.sasNote
                color: Th.dialogSuccessFg
            }
            // Selectable, not a plain Label: the user has to be able to copy this, and
            // it is shown exactly once.
            Controls.TextArea {
                id: keyArea
                width: parent.width
                readOnly: true
                selectByMouse: true
                wrapMode: TextEdit.WrapAnywhere
                text: dlg.recoveryKey
                font.family: Th.fontMono
            }
            Row {
                spacing: Kirigami.Units.smallSpacing
                ThButton {
                    app: dlg.app
                    text: qsTr("Copy key")
                    onClicked: {
                        if (dlg.app && dlg.app.copyToClipboard) dlg.app.copyToClipboard(dlg.recoveryKey)
                        else { keyArea.selectAll(); keyArea.copy(); keyArea.deselect() }
                        if (dlg.app && dlg.app.showPassiveNotification) dlg.app.showPassiveNotification(qsTr("Security Key copied — paste it somewhere safe"), "short")
                    }
                }
                // L1 A28.1: the key as a file (Tin Hat Web's Download: tinhat-security-key.txt, the same text)
                ThButton {
                    app: dlg.app
                    text: "Save as file…"
                    icon.name: "document-save-symbolic"
                    onClicked: { keyFileDialog.selectedFile = keyFileDialog.currentFolder + "/tinhat-security-key.txt"; keyFileDialog.open() }
                }
            }
            FileDialog {
                id: keyFileDialog
                title: qsTr("Save your Security Key")
                fileMode: FileDialog.SaveFile
                nameFilters: ["Text files (*.txt)"]
                onAccepted: dlg.saveKeyRequested(decodeURIComponent(String(selectedFile)))
            }
            Controls.CheckBox {
                id: savedCheck
                width: parent.width
                text: qsTr("I've saved this key somewhere safe")
                checked: false
            }
        }
    }
}
