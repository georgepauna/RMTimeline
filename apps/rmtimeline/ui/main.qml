import QtQuick 2.5
import QtQuick.Controls 2.5
import net.asivery.AppLoad 1.0
import net.asivery.ApploadUtils

Rectangle {
    anchors.fill: parent
    color: "white"

    signal close
    function unloading() {
        console.log("RMTimeline unloading");
    }

    // The backend IPC endpoint. The id matches manifest.json "id".
    AppLoad {
        id: appload
        applicationID: "rmtimeline"
        onMessageReceived: (type, contents) => {
            switch (type) {
            case 101: // PONG
                backendText.text = "backend: " + contents
                break
            case 110: // STATUS
                statusText.text = contents
                break
            }
        }
    }

    Column {
        anchors.centerIn: parent
        spacing: 36

        Text {
            anchors.horizontalCenter: parent.horizontalCenter
            text: "RMTimeline"
            font.pointSize: 64
            font.bold: true
        }

        Text {
            anchors.horizontalCenter: parent.horizontalCenter
            text: "Slice a finished note into presentation reveal stages."
            font.pointSize: 22
            horizontalAlignment: Text.AlignHCenter
            width: 900
            wrapMode: Text.WordWrap
            color: "#555"
        }

        Text {
            id: statusText
            anchors.horizontalCenter: parent.horizontalCenter
            text: "(waiting for backend...)"
            font.pointSize: 18
            color: "#888"
        }

        Row {
            anchors.horizontalCenter: parent.horizontalCenter
            spacing: 30

            Rectangle {
                width: 280
                height: 80
                border.width: 2
                border.color: "black"
                color: "white"
                radius: 8
                Text {
                    anchors.centerIn: parent
                    text: "Ping backend"
                    font.pointSize: 22
                }
                MouseArea {
                    anchors.fill: parent
                    onClicked: () => appload.sendMessage(1, "hello from QML")
                }
            }

            Rectangle {
                width: 280
                height: 80
                border.width: 2
                border.color: "black"
                color: "white"
                radius: 8
                Text {
                    anchors.centerIn: parent
                    text: "Close"
                    font.pointSize: 22
                }
                MouseArea {
                    anchors.fill: parent
                    onClicked: close()
                }
            }
        }

        Text {
            id: backendText
            anchors.horizontalCenter: parent.horizontalCenter
            width: 1200
            horizontalAlignment: Text.AlignHCenter
            wrapMode: Text.WordWrap
            text: "(no backend response yet)"
            font.pointSize: 18

            DisplayMethodArea {
                anchors.fill: parent
                displayMethod: DisplayMethodArea.Fast
            }
        }
    }
}
