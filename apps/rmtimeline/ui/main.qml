import QtQuick 2.5
import QtQuick.Controls 2.5
import net.asivery.ApploadUtils

Rectangle {
    anchors.fill: parent
    color: "white"

    signal close
    function unloading() {
        console.log("RMTimeline unloading");
    }

    Column {
        anchors.centerIn: parent
        spacing: 40

        Text {
            anchors.horizontalCenter: parent.horizontalCenter
            text: "RMTimeline"
            font.pointSize: 64
            font.bold: true
        }

        Text {
            anchors.horizontalCenter: parent.horizontalCenter
            text: "Slice a finished note into presentation reveal stages."
            font.pointSize: 24
            horizontalAlignment: Text.AlignHCenter
            width: 900
            wrapMode: Text.WordWrap
            color: "#555"
        }

        Rectangle {
            anchors.horizontalCenter: parent.horizontalCenter
            border.width: 2
            border.color: "black"
            color: "white"
            width: 320
            height: 90
            radius: 8

            Text {
                anchors.centerIn: parent
                text: "Close"
                font.pointSize: 28
            }

            MouseArea {
                anchors.fill: parent
                onClicked: close()
            }
        }

        Text {
            anchors.horizontalCenter: parent.horizontalCenter
            text: "v0 hello-world build · " + Qt.formatDateTime(new Date(), "yyyy-MM-dd hh:mm")
            font.pointSize: 14
            color: "#888"

            DisplayMethodArea {
                anchors.fill: parent
                displayMethod: DisplayMethodArea.Fast
            }
        }
    }
}
