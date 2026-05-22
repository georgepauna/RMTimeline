import QtQuick 2.5
import QtQuick.Controls 2.5
import net.asivery.AppLoad 1.0
import net.asivery.ApploadUtils
import "build_info.js" as Build

Rectangle {
    id: root
    anchors.fill: parent
    color: "white"

    // ──── Backend ↔ Frontend message IDs (must match crates/rmtimeline-backend) ────
    readonly property int msgListNotebooks: 1
    readonly property int msgListPages:     2
    readonly property int msgApplyPlan:     3
    readonly property int msgPrepareReview: 4
    readonly property int msgRestoreBackup: 5
    readonly property int msgGetStrokes:    6
    readonly property int msgApplyLayers:   7
    readonly property int msgStatus:         110
    readonly property int msgNotebookList:   120
    readonly property int msgPageList:       121
    readonly property int msgApplyResult:    130
    readonly property int msgPrepareResult:  131
    readonly property int msgRestoreResult:  132
    readonly property int msgStrokesResult:  140
    readonly property int msgLayersResult:   150
    readonly property int msgError:          199

    readonly property real pageWidth:  1620
    readonly property real pageHeight: 2160

    // Layout: portrait stacks the layer panel below the canvas, landscape puts
    // it on the right. The threshold uses the root rectangle, not the canvas,
    // because the canvas itself is sized based on this decision.
    readonly property bool landscape: width > height

    // ──── Screen state ────
    property int currentScreen: 0
    property string status: "(connecting to backend...)"
    property var notebooks: []
    property var pages: []
    property string selectedNotebookUuid: ""
    property string selectedNotebookName: ""
    property var selectedPage: null
    property string applyResultMessage: ""
    property string applyResultHint: ""

    // ──── Stroke + layer-plan state ────
    property var strokes: []                // backend GET_STROKES result
    property int scrubStart: 0              // current range start (inclusive)
    property int scrubEnd: 0                // current range end (exclusive)
    property var layerPlan: defaultLayerPlan()  // array of { name, visible, ranges: [[s,e], ...] }

    property var strokeBBox: computeStrokeBBox(strokes)

    function defaultLayerPlan() {
        return [
            { name: "Stage 1", visible: true,  ranges: [] },
            { name: "Stage 2", visible: false, ranges: [] }
        ]
    }

    // Build a layer plan from the file's existing layer + parent_id structure.
    // For each existing layer, walks the strokes in file order and groups
    // consecutive strokes with that layer's node_id into half-open ranges.
    function buildLayerPlanFromExisting(layers, strokes) {
        if (!layers || layers.length === 0) return defaultLayerPlan()
        // Map "p1:p2" → layer index in the output plan.
        var idxByKey = {}
        for (var li = 0; li < layers.length; li++) {
            var key = layers[li].node_id[0] + ":" + layers[li].node_id[1]
            idxByKey[key] = li
        }
        var plan = layers.map(function(l) {
            return { name: l.name, visible: l.visible, ranges: [] }
        })
        var currentLayer = -1
        var rangeStart = -1
        for (var i = 0; i < strokes.length; i++) {
            var pKey = strokes[i].parent[0] + ":" + strokes[i].parent[1]
            var layerIdx = idxByKey[pKey]
            if (layerIdx === undefined) layerIdx = -1
            if (layerIdx !== currentLayer) {
                if (currentLayer >= 0 && rangeStart >= 0) {
                    plan[currentLayer].ranges.push([rangeStart, i])
                }
                currentLayer = layerIdx
                rangeStart = (layerIdx >= 0) ? i : -1
            }
        }
        if (currentLayer >= 0 && rangeStart >= 0) {
            plan[currentLayer].ranges.push([rangeStart, strokes.length])
        }
        return plan
    }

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
        if (!isFinite(minX))
            return { minX: -pageWidth/2, maxX: pageWidth/2, minY: 0, maxY: pageHeight }
        return { minX: minX, maxX: maxX, minY: minY, maxY: maxY }
    }

    // ──── Layer-plan mutations ────

    function layerOfStroke(strokeIdx) {
        for (var i = 0; i < layerPlan.length; i++) {
            var ranges = layerPlan[i].ranges
            for (var j = 0; j < ranges.length; j++) {
                if (strokeIdx >= ranges[j][0] && strokeIdx < ranges[j][1])
                    return i
            }
        }
        return -1
    }

    function strokeInCurrentRange(strokeIdx) {
        return strokeIdx >= scrubStart && strokeIdx < scrubEnd
    }

    function addRangeToLayer(layerIndex) {
        if (scrubEnd <= scrubStart) return
        var copy = JSON.parse(JSON.stringify(layerPlan))
        // Remove any overlap with this range across ALL layers (so the new
        // assignment wins and we don't ship overlapping ranges to the backend).
        for (var li = 0; li < copy.length; li++) {
            copy[li].ranges = removeOverlap(copy[li].ranges, scrubStart, scrubEnd)
        }
        copy[layerIndex].ranges.push([scrubStart, scrubEnd])
        copy[layerIndex].ranges = mergeSortRanges(copy[layerIndex].ranges)
        layerPlan = copy
    }

    function removeRange(layerIndex, rangeIndex) {
        var copy = JSON.parse(JSON.stringify(layerPlan))
        copy[layerIndex].ranges.splice(rangeIndex, 1)
        layerPlan = copy
    }

    function removeOverlap(ranges, ns, ne) {
        // Subtract the half-open [ns, ne) from every entry in ranges, splitting
        // entries when the cut bisects them.
        var out = []
        for (var i = 0; i < ranges.length; i++) {
            var s = ranges[i][0], e = ranges[i][1]
            if (e <= ns || s >= ne) { out.push([s, e]); continue }     // disjoint
            if (s < ns)             { out.push([s, ns]) }
            if (e > ne)             { out.push([ne, e]) }
        }
        return out
    }

    function mergeSortRanges(ranges) {
        if (ranges.length <= 1) return ranges
        var sorted = ranges.slice().sort(function(a, b) { return a[0] - b[0] })
        var merged = [sorted[0].slice()]
        for (var i = 1; i < sorted.length; i++) {
            var last = merged[merged.length - 1]
            if (sorted[i][0] <= last[1]) {
                last[1] = Math.max(last[1], sorted[i][1])
            } else {
                merged.push(sorted[i].slice())
            }
        }
        return merged
    }

    function appendNewLayer() {
        var copy = JSON.parse(JSON.stringify(layerPlan))
        copy.push({ name: "Stage " + (copy.length + 1), visible: copy.length === 0, ranges: [] })
        layerPlan = copy
    }

    // Scrubber stepper helpers — clamp to [0, scrubEnd] for start and
    // [scrubStart, strokes.length] for end, so the two handles never cross.
    function adjustStart(delta) {
        var v = scrubStart + delta
        if (v < 0) v = 0
        if (v > scrubEnd) v = scrubEnd
        scrubStart = v
    }
    function adjustEnd(delta) {
        var v = scrubEnd + delta
        if (v < scrubStart) v = scrubStart
        if (v > strokes.length) v = strokes.length
        scrubEnd = v
    }

    function setLayerName(idx, name) {
        var copy = JSON.parse(JSON.stringify(layerPlan))
        copy[idx].name = name
        layerPlan = copy
    }
    function toggleLayerVisible(idx) {
        var copy = JSON.parse(JSON.stringify(layerPlan))
        copy[idx].visible = !copy[idx].visible
        layerPlan = copy
    }
    function deleteLayer(idx) {
        if (layerPlan.length <= 1) return
        var copy = JSON.parse(JSON.stringify(layerPlan))
        copy.splice(idx, 1)
        layerPlan = copy
    }

    signal close
    function unloading() { console.log("RMTimeline unloading") }

    AppLoad {
        id: appload
        applicationID: "rmtimeline"
        onMessageReceived: (type, contents) => {
            switch (type) {
            case root.msgStatus:
                root.status = contents
                if (contents.indexOf("ready") !== -1)
                    appload.sendMessage(root.msgListNotebooks, "")
                break
            case root.msgNotebookList:
                try {
                    root.notebooks = JSON.parse(contents)
                    root.status = root.notebooks.length + " notebook(s)"
                    root.currentScreen = 0
                } catch (e) { root.status = "bad notebook JSON: " + e }
                break
            case root.msgPageList:
                try {
                    root.pages = JSON.parse(contents)
                    root.status = root.pages.length + " page(s) in " + root.selectedNotebookName
                    root.currentScreen = 1
                } catch (e) { root.status = "bad page JSON: " + e }
                break
            case root.msgStrokesResult:
                try {
                    var payload = JSON.parse(contents)
                    root.strokes = payload.strokes || []
                    root.scrubStart = 0
                    root.scrubEnd = root.strokes.length
                    root.layerPlan = buildLayerPlanFromExisting(payload.layers || [], root.strokes)
                    root.status = "loaded " + root.strokes.length + " strokes, " + root.layerPlan.length + " layers"
                } catch (e) { root.status = "bad strokes JSON: " + e; root.strokes = []; root.layerPlan = defaultLayerPlan() }
                break
            case root.msgApplyResult:
            case root.msgLayersResult:
                try {
                    var r = JSON.parse(contents)
                    root.applyResultMessage = (r.success ? "OK: " : "FAILED: ") + r.message
                    root.applyResultHint = "Close the app and open the notebook in xochitl to see your stages."
                } catch (e) { root.applyResultMessage = "JSON parse error: " + e }
                root.currentScreen = 3
                break
            case root.msgPrepareResult:
                try {
                    var rp = JSON.parse(contents)
                    root.applyResultMessage = (rp.success ? "OK: " : "FAILED: ") + rp.message
                    root.applyResultHint = "Close the app, open the notebook in xochitl, toggle layers to find cut points."
                } catch (e) { root.applyResultMessage = "JSON parse error: " + e }
                root.currentScreen = 3
                break
            case root.msgRestoreResult:
                try {
                    var rr = JSON.parse(contents)
                    root.applyResultMessage = (rr.success ? "OK: " : "FAILED: ") + rr.message
                    root.applyResultHint = "The page is back to its original state."
                } catch (e) { root.applyResultMessage = "JSON parse error: " + e }
                root.currentScreen = 3
                break
            case root.msgError:
                root.status = "ERROR: " + contents
                break
            }
        }
    }

    // ──── Top bar ────────────────────────────────────────────────────────────
    Rectangle {
        id: topBar
        anchors.top: parent.top
        anchors.left: parent.left
        anchors.right: parent.right
        height: 100
        color: "white"
        Column {
            anchors.left: parent.left; anchors.leftMargin: 30
            anchors.verticalCenter: parent.verticalCenter
            spacing: 2
            Text {
                text: "RMTimeline"
                font.pointSize: 36; font.bold: true
            }
            Text {
                // Build stamp confirms which compiled rcc is actually loaded —
                // see ui/build_info.js for the regeneration mechanism.
                text: "build " + Build.BUILD_ID
                font.pointSize: 11; font.bold: true; color: "#444"
            }
        }
        Text {
            anchors.right: parent.right; anchors.rightMargin: 30
            anchors.verticalCenter: parent.verticalCenter
            text: root.status
            font.pointSize: 16; font.bold: true; color: "#333"
        }
        Rectangle { anchors.left: parent.left; anchors.right: parent.right; anchors.bottom: parent.bottom; height: 2; color: "black" }
    }

    // ──── Content area ───────────────────────────────────────────────────────
    Item {
        anchors.top: topBar.bottom
        anchors.left: parent.left
        anchors.right: parent.right
        anchors.bottom: bottomBar.top
        anchors.margins: 20

        // SCREEN 0 — Notebook grid
        Item {
            anchors.fill: parent
            visible: root.currentScreen === 0

            Text {
                id: nbHeader
                text: "Pick a notebook  (" + root.notebooks.length + ")"
                font.pointSize: 22; font.bold: true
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
                        border.width: 2; border.color: "black"; color: "white"; radius: 6
                        Column {
                            anchors.left: parent.left; anchors.right: parent.right; anchors.verticalCenter: parent.verticalCenter
                            anchors.leftMargin: 20; anchors.rightMargin: 20
                            spacing: 12
                            Text { width: parent.width; text: modelData.name; font.pointSize: 22; font.bold: true; elide: Text.ElideRight; wrapMode: Text.NoWrap }
                            Text { width: parent.width; text: modelData.page_count + " page" + (modelData.page_count === 1 ? "" : "s"); font.pointSize: 16; font.bold: true; color: "#333" }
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
                font.pointSize: 22; font.bold: true
            }
            ListView {
                anchors.top: pgHeader.bottom; anchors.topMargin: 16
                anchors.left: parent.left; anchors.right: parent.right; anchors.bottom: parent.bottom
                model: root.pages
                clip: true; spacing: 6
                delegate: Rectangle {
                    width: ListView.view.width
                    height: 220
                    border.width: 2; border.color: "black"; color: "white"
                    Image {
                        id: thumb
                        anchors.left: parent.left; anchors.top: parent.top; anchors.bottom: parent.bottom; anchors.margins: 6
                        width: height * (1404.0/1872.0)
                        fillMode: Image.PreserveAspectFit
                        source: "file://" + modelData.thumbnail_path
                        asynchronous: true
                    }
                    Column {
                        anchors.left: thumb.right; anchors.leftMargin: 24; anchors.verticalCenter: parent.verticalCenter
                        spacing: 6
                        Text { text: "Page " + modelData.page_number; font.pointSize: 22; font.bold: true }
                        Text { text: modelData.stroke_count + " visible stroke" + (modelData.stroke_count === 1 ? "" : "s"); font.pointSize: 18 }
                        Text { text: modelData.layer_count + " existing layer" + (modelData.layer_count === 1 ? "" : "s"); font.pointSize: 18; font.bold: true; color: "#333" }
                    }
                    MouseArea {
                        anchors.fill: parent
                        onClicked: () => {
                            root.selectedPage = modelData
                            root.strokes = []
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

        // SCREEN 2 — Detail: stroke preview + range selector + layer plan
        Item {
            anchors.fill: parent
            visible: root.currentScreen === 2

            Text {
                id: detailHeader
                text: "Page " + (root.selectedPage ? root.selectedPage.page_number : "?") +
                      "  ·  " + root.strokes.length + " strokes  ·  range " + root.scrubStart + "–" + root.scrubEnd
                font.pointSize: 20; font.bold: true
            }

            // Split layout: portrait stacks canvas + layer panel vertically,
            // landscape puts them side by side.
            Item {
                id: detailBody
                anchors.top: detailHeader.bottom
                anchors.topMargin: 12
                anchors.left: parent.left
                anchors.right: parent.right
                anchors.bottom: applyRow.top
                anchors.bottomMargin: 12

                // Canvas frame — left in landscape, top in portrait
                Rectangle {
                    id: canvasFrame
                    anchors.top: parent.top
                    anchors.left: parent.left
                    width:  root.landscape ? parent.width * 0.6 : parent.width
                    height: root.landscape ? parent.height       : parent.height * 0.55
                    border.width: 2; border.color: "black"; color: "white"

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

                            var bbox = root.strokeBBox
                            var padPx = 30
                            var bboxW = Math.max(1, bbox.maxX - bbox.minX)
                            var bboxH = Math.max(1, bbox.maxY - bbox.minY)
                            var availW = width  - 2*padPx
                            var availH = height - 2*padPx
                            var s = Math.min(availW / bboxW, availH / bboxH)
                            var drawnW = bboxW * s
                            var drawnH = bboxH * s
                            var ox = (width  - drawnW) / 2 - bbox.minX * s
                            var oy = (height - drawnH) / 2 - bbox.minY * s

                            // Pre-compute stroke → layer index so each stroke's
                            // layer-visibility lookup is O(1) during paint.
                            var layerOf = new Array(strokes.length)
                            for (var li = 0; li < root.layerPlan.length; li++) {
                                var rs = root.layerPlan[li].ranges
                                for (var ri = 0; ri < rs.length; ri++) {
                                    var s0 = rs[ri][0], e0 = rs[ri][1]
                                    for (var k0 = s0; k0 < e0; k0++) layerOf[k0] = li
                                }
                            }

                            ctx.lineCap = "round"
                            ctx.lineJoin = "round"
                            ctx.lineWidth = 4

                            // Two-pass to keep the magenta on top of the grey.
                            // A stroke is drawn iff:
                            //   - it's in the current scrub range (so the user
                            //     always sees what they're selecting), OR
                            //   - it has no layer assignment, OR
                            //   - it's assigned to a layer marked visible.
                            ctx.strokeStyle = "#aaaaaa"
                            for (var i = 0; i < strokes.length; i++) {
                                if (root.strokeInCurrentRange(i)) continue
                                var l = layerOf[i]
                                if (l !== undefined && !root.layerPlan[l].visible) continue
                                drawStrokePath(ctx, strokes[i], s, ox, oy)
                                ctx.stroke()
                            }
                            ctx.strokeStyle = "#d500f9"
                            for (var k = 0; k < strokes.length; k++) {
                                if (!root.strokeInCurrentRange(k)) continue
                                drawStrokePath(ctx, strokes[k], s, ox, oy)
                                ctx.stroke()
                            }
                        }

                        function drawStrokePath(ctx, st, scale, ox, oy) {
                            var pts = st.points
                            if (!pts || pts.length < 4) return
                            ctx.beginPath()
                            for (var j = 0; j < pts.length; j += 2) {
                                var x = pts[j]   * scale + ox
                                var y = pts[j+1] * scale + oy
                                if (j === 0) ctx.moveTo(x, y)
                                else         ctx.lineTo(x, y)
                            }
                        }

                        Connections {
                            target: root
                            function onStrokesChanged()     { pageCanvas.requestPaint() }
                            function onScrubStartChanged()  { pageCanvas.requestPaint() }
                            function onScrubEndChanged()    { pageCanvas.requestPaint() }
                            function onStrokeBBoxChanged()  { pageCanvas.requestPaint() }
                            function onLayerPlanChanged()   { pageCanvas.requestPaint() }
                        }
                    }
                }

                // Layer panel — right in landscape, below in portrait
                Item {
                    id: layerPanel
                    anchors.top:  root.landscape ? parent.top              : canvasFrame.bottom
                    anchors.left: root.landscape ? canvasFrame.right       : parent.left
                    anchors.topMargin:  root.landscape ? 0 : 14
                    anchors.leftMargin: root.landscape ? 14 : 0
                    width:  root.landscape ? (parent.width - canvasFrame.width - 14) : parent.width
                    height: root.landscape ? parent.height                 : (parent.height - canvasFrame.height - 14)

                    Column {
                        id: layerPanelCol
                        anchors.fill: parent
                        spacing: 12

                        // Range selector + fine-step controls at both ends.
                        Rectangle {
                            width: parent.width
                            height: 150
                            color: "white"; border.width: 2; border.color: "black"; radius: 6

                            // 2×2 stepper grid for the START handle
                            Grid {
                                id: startGrid
                                anchors.left: parent.left
                                anchors.leftMargin: 8
                                anchors.verticalCenter: parent.verticalCenter
                                rows: 2; columns: 2
                                spacing: 6
                                Repeater {
                                    model: [["-1", -1], ["+1", 1], ["-10", -10], ["+10", 10]]
                                    delegate: Rectangle {
                                        width: 60; height: 60; radius: 6
                                        border.width: 2; border.color: "black"; color: "white"
                                        Text { anchors.centerIn: parent; text: modelData[0]; font.pointSize: 18; font.bold: true }
                                        MouseArea { anchors.fill: parent; onClicked: () => root.adjustStart(modelData[1]) }
                                    }
                                }
                            }

                            // 2×2 stepper grid for the END handle
                            Grid {
                                id: endGrid
                                anchors.right: parent.right
                                anchors.rightMargin: 8
                                anchors.verticalCenter: parent.verticalCenter
                                rows: 2; columns: 2
                                spacing: 6
                                Repeater {
                                    model: [["-1", -1], ["+1", 1], ["-10", -10], ["+10", 10]]
                                    delegate: Rectangle {
                                        width: 60; height: 60; radius: 6
                                        border.width: 2; border.color: "black"; color: "white"
                                        Text { anchors.centerIn: parent; text: modelData[0]; font.pointSize: 18; font.bold: true }
                                        MouseArea { anchors.fill: parent; onClicked: () => root.adjustEnd(modelData[1]) }
                                    }
                                }
                            }

                            RangeSlider {
                                id: scrubber
                                anchors.left: startGrid.right; anchors.leftMargin: 16
                                anchors.right: endGrid.left;   anchors.rightMargin: 16
                                anchors.verticalCenter: parent.verticalCenter
                                from: 0
                                to: Math.max(1, root.strokes.length)
                                snapMode: RangeSlider.SnapAlways
                                stepSize: 1
                                first.value: root.scrubStart
                                second.value: root.scrubEnd
                                first.onMoved:  root.scrubStart = Math.round(first.value)
                                second.onMoved: root.scrubEnd   = Math.round(second.value)

                                background: Rectangle {
                                    x: scrubber.leftPadding
                                    y: scrubber.topPadding + scrubber.availableHeight/2 - height/2
                                    width: scrubber.availableWidth; height: 24; radius: 12
                                    color: "#e0e0e0"; border.width: 2; border.color: "black"
                                    Rectangle {
                                        x: scrubber.first.visualPosition * parent.width
                                        width: scrubber.second.visualPosition * parent.width - x
                                        height: parent.height
                                        color: "#333"; radius: 12
                                    }
                                }
                                first.handle: Rectangle {
                                    x: scrubber.leftPadding + scrubber.first.visualPosition * (scrubber.availableWidth - width)
                                    y: scrubber.topPadding + scrubber.availableHeight/2 - height/2
                                    implicitWidth: 76; implicitHeight: 76; radius: 38
                                    color: scrubber.first.pressed ? "#444" : "white"
                                    border.color: "black"; border.width: 4
                                }
                                second.handle: Rectangle {
                                    x: scrubber.leftPadding + scrubber.second.visualPosition * (scrubber.availableWidth - width)
                                    y: scrubber.topPadding + scrubber.availableHeight/2 - height/2
                                    implicitWidth: 76; implicitHeight: 76; radius: 38
                                    color: scrubber.second.pressed ? "#444" : "white"
                                    border.color: "black"; border.width: 4
                                }
                            }
                        }

                        // "Add layer" button — top of the panel, 1/3 width, centered.
                        Item {
                            width: parent.width; height: 60
                            Rectangle {
                                anchors.centerIn: parent
                                width: parent.width / 3; height: 60; radius: 6
                                border.width: 2; border.color: "black"; color: "white"
                                Text { anchors.centerIn: parent; text: "+ Add layer"; font.pointSize: 18; font.bold: true }
                                MouseArea {
                                    anchors.fill: parent
                                    onClicked: () => root.appendNewLayer()
                                }
                            }
                        }

                        // Layers list — verticalLayoutDirection: BottomToTop so
                        // the visual order matches xochitl's layer panel (topmost
                        // drawn = top of the list).
                        ListView {
                            id: layersList
                            width: parent.width
                            height: parent.height - 150 - 60 - 24  // minus range box, add-layer button, paddings
                            model: root.layerPlan
                            clip: true; spacing: 8
                            verticalLayoutDirection: ListView.BottomToTop

                            delegate: Rectangle {
                                id: layerCard
                                property int layerIndex: index
                                width: ListView.view.width
                                height: 110
                                color: "white"; border.width: 2; border.color: "black"; radius: 6

                                // Visibility toggle — radio-button style with a real inner Rectangle
                                // (not a Unicode glyph) so the inner dot is geometrically centered,
                                // not optically biased low by the glyph's baseline.
                                Rectangle {
                                    id: visToggle
                                    anchors.left: parent.left; anchors.leftMargin: 10
                                    anchors.verticalCenter: parent.verticalCenter
                                    width: 50; height: 50; radius: 25
                                    border.width: 2; border.color: "black"
                                    color: "white"
                                    Rectangle {
                                        anchors.horizontalCenter: parent.horizontalCenter
                                        anchors.verticalCenter: parent.verticalCenter
                                        anchors.verticalCenterOffset: -1
                                        width: 26; height: 26; radius: 13
                                        color: "black"
                                        visible: modelData.visible
                                    }
                                    MouseArea {
                                        anchors.fill: parent
                                        onClicked: () => root.toggleLayerVisible(index)
                                    }
                                }

                                // Name + ranges
                                Column {
                                    anchors.left: visToggle.right; anchors.leftMargin: 12
                                    anchors.right: addBtn.left;    anchors.rightMargin: 12
                                    anchors.verticalCenter: parent.verticalCenter
                                    spacing: 6

                                    TextField {
                                        width: parent.width
                                        text: modelData.name
                                        font.pointSize: 18; font.bold: true
                                        onEditingFinished: root.setLayerName(index, text)
                                    }

                                    Row {
                                        spacing: 6
                                        Text {
                                            anchors.verticalCenter: parent.verticalCenter
                                            text: modelData.ranges.length === 0 ? "(no strokes assigned)" : "ranges:"
                                            font.pointSize: 12; font.bold: true; color: "#333"
                                        }
                                        Repeater {
                                            model: modelData.ranges
                                            delegate: Rectangle {
                                                radius: 6
                                                border.width: 2; border.color: "#444"; color: "#eee"
                                                width: chipRow.width + 16; height: 36
                                                Row {
                                                    id: chipRow
                                                    anchors.centerIn: parent
                                                    spacing: 6
                                                    Text {
                                                        anchors.verticalCenter: parent.verticalCenter
                                                        text: modelData[0] + "–" + modelData[1]
                                                        font.pointSize: 14; font.bold: true
                                                    }
                                                    Text {
                                                        anchors.verticalCenter: parent.verticalCenter
                                                        text: "x"
                                                        font.pointSize: 13; font.bold: true; color: "#333"
                                                    }
                                                }
                                                MouseArea {
                                                    anchors.fill: parent
                                                    onClicked: () => root.removeRange(layerCard.layerIndex, index)
                                                }
                                            }
                                        }
                                    }
                                }

                                // "+" button — adds the current scrub range to this layer
                                // PRIMARY action on a layer card: filled black with white "+".
                                Rectangle {
                                    id: addBtn
                                    anchors.right: deleteBtn.left; anchors.rightMargin: 10
                                    anchors.verticalCenter: parent.verticalCenter
                                    width: 70; height: 70; radius: 8
                                    color: "black"
                                    Text { anchors.centerIn: parent; text: "+"; font.pointSize: 32; font.bold: true; color: "white" }
                                    MouseArea {
                                        anchors.fill: parent
                                        onClicked: () => root.addRangeToLayer(index)
                                    }
                                }
                                // TERTIARY/destructive: dark-grey 2px border + bold text, smaller. On
                                // e-ink, thin strokes/light fills dither poorly, so "subordinate"
                                // means smaller + grey, NOT thin or light.
                                Rectangle {
                                    id: deleteBtn
                                    anchors.right: parent.right; anchors.rightMargin: 10
                                    anchors.verticalCenter: parent.verticalCenter
                                    width: 50; height: 50; radius: 8
                                    color: "white"; border.width: 2; border.color: "#555"
                                    Text { anchors.centerIn: parent; text: "X"; font.pointSize: 18; font.bold: true; color: "#333" }
                                    MouseArea {
                                        anchors.fill: parent
                                        onClicked: () => root.deleteLayer(index)
                                    }
                                }

                            }
                        }
                    }
                }
            }

            // Bottom action row — always at the bottom of screen 2
            Row {
                id: applyRow
                anchors.bottom: parent.bottom
                anchors.left: parent.left
                anchors.right: parent.right
                spacing: 18

                // PRIMARY: filled black, white text, larger.
                Rectangle {
                    width: 240; height: 80; radius: 8
                    color: "black"
                    Text { anchors.centerIn: parent; text: "Apply"; font.pointSize: 26; font.bold: true; color: "white" }
                    MouseArea {
                        anchors.fill: parent
                        onClicked: () => {
                            var req = {
                                notebook_uuid: root.selectedNotebookUuid,
                                page_uuid: root.selectedPage.page_uuid,
                                layers: root.layerPlan
                            }
                            root.status = "applying..."
                            appload.sendMessage(root.msgApplyLayers, JSON.stringify(req))
                        }
                    }
                }
                // TERTIARY/destructive: dark-grey 2px border + bold text, smaller — pushed to the right.
                Item {
                    width: applyRow.width - 240 - 18
                    height: 80
                    Rectangle {
                        anchors.right: parent.right; anchors.verticalCenter: parent.verticalCenter
                        width: 180; height: 60; radius: 6
                        color: "white"; border.width: 2; border.color: "#555"
                        Text { anchors.centerIn: parent; text: "Restore backup"; font.pointSize: 16; font.bold: true; color: "#333" }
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
        }

        // SCREEN 3 — Result
        Item {
            anchors.fill: parent
            visible: root.currentScreen === 3
            Column {
                anchors.centerIn: parent; spacing: 32
                Text {
                    text: root.applyResultMessage
                    font.pointSize: 22; horizontalAlignment: Text.AlignHCenter
                    width: 1300; wrapMode: Text.WordWrap
                    DisplayMethodArea { anchors.fill: parent; displayMethod: DisplayMethodArea.Fast }
                }
                Text {
                    text: root.applyResultHint
                    font.pointSize: 18; font.bold: true; color: "#333"; horizontalAlignment: Text.AlignHCenter
                    width: 1300; wrapMode: Text.WordWrap
                }
            }
        }
    }

    // ──── Bottom bar ─────────────────────────────────────────────────────────
    Rectangle {
        id: bottomBar
        anchors.bottom: parent.bottom; anchors.left: parent.left; anchors.right: parent.right
        height: 100; color: "white"
        Rectangle { anchors.left: parent.left; anchors.right: parent.right; anchors.top: parent.top; height: 2; color: "black" }
        Row {
            anchors.centerIn: parent; spacing: 30
            Rectangle {
                width: 200; height: 70; radius: 6
                color: "white"; border.width: 2; border.color: "black"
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
            Rectangle {
                width: 220; height: 70; radius: 6
                color: "white"; border.width: 2; border.color: "black"
                visible: root.currentScreen === 0
                Text { anchors.centerIn: parent; text: "↻ Refresh"; font.pointSize: 20 }
                MouseArea {
                    anchors.fill: parent
                    onClicked: () => { root.status = "refreshing..."; appload.sendMessage(root.msgListNotebooks, "") }
                }
            }
            Rectangle {
                width: 200; height: 70; radius: 6
                color: "white"; border.width: 2; border.color: "black"
                Text { anchors.centerIn: parent; text: "Close"; font.pointSize: 20 }
                MouseArea { anchors.fill: parent; onClicked: close() }
            }
        }
    }
}
