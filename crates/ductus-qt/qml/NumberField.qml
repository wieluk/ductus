import QtQuick
import Ductus

// A page number. Plain digits only: an IntValidator also takes "1,000", which reads as 1.
AppTextField {
    id: field

    property int highest: 99999
    /// 0 while it isn't one from 1 to `highest`.
    readonly property int number: acceptableInput && Number(text) <= highest ? Number(text) : 0

    wrong: text.length > 0 && number === 0
    inputMethodHints: Qt.ImhDigitsOnly
    validator: RegularExpressionValidator {
        regularExpression: new RegExp("[1-9][0-9]{0," + (String(field.highest).length - 1) + "}")
    }
}
