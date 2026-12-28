// The form crates/yuna/tests/mcp.rs fills by its elements' names: a field, a slider, a button
// enabled once the field holds something, one that comes into its place late, and an answer that
// the button writes.
import QtQuick
import QtQuick.Controls.Basic

ApplicationWindow {
    width: 640
    height: 480
    visible: true
    title: "Yuna, form"

    TextField {
        id: city
        x: 40
        y: 40
        width: 240
        height: 40
        Accessible.name: "City"
    }

    Slider {
        x: 40
        y: 100
        width: 240
        height: 40
        from: 0
        to: 100
        value: 25
        Accessible.name: "Size"
    }

    Button {
        x: 40
        y: 160
        width: 240
        height: 60
        enabled: city.text !== ""
        text: "Send"
        onClicked: answer.text = "Sent to " + city.text
    }

    // Shown half a second after the window, then half a second on its way to its place.
    Button {
        id: late
        property bool arrived: false

        x: arrived ? 340 : 40
        y: 260
        width: 240
        height: 60
        visible: false
        text: "Late"
        onClicked: answer.text = "Late at " + x
        Behavior on x { NumberAnimation { duration: 500 } }
        Timer {
            interval: 500
            running: true
            onTriggered: { late.visible = true; late.arrived = true }
        }
    }

    TextField {
        id: answer
        x: 40
        y: 360
        width: 400
        height: 40
        readOnly: true
        Accessible.name: "Answer"
    }
}
