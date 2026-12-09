// ShareEncoderText — the words for the screen-share encoder (12.2.3, "honest encoder text"): what Settings → Calls →
// Encoder and the share quality menu say, from the hardware share encoder this PC really has (`callctl.shareHwEncoder`,
// the share ladder's own answer: crates/streamer lk_publish.rs ShareHwEncoder). Logic only; SettingsWindow.qml and
// Main.qml draw it. Checked by scripts/share-encoder-text-test.qml (run by scripts/qml-lint.sh).
//   hw = "nvenc-av1" | "nvenc-h264" | "vaapi-h264" | "none"; "" = not checked yet (the probe runs on first open).
// Without a hardware encoder every choice ends on VP9 on the CPU (Force H.264 too: the ladder never pins software
// H.264), so the menu drops Force H.264 and names the two VP9 ways instead. The GPU encoder effort only reaches NVENC.
import QtQml

QtObject {
    property string hw: ""
    readonly property bool known: hw.length > 0
    readonly property bool noHardware: hw === "none"
    // GPU encoder effort (12.2.2) is an NVENC setting: shown only where NVENC encodes the share
    readonly property bool effortApplies: hw === "nvenc-av1" || hw === "nvenc-h264"
    // Force H.264 is a real choice only where the best is AV1 (elsewhere it is the same encoder, or VP9 on the CPU)
    readonly property bool forceH264Applies: hw === "nvenc-av1"

    // what the GPU choice uses on this PC
    readonly property string gpuName: hw === "nvenc-av1" ? "GPU · AV1 (NVIDIA)"
                                    : hw === "nvenc-h264" ? "GPU · H.264 (NVIDIA)"
                                    : hw === "vaapi-h264" ? "GPU · H.264 (VA-API)"
                                    : "GPU"

    // Settings → Calls → Encoder: the row's description
    readonly property string settingsDescription:
          hw === "nvenc-av1" ? qsTr("This PC encodes shares on its NVIDIA GPU with AV1 (H.264 while someone watches in a browser). VP9 runs on the CPU and keeps text sharpest.")
        : hw === "nvenc-h264" ? qsTr("This PC encodes shares on its NVIDIA GPU with H.264. VP9 runs on the CPU and keeps text sharpest.")
        : hw === "vaapi-h264" ? qsTr("This PC encodes shares on its GPU with H.264 (VA-API). VP9 runs on the CPU and keeps text sharpest.")
        : hw === "none" ? qsTr("This PC has no GPU encoder Tin Hat can use yet, so screen shares are encoded on the CPU with VP9 (about 2 CPU cores). Sharpest also does the picture scaling on the CPU.")
        : qsTr("Checking this PC's encoder…")

    // Settings → Calls → Encoder: the choices (code = callctl.applyShareEncoder)
    readonly property var settingsModel: noHardware
        ? [ { label: qsTr("Automatic · VP9 (CPU)"), tag: "nvenc", code: 0 },
            { label: qsTr("Sharpest · VP9 (CPU)"),  tag: "vp9",   code: 1 } ]
        : [ { label: known ? gpuName : qsTr("GPU (best)"), tag: "nvenc", code: 0 },
            { label: qsTr("VP9 (CPU)"), tag: "vp9", code: 1 } ]
          .concat(forceH264Applies ? [ { label: qsTr("GPU · force H.264"), tag: "h264", code: 2 } ] : [])

    // the share quality menu: the "Encoder (advanced)" rows (tag = the saved choice, code = applyShareEncoder)
    readonly property var menuModel: noHardware
        ? [ { label: qsTr("Automatic · VP9 (CPU)"),                     tag: "nvenc", code: 0 },
            { label: qsTr("Sharpest · VP9 (CPU) — best for text/docs"), tag: "vp9",   code: 1 } ]
        : [ { label: known ? gpuName + " · best" : "GPU · best", tag: "nvenc", code: 0 },
            { label: qsTr("Sharpest · VP9 (CPU) — best for text/docs"), tag: "vp9",   code: 1 } ]
          .concat(forceH264Applies ? [ { label: qsTr("GPU · force H.264 (compat)"), tag: "h264", code: 2 } ] : [])

    // The menu draws its rows from a FIXED list of slots: a Repeater inside a Menu puts delegates made after the menu
    // was built at the wrong place (the rows came out at the top of the submenu once the probe answered), so the
    // slots never change and each one shows or hides. menuRow(tag) = that slot's row, or null when it isn't offered.
    readonly property var menuSlots: ["nvenc", "vp9", "h264"]
    function menuRow(tag) {
        for (var i = 0; i < menuModel.length; i++) if (menuModel[i].tag === tag) return menuModel[i]
        return null
    }

    // the menu's note above those rows ("" = none)
    readonly property string menuNote: noHardware
        ? qsTr("No GPU encoder Tin Hat can use here yet: shares use VP9 on the CPU (about 2 CPU cores).")
        : ""

    // which row the saved choice (callctl share quality's encoder tag) shows as picked. A saved "h264" where Force
    // H.264 is not offered: without a hardware encoder it encodes like Sharpest (VP9, CPU scaling), with one it is the
    // GPU's own H.264 = the first row.
    function rowTag(enc) {
        if (enc === "vp9") return "vp9"
        if (enc === "h264") return forceH264Applies ? "h264" : (noHardware ? "vp9" : "nvenc")
        return "nvenc"
    }
    function settingsIndex(enc) {
        var t = rowTag(enc)
        for (var i = 0; i < settingsModel.length; i++) if (settingsModel[i].tag === t) return i
        return 0
    }
}
