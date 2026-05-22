import QtQuick 2.5
import QtQuick.Controls 2.5
import net.asivery.AppLoad 1.0
import net.asivery.ApploadUtils

Rectangle {
    id: root
    anchors.fill: parent
    color: "white"

    // Frontend ↔ Backend message types (must match crates/rmtimeline-backend/src/main.rs::msg)
    readonly property int msgListNotebooks: 1
    readonly property int msgListPages:     2
    readonly property int msgApplyPlan:     3
    readonly property int msgPrepareReview: 4
    readonly property int msgRestoreBackup: 5
    readonly property int msgGetStrokes:    6
    readonly property int msgStatus:         110
    readonly property int msgNotebookList:   120
    readonly property int msgPageList:       121
    readonly property int msgApplyResult:    130
    readonly property int msgPrepareResult:  131
    readonly property int msgRestoreResult:  132
    readonly property int msgStrokesResult:  140
    readonly property int msgError:          199

    // rMPP page dimensions (px). v6 Line v2 has x centred, so on-disk x is in
    // [-pageWidth/2, +pageWidth/2]; we shift by +pageWidth/2 before drawing.
    readonly property real pageWidth:  1620
    readonly property real pageHeight: 2160

    // Screen state: 0 = notebooks, 1 = pages, 2 = detail, 3 = result
    property int currentScreen: 0
    property string status: "(connecting to backend...)"
    property var notebooks: []
    property var pages: []
    property string selectedNotebookUuid: ""
    property string selectedNotebookName: ""
    property var selectedPage: null
    property string applyResultMessage: ""
    property string applyResultHint: ""

    // Stroke geometry returned by the backend for the selected page. Each
    // entry is { item_id:[u8,u64], color:int, tool:int, points:[x0,y0,x1,y1,...] }
    property var strokes: []
    // How many strokes (in chronological order) the user wants visible right
    // now. Drives the scrubber and the Canvas repaint.
    property int scrubIndex: 0

    // Axis-aligned bounding box of all strokes on the current page, computed
    // when `strokes` changes. Used by the Canvas to fit-to-content so a small
    // drawing in the corner of a page fills the preview instead of being
    // dwarfed by empty paper. Kept stable across scrubbing — we don't want
    // the view to zoom in/out as strokes appear and disappear.
    property var strokeBBox: computeStrokeBBox(strokes)

    function computeStrokeBBox(strokes) {
        var minX = Infinity, maxX = -Infinity, minY = Infinity, maxY = -Infinity
        for (var i = 0; i < strokes.length; i++) {
            var pts = strokes[i].points
            for (var j = 0; j < pts.length; j += 2) {
                var x = pts[j], y = pts[j+1]
                if (x < minX) minX = x
                if (x > maxX) maxX = x
                if (y < minY) minY = y
                if (y > maxY) maxY = y
            }
        }
        if (!isFinite(minX)) {
            // Fall back to the full rMPP page when there are no strokes.
            return { minX: -pageWidth / 2, maxX: pageWidth / 2, minY: 0, maxY: pageHeight }
        }
        return { minX: minX, maxX: maxX, minY: minY, maxY: maxY }
    }

    signal close
    function unloading() { console.log("RMTimeline unloading"); }

    AppLoad {
        id: appload
        applicationID: "rmtimeline"
        onMessageReceived: (type, contents) => {
            switch (type) {
            case root.msgStatus:
                root.status = contents
                // Auto-load notebooks when backend says it's ready.
                if (contents.indexOf("ready") !== -1)
                    appload.sendMessage(root.msgListNotebooks, "")
                break
            case root.msgNotebookList:
                try {
                    root.notebooks = JSON.parse(contents)
                    root.status = root.notebooks.length + " notebook(s)"
                    root.currentScreen = 0
                } catch (e) {
                    root.status = "bad notebook list JSON: " + e
                }
                break
            case root.msgPageList:
                try {
                    root.pages = JSON.parse(contents)
                    root.status = root.pages.length + " page(s) in " + root.selectedNotebookName
                    root.currentScreen = 1
                } catch (e) {
                    root.status = "bad page list JSON: " + e
                }
                break
            case root.msgApplyResult:
                try {
                    var r = JSON.parse(contents)
                    root.applyResultMessage = (r.success ? "OK: " : "FAILED: ") + r.message
                    root.applyResultHint = "Close the app and open the notebook in xochitl to see your stages."
                } catch (e) {
                    root.applyResultMessage = "Reply JSON parse error: " + e
                    root.applyResultHint = ""
                }
                root.currentScreen = 3
                break
            case root.msgPrepareResult:
                try {
                    var rp = JSON.parse(contents)
                    root.applyResultMessage = (rp.success ? "OK: " : "FAILED: ") + rp.message
                    root.applyResultHint = "Close the app, open the notebook in xochitl, and toggle off layers until only the strokes through your intended cut remain. Note that index, come back, type it into Cuts, and tap Apply."
                } catch (e) {
                    root.applyResultMessage = "Prepare reply JSON parse error: " + e
                    root.applyResultHint = ""
                }
                root.currentScreen = 3
                break
            case root.msgRestoreResult:
                try {
                    var rr = JSON.parse(contents)
                    root.applyResultMessage = (rr.success ? "OK: " : "FAILED: ") + rr.message
                    root.applyResultHint = "The page is back to its original state. The .rmtimeline.bak file is still on disk."
                } catch (e) {
                    root.applyResultMessage = "Restore reply JSON parse error: " + e
                    root.applyResultHint = ""
                }
                root.currentScreen = 3
                break
            case root.msgStrokesResult:
                try {
                    root.strokes = JSON.parse(contents)
                    root.scrubIndex = root.strokes.length
                    root.status = "loaded " + root.strokes.length + " strokes"
                } catch (e) {
                    root.status = "bad strokes JSON: " + e
                    root.strokes = []
                    root.scrubIndex = 0
                }
                break
            case root.msgError:
                root.status = "ERROR: " + contents
                break
            }
        }
    }

    // ─── Top bar ────────────────────────────────────────────────────────────
    Rectangle {
        id: topBar
        anchors.top: parent.top
        anchors.left: parent.left
        anchors.right: parent.right
        height: 100
        color: "white"
        border.width: 0

        Text {
            anchors.left: parent.left
            anchors.leftMargin: 30
            anchors.verticalCenter: parent.verticalCenter
            text: "RMTimeline"
            font.pointSize: 36
            font.bold: true
        }
        Text {
            anchors.right: parent.right
            anchors.rightMargin: 30
            anchors.verticalCenter: parent.verticalCenter
            text: root.status
            font.pointSize: 16
            color: "#666"
        }
        Rectangle { anchors.left: parent.left; anchors.right: parent.right; anchors.bottom: parent.bottom; height: 2; color: "black" }
    }

    // ─── Content area ───────────────────────────────────────────────────────
    Item {
        anchors.top: topBar.bottom
        anchors.left: parent.left
        anchors.right: parent.right
        anchors.bottom: bottomBar.top
        anchors.margins: 20

        // SCREEN 0 — Notebook list
        Item {
            anchors.fill: parent
            visible: root.currentScreen === 0

            Text {
                id: nbHeader
                text: "Pick a notebook  (" + root.notebooks.length + ")"
                font.pointSize: 22
                font.bold: true
            }
            GridView {
                id: notebookGrid
                anchors.top: nbHeader.bottom
                anchors.topMargin: 16
                anchors.left: parent.left
                anchors.right: parent.right
                anchors.bottom: parent.bottom
                model: root.notebooks
                clip: true
                cellWidth: 380
                cellHeight: 120

                delegate: Item {
                    width: notebookGrid.cellWidth
                    height: notebookGrid.cellHeight

                    Rectangle {
                        anchors.fill: parent
                        anchors.margins: 8
                        border.width: 2
                        border.color: "black"
                        color: "white"
                        radius: 6

                        Column {
                            anchors.left: parent.left
                            anchors.right: parent.right
                            anchors.verticalCenter: parent.verticalCenter
                            anchors.leftMargin: 20
                            anchors.rightMargin: 20
                            spacing: 12

                            Text {
                                width: parent.width
                                text: modelData.name
                                font.pointSize: 22
                                font.bold: true
                                elide: Text.ElideRight
                                wrapMode: Text.NoWrap
                            }
                            Text {
                                width: parent.width
                                text: modelData.page_count + " page" + (modelData.page_count === 1 ? "" : "s")
                                font.pointSize: 16
                                color: "#555"
                            }
                        }

                        MouseArea {
                            anchors.fill: parent
                            onClicked: () => {
                                root.selectedNotebookUuid = modelData.uuid
                                root.selectedNotebookName = modelData.name
                                root.pages = []
                                root.status = "loading pages..."
                                appload.sendMessage(root.msgListPages, modelData.uuid)
                            }
                        }
                    }
                }
            }
        }

        // SCREEN 1 — Page list
        Item {
            anchors.fill: parent
            visible: root.currentScreen === 1

            Text {
                id: pgHeader
                text: "Pick a page in " + root.selectedNotebookName
                font.pointSize: 22
                font.bold: true
            }
            ListView {
                anchors.top: pgHeader.bottom
                anchors.topMargin: 16
                anchors.left: parent.left
                anchors.right: parent.right
                anchors.bottom: parent.bottom
                model: root.pages
                clip: true
                spacing: 6

                delegate: Rectangle {
                    width: ListView.view.width
                    height: 220
                    border.width: 2
                    border.color: "black"
                    color: "white"

                    Image {
                        id: thumb
                        anchors.left: parent.left
                        anchors.top: parent.top
                        anchors.bottom: parent.bottom
                        anchors.margins: 6
                        width: height * (1404.0/1872.0) // rMPP aspect approximation
                        fillMode: Image.PreserveAspectFit
                        source: "file://" + modelData.thumbnail_path
                        asynchronous: true
                    }
                    Column {
                        anchors.left: thumb.right
                        anchors.leftMargin: 24
                        anchors.verticalCenter: parent.verticalCenter
                        spacing: 6
                        Text { text: "Page " + modelData.page_number; font.pointSize: 22; font.bold: true }
                        Text { text: modelData.stroke_count + " visible stroke" + (modelData.stroke_count === 1 ? "" : "s"); font.pointSize: 18 }
                        Text { text: modelData.layer_count + " existing layer" + (modelData.layer_count === 1 ? "" : "s"); font.pointSize: 18; color: "#555" }
                    }
                    MouseArea {
                        anchors.fill: parent
                        onClicked: () => {
                            root.selectedPage = modelData
                            root.strokes = []
                            root.scrubIndex = 0
                            root.status = "loading strokes..."
                            appload.sendMessage(root.msgGetStrokes, JSON.stringify({
                                notebook_uuid: root.selectedNotebookUuid,
                                page_uuid: modelData.page_uuid
                            }))
                            root.currentScreen = 2
                        }
                    }
                }
            }
        }

        // SCREEN 2 — Detail / scrub + apply
        Item {
            anchors.fill: parent
            visible: root.currentScreen === 2

            // Top header
            Text {
                id: detailHeader
                text: "Page " + (root.selectedPage ? root.selectedPage.page_number : "?") +
                      "  ·  showing " + root.scrubIndex + " / " + root.strokes.length + " strokes"
                font.pointSize: 22
                font.bold: true
            }

            // Stroke canvas — fills most of the screen above the form
            Rectangle {
                id: canvasFrame
                anchors.top: detailHeader.bottom
                anchors.topMargin: 12
                anchors.left: parent.left
                anchors.right: parent.right
                height: 950
                border.width: 2
                border.color: "black"
                color: "white"

                Canvas {
                    id: pageCanvas
                    anchors.fill: parent
                    anchors.margins: 4
                    renderTarget: Canvas.Image
                    renderStrategy: Canvas.Cooperative

                    onPaint: {
                        var ctx = getContext("2d")
                        ctx.fillStyle = "white"
                        ctx.fillRect(0, 0, width, height)

                        var strokes = root.strokes
                        if (!strokes || strokes.length === 0) return

                        // Fit-to-content: use the full-page bbox of every stroke so the
                        // preview zooms onto where the user actually drew, with a small
                        // margin around the bounding box.
                        var bbox = root.strokeBBox
                        var padPx = 30
                        var bboxW = Math.max(1, bbox.maxX - bbox.minX)
                        var bboxH = Math.max(1, bbox.maxY - bbox.minY)
                        var availW = width  - 2 * padPx
                        var availH = height - 2 * padPx
                        var s = Math.min(availW / bboxW, availH / bboxH)
                        var drawnW = bboxW * s
                        var drawnH = bboxH * s
                        var offsetX = (width  - drawnW) / 2 - bbox.minX * s
                        var offsetY = (height - drawnH) / 2 - bbox.minY * s

                        ctx.lineCap   = "round"
                        ctx.lineJoin  = "round"
                        ctx.lineWidth = 2

                        var n = Math.min(root.scrubIndex, strokes.length)
                        for (var i = 0; i < n; i++) {
                            var st = strokes[i]
                            var pts = st.points
                            if (!pts || pts.length < 4) continue
                            ctx.strokeStyle = colorForStroke(st)
                            ctx.beginPath()
                            for (var j = 0; j < pts.length; j += 2) {
                                var x = pts[j]   * s + offsetX
                                var y = pts[j+1] * s + offsetY
                                if (j === 0) ctx.moveTo(x, y)
                                else         ctx.lineTo(x, y)
                            }
                            ctx.stroke()
                        }
                    }

                    function colorForStroke(st) {
                        // PenColor enum: 0=Black, 1=Gray, 2=White, 3=Yellow, 4=Green,
                        // 5=Pink, 6=Blue, 7=Red, 8=GrayOverlap, 9=Highlight,
                        // 10=Green2, 11=Cyan, 12=Magenta, 13=Yellow2.
                        switch (st.color) {
                        case 1: return "#888888"
                        case 3: return "#d4b800"
                        case 4: return "#3a8836"
                        case 5: return "#f06292"
                        case 6: return "#1976d2"
                        case 7: return "#c62828"
                        case 9: return "#fbc02d"
                        case 10: return "#43a047"
                        case 11: return "#00acc1"
                        case 12: return "#ad1457"
                        case 13: return "#fdd835"
                        default: return "black"
                        }
                    }

                    Connections {
                        target: root
                        function onStrokesChanged()    { pageCanvas.requestPaint() }
                        function onScrubIndexChanged() { pageCanvas.requestPaint() }
                        function onStrokeBBoxChanged() { pageCanvas.requestPaint() }
                    }
                }
            }

            // Scrub slider — finger-sized track and handle for the e-ink touch surface.
            Item {
                id: scrubberRow
                anchors.top: canvasFrame.bottom
                anchors.topMargin: 18
                anchors.left: parent.left
                anchors.right: parent.right
                height: 120

                // -10 / -1 / +1 / +10 stepper buttons for precise positioning,
                // since fine control on a touch slider over 100+ strokes is hard.
                Row {
                    id: leftSteppers
                    anchors.left: parent.left
                    anchors.verticalCenter: parent.verticalCenter
                    spacing: 10
                    Repeater {
                        model: [["−10", -10], ["−1", -1]]
                        delegate: Rectangle {
                            width: 90; height: 90
                            border.width: 2; border.color: "black"; radius: 8
                            color: "white"
                            Text {
                                anchors.centerIn: parent
                                text: modelData[0]
                                font.pointSize: 26
                                font.bold: true
                            }
                            MouseArea {
                                anchors.fill: parent
                                onClicked: () => {
                                    var v = root.scrubIndex + modelData[1]
                                    if (v < 0) v = 0
                                    if (v > root.strokes.length) v = root.strokes.length
                                    root.scrubIndex = v
                                }
                            }
                        }
                    }
                }
                Row {
                    id: rightSteppers
                    anchors.right: parent.right
                    anchors.verticalCenter: parent.verticalCenter
                    spacing: 10
                    Repeater {
                        model: [["+1", 1], ["+10", 10]]
                        delegate: Rectangle {
                            width: 90; height: 90
                            border.width: 2; border.color: "black"; radius: 8
                            color: "white"
                            Text {
                                anchors.centerIn: parent
                                text: modelData[0]
                                font.pointSize: 26
                                font.bold: true
                            }
                            MouseArea {
                                anchors.fill: parent
                                onClicked: () => {
                                    var v = root.scrubIndex + modelData[1]
                                    if (v < 0) v = 0
                                    if (v > root.strokes.length) v = root.strokes.length
                                    root.scrubIndex = v
                                }
                            }
                        }
                    }
                }

                Slider {
                    id: scrubber
                    anchors.left: leftSteppers.right
                    anchors.right: rightSteppers.left
                    anchors.leftMargin: 24
                    anchors.rightMargin: 24
                    anchors.verticalCenter: parent.verticalCenter
                    height: 100
                    from: 0
                    to: Math.max(1, root.strokes.length)
                    stepSize: 1
                    value: root.scrubIndex
                    snapMode: Slider.SnapAlways
                    onValueChanged: root.scrubIndex = Math.round(value)

                    // Big, e-ink-friendly track + handle.
                    background: Rectangle {
                        x: scrubber.leftPadding
                        y: scrubber.topPadding + scrubber.availableHeight / 2 - height / 2
                        implicitWidth: 200
                        implicitHeight: 28
                        width: scrubber.availableWidth
                        height: implicitHeight
                        radius: 14
                        color: "#e0e0e0"
                        border.width: 2
                        border.color: "black"

                        Rectangle {
                            width: scrubber.visualPosition * parent.width
                            height: parent.height
                            color: "#666"
                            radius: 14
                        }
                    }
                    handle: Rectangle {
                        x: scrubber.leftPadding + scrubber.visualPosition * (scrubber.availableWidth - width)
                        y: scrubber.topPadding + scrubber.availableHeight / 2 - height / 2
                        implicitWidth: 90
                        implicitHeight: 90
                        radius: 45
                        color: scrubber.pressed ? "#333" : "white"
                        border.color: "black"
                        border.width: 4
                    }
                }
            }

            // Cuts + names text fields
            Row {
                id: formRow
                anchors.top: scrubberRow.bottom
                anchors.topMargin: 18
                spacing: 24

                Column {
                    spacing: 6
                    Text { text: "Cut indices (comma-separated, 1..N-1):"; font.pointSize: 14 }
                    TextField {
                        id: cutsField
                        width: 360; height: 56
                        font.pointSize: 20
                        placeholderText: "e.g. 4,7"
                    }
                }
                Column {
                    spacing: 6
                    Text { text: "Stage names (one more than cuts):"; font.pointSize: 14 }
                    TextField {
                        id: namesField
                        width: 700; height: 56
                        font.pointSize: 20
                        placeholderText: "e.g. Intro,Demo,Wrap"
                    }
                }
                Column {
                    spacing: 6
                    Text { text: "Tip:"; font.pointSize: 14 }
                    Rectangle {
                        width: 280; height: 56
                        border.width: 2; border.color: "black"; color: "white"; radius: 6
                        Text { anchors.centerIn: parent; text: "Use scrub @ " + root.scrubIndex; font.pointSize: 18 }
                        MouseArea {
                            anchors.fill: parent
                            onClicked: () => {
                                if (cutsField.text.length === 0) {
                                    cutsField.text = String(root.scrubIndex)
                                } else {
                                    cutsField.text += "," + root.scrubIndex
                                }
                            }
                        }
                    }
                }
            }

            // Action buttons
            Row {
                anchors.top: formRow.bottom
                anchors.topMargin: 18
                anchors.left: parent.left
                spacing: 18

                Rectangle {
                    width: 220; height: 78
                    color: "white"; border.width: 2; border.color: "black"; radius: 6
                    Text { anchors.centerIn: parent; text: "Apply plan"; font.pointSize: 20; font.bold: true }
                    MouseArea {
                        anchors.fill: parent
                        onClicked: () => {
                            var cuts = cutsField.text.split(",").map(s => parseInt(s.trim())).filter(n => !isNaN(n))
                            var names = namesField.text.split(",").map(s => s.trim()).filter(s => s.length > 0)
                            if (names.length !== cuts.length + 1) {
                                root.status = "ERROR: need " + (cuts.length + 1) + " names for " + cuts.length + " cuts"
                                return
                            }
                            var req = {
                                notebook_uuid: root.selectedNotebookUuid,
                                page_uuid: root.selectedPage.page_uuid,
                                cut_indices: cuts,
                                stage_names: names
                            }
                            root.status = "applying..."
                            appload.sendMessage(root.msgApplyPlan, JSON.stringify(req))
                        }
                    }
                }
                Rectangle {
                    width: 260; height: 78
                    color: "white"; border.width: 2; border.color: "black"; radius: 6
                    Text { anchors.centerIn: parent; text: "Restore backup"; font.pointSize: 18 }
                    MouseArea {
                        anchors.fill: parent
                        onClicked: () => {
                            var req = {
                                notebook_uuid: root.selectedNotebookUuid,
                                page_uuid: root.selectedPage.page_uuid
                            }
                            root.status = "restoring..."
                            appload.sendMessage(root.msgRestoreBackup, JSON.stringify(req))
                        }
                    }
                }
            }
        }

        // SCREEN 3 — Result
        Item {
            anchors.fill: parent
            visible: root.currentScreen === 3

            Column {
                anchors.centerIn: parent
                spacing: 32
                Text {
                    text: root.applyResultMessage
                    font.pointSize: 22
                    horizontalAlignment: Text.AlignHCenter
                    width: 1300
                    wrapMode: Text.WordWrap

                    DisplayMethodArea { anchors.fill: parent; displayMethod: DisplayMethodArea.Fast }
                }
                Text {
                    text: root.applyResultHint
                    font.pointSize: 18
                    color: "#555"
                    horizontalAlignment: Text.AlignHCenter
                    width: 1300
                    wrapMode: Text.WordWrap
                }
            }
        }
    }

    // ─── Bottom bar ─────────────────────────────────────────────────────────
    Rectangle {
        id: bottomBar
        anchors.bottom: parent.bottom
        anchors.left: parent.left
        anchors.right: parent.right
        height: 100
        color: "white"
        Rectangle { anchors.left: parent.left; anchors.right: parent.right; anchors.top: parent.top; height: 2; color: "black" }

        Row {
            anchors.centerIn: parent
            spacing: 30

            // Back button — visible from screen 1 onward
            Rectangle {
                width: 200; height: 70
                color: "white"; border.width: 2; border.color: "black"; radius: 6
                visible: root.currentScreen > 0
                Text { anchors.centerIn: parent; text: "← Back"; font.pointSize: 20 }
                MouseArea {
                    anchors.fill: parent
                    onClicked: () => {
                        if (root.currentScreen === 1) root.currentScreen = 0
                        else if (root.currentScreen === 2) root.currentScreen = 1
                        else if (root.currentScreen === 3) root.currentScreen = 1
                    }
                }
            }

            // Refresh notebooks — visible on screen 0
            Rectangle {
                width: 220; height: 70
                color: "white"; border.width: 2; border.color: "black"; radius: 6
                visible: root.currentScreen === 0
                Text { anchors.centerIn: parent; text: "↻ Refresh"; font.pointSize: 20 }
                MouseArea {
                    anchors.fill: parent
                    onClicked: () => {
                        root.status = "refreshing..."
                        appload.sendMessage(root.msgListNotebooks, "")
                    }
                }
            }

            // Close
            Rectangle {
                width: 200; height: 70
                color: "white"; border.width: 2; border.color: "black"; radius: 6
                Text { anchors.centerIn: parent; text: "Close"; font.pointSize: 20 }
                MouseArea {
                    anchors.fill: parent
                    onClicked: close()
                }
            }
        }
    }
}
