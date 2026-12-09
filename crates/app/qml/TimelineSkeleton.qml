// TimelineSkeleton.qml — UI audit ws02: placeholder rows at the top of the loaded history while older history exists.
// They stand where the next page will land, so a reader who reaches the top sees rows-to-come instead of a hard stop
// and a spinner; when the page lands the rows take their place (TimelineAnchor holds the reader's own rows still).
// Shaped like the timeline's rows (avatar, name line, a bubble of two or three lines), painted with the theme's own
// tokens (bubble.other.* for the bubble, bubble.image.loading.bg for the bars: the "still loading" wash), so every
// theme draws them in its own colours. While a page is loading they breathe (opacity, Motion.durVeryLong steps); with
// reduced motion (the app's switch or the platform's: Motion.animate) or an unfocused window they stay still.
// Not read out (the "Loading older messages" busy mark carries the screen-reader name).
import QtQuick
import org.kde.kirigami as Kirigami

Item {
    id: skel
    property bool loading: false
    property int rows: 3
    readonly property real rowH: Kirigami.Units.gridUnit * 3.6
    implicitHeight: rows * rowH + Kirigami.Units.smallSpacing * 2
    Accessible.ignored: true

    Column {
        id: rowsCol
        x: Kirigami.Units.smallSpacing
        y: Kirigami.Units.smallSpacing
        width: parent.width - 2 * Kirigami.Units.smallSpacing
        opacity: 1
        Repeater {
            model: skel.rows
            delegate: Item {
                id: skelRow
                required property int index
                width: rowsCol.width
                height: skel.rowH
                // the widths vary row to row like real messages do (fixed, so nothing jitters between pages)
                readonly property var shape: [[0.46, 0.30], [0.62, 0.44, 0.24], [0.38, 0.52]][index % 3]
                Rectangle {   // avatar
                    id: av
                    x: 0; y: Kirigami.Units.smallSpacing
                    width: Kirigami.Units.gridUnit * 2; height: width; radius: width / 2
                    color: Th.bubbleImageLoadingBg
                }
                Rectangle {   // name line
                    x: av.width + Kirigami.Units.largeSpacing; y: av.y + 2
                    width: Kirigami.Units.gridUnit * 5; height: Kirigami.Units.gridUnit * 0.55; radius: height / 2
                    color: Th.bubbleImageLoadingBg
                }
                Rectangle {   // the bubble with two or three text bars
                    id: bub
                    x: av.width + Kirigami.Units.largeSpacing
                    y: av.y + Kirigami.Units.gridUnit * 0.95
                    width: Math.max(Kirigami.Units.gridUnit * 6, (rowsCol.width - x) * 0.74 * skelRow.shape[0])
                    height: skel.rowH - y - Kirigami.Units.smallSpacing * 2
                    radius: Kirigami.Units.gridUnit * 0.6
                    color: Th.bubbleOtherBg
                    border.width: 1
                    border.color: Th.bubbleOtherBorder
                    Column {
                        anchors.left: parent.left; anchors.leftMargin: Kirigami.Units.largeSpacing
                        anchors.verticalCenter: parent.verticalCenter
                        spacing: Kirigami.Units.smallSpacing
                        Repeater {
                            model: skelRow.shape.length - 1
                            delegate: Rectangle {
                                required property int index
                                width: Math.max(Kirigami.Units.gridUnit * 3, (bub.width - Kirigami.Units.largeSpacing * 2) * (index === 0 ? 0.9 : 0.6))
                                height: Kirigami.Units.gridUnit * 0.5; radius: height / 2
                                color: Th.bubbleImageLoadingBg
                            }
                        }
                    }
                }
            }
        }
        // breathing while a page loads; still with reduced motion (Motion.animate off → durations 0, nothing loops)
        SequentialAnimation on opacity {
            id: breathe
            running: skel.loading && skel.visible && Motion.animate
            loops: Animation.Infinite
            NumberAnimation { to: 0.45; duration: Motion.durVeryLong; easing.type: Easing.InOutSine }
            NumberAnimation { to: 1.0; duration: Motion.durVeryLong; easing.type: Easing.InOutSine }
            onRunningChanged: if (!running) rowsCol.opacity = 1
        }
    }
}
