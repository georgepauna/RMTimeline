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
    readonly property int msgStatus:        110
    readonly property int msgNotebookList:  120
    readonly property int msgPageList:      121
    readonly property int msgApplyResult:   130
    readonly property int msgError:         199

    // Screen state: 0 = notebooks, 1 = pages, 2 = detail, 3 = result
    property int currentScreen: 0
    property string status: "(connecting to backend...)"
    property var notebooks: []
    property var pages: []
    property string selectedNotebookUuid: ""
    property string selectedNotebookName: ""
    property var selectedPage: null
    property string applyResultMessage: ""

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
                } catch (e) {
                    root.applyResultMessage = "Reply JSON parse error: " + e
                }
                root.currentScreen = 3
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
                text: "Pick a notebook"
                font.pointSize: 22
                font.bold: true
            }
            ListView {
                anchors.top: nbHeader.bottom
                anchors.topMargin: 16
                anchors.left: parent.left
                anchors.right: parent.right
                anchors.bottom: parent.bottom
                model: root.notebooks
                clip: true
                spacing: 6

                delegate: Rectangle {
                    width: ListView.view.width
                    height: 100
                    border.width: 2
                    border.color: "black"
                    color: "white"

                    Text {
                        anchors.left: parent.left
                        anchors.leftMargin: 24
                        anchors.verticalCenter: parent.verticalCenter
                        text: modelData.name
                        font.pointSize: 22
                    }
                    Text {
                        anchors.right: parent.right
                        anchors.rightMargin: 24
                        anchors.verticalCenter: parent.verticalCenter
                        text: modelData.page_count + " page" + (modelData.page_count === 1 ? "" : "s")
                        font.pointSize: 16
                        color: "#555"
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
                            root.currentScreen = 2
                        }
                    }
                }
            }
        }

        // SCREEN 2 — Detail / apply form
        Item {
            anchors.fill: parent
            visible: root.currentScreen === 2

            Column {
                anchors.fill: parent
                spacing: 24

                Text {
                    text: "Page " + (root.selectedPage ? root.selectedPage.page_number : "?") +
                          " — " + (root.selectedPage ? root.selectedPage.stroke_count : 0) + " strokes"
                    font.pointSize: 24
                    font.bold: true
                }
                Text {
                    text: "Cut indices (comma-separated, 0-based, must be < stroke count):"
                    font.pointSize: 16
                }
                TextField {
                    id: cutsField
                    width: 600
                    height: 64
                    font.pointSize: 22
                    placeholderText: "e.g. 4,7"
                }
                Text {
                    text: "Stage names (comma-separated, one more than cuts):"
                    font.pointSize: 16
                }
                TextField {
                    id: namesField
                    width: 1000
                    height: 64
                    font.pointSize: 22
                    placeholderText: "e.g. Intro,Demo,Wrap"
                }
                Row {
                    spacing: 24
                    Rectangle {
                        width: 320; height: 90
                        color: "white"; border.width: 2; border.color: "black"; radius: 8
                        Text { anchors.centerIn: parent; text: "Apply plan"; font.pointSize: 22; font.bold: true }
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
                    width: 1200
                    wrapMode: Text.WordWrap

                    DisplayMethodArea { anchors.fill: parent; displayMethod: DisplayMethodArea.Fast }
                }
                Text {
                    text: "Close the app and open the notebook in xochitl to see your stages."
                    font.pointSize: 18
                    color: "#555"
                    horizontalAlignment: Text.AlignHCenter
                    width: 1200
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
