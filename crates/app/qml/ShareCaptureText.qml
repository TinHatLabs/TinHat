// ShareCaptureText — the words of Settings → Calls → Screen capture (12.2.2 Linux; 12.2.3 item G Windows) and Capture
// method (Windows only, item G). Logic only; SettingsWindow.qml draws it. Checked by scripts/share-capture-text-test.qml
// (run by scripts/qml-lint.sh). Windows: Compatible = the 12.2.2 share path (CUDA scale first + CUDA NVENC session,
// crates/streamer share_choice.rs, unit-tested there). macOS and anything else: neither row.
//   os = Qt.platform.os; mode = the saved Screen capture tag; autoApi = what "Automatic" capture method means today
//   ("dxgi" | "wgc": callctl.shareCaptureApiAuto(), the one constant AUTO_MONITOR_CAPTURE_WGC).
import QtQml

QtObject {
    property string os: ""
    property string mode: "auto"
    property string autoApi: "dxgi"
    readonly property bool linux: os === "linux"
    readonly property bool windows: os === "windows"

    // Screen capture
    readonly property bool captureShown: linux || windows
    readonly property string captureDescription: linux
        ? qsTr("Zero-copy hands the picture over on the GPU, so the desktop does less work next to a game (KDE Plasma, measured with NVIDIA). If it cannot start, the share uses the standard capture and says so. Automatic uses it on KDE Plasma when every screen is connected to an NVIDIA graphics card.")
        : windows
        ? qsTr("Automatic hands the picture to an NVIDIA graphics card's encoder the newer way, which takes less from a game. If a share shows odd colours or stripes, or stops by itself, choose Compatible: it shares the way Tin Hat 12.2.2 did. With other graphics cards both work the same.")
        : ""
    readonly property var captureModel: linux
        ? [ { label: qsTr("Automatic"),  tag: "auto" },
            { label: qsTr("Zero-copy"),  tag: "zerocopy" },
            { label: qsTr("Compatible"), tag: "compatible" } ]
        : [ { label: qsTr("Automatic"),  tag: "auto" },
            { label: qsTr("Compatible"), tag: "compatible" } ]
    function captureIndex(tag) {
        for (var i = 0; i < captureModel.length; i++) if (captureModel[i].tag === tag) return i
        return 0
    }

    // Capture method (how a whole screen is copied; a single window always uses Windows Graphics Capture)
    readonly property bool apiShown: windows
    // Compatible keeps 12.2.2's Desktop Duplication when the capture method is Automatic
    readonly property string autoApiNow: mode === "compatible" ? "dxgi" : (autoApi === "wgc" ? "wgc" : "dxgi")
    readonly property string apiDescription: qsTr("Automatic is the normal choice. Pick Windows Graphics Capture if your game slows to a crawl while you share: usually an older game in windowed or borderless mode. If people watching say the picture stutters, try the other method: which one looks smoother depends on the game. Sharing a single window always uses Windows Graphics Capture.")
    readonly property var apiModel: [
        { label: "Automatic (" + (autoApiNow === "wgc" ? "Windows Graphics Capture" : "Desktop Duplication") + ")", tag: "auto" },
        { label: qsTr("Windows Graphics Capture"), tag: "wgc" },
        { label: qsTr("Desktop Duplication"),      tag: "dxgi" } ]
    function apiIndex(tag) {
        for (var i = 0; i < apiModel.length; i++) if (apiModel[i].tag === tag) return i
        return 0
    }
}
