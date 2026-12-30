// Include guards: the build reaches headers through two include paths.
#ifndef DUCTUS_INKCANVAS_H
#define DUCTUS_INKCANVAS_H

#include <QAbstractListModel>
#include <QColor>
#include <QImage>
#include <QElapsedTimer>
#include <QHash>
#include <QPointF>
#include <QPointer>
#include <QQuickItem>
#include <QTimer>
#include <QVariantAnimation>
#include <QtQml/qqmlregistration.h>

#include "rust/cxx.h"

#include <array>

// The Qt button a pen's side button arrives as depends on the platform. Windows knows one barrel
// button: right. GNOME passes the lower one (the only one on most pens) on as right and the upper as
// middle too, while KDE and other Linux desktops leave them as Qt reads them: middle, then right.
// Android passes its own flags on, so stylus buttons arrive as ExtraButton3/4, and Samsung's S Pen
// as the secondary (right) button.
inline bool lowerPenButtonIsRight()
{
#if defined(Q_OS_LINUX) && !defined(Q_OS_ANDROID)
    static const bool gnome = qEnvironmentVariable("XDG_CURRENT_DESKTOP").contains(QLatin1String("GNOME"));
    return gnome;
#else
    return true;
#endif
}
inline Qt::MouseButtons firstPenButton()
{
    return (lowerPenButtonIsRight() ? Qt::RightButton : Qt::MiddleButton) | Qt::ExtraButton3;
}
inline Qt::MouseButtons secondPenButton()
{
    return (lowerPenButtonIsRight() ? Qt::MiddleButton : Qt::RightButton) | Qt::ExtraButton4;
}

struct CanvasEngine;
struct PointerSample;
class QSGImageNode;
class QSGNode;
class QTabletEvent;
class QQuickWindow;
class QMimeData;

class TextBoxModel : public QAbstractListModel
{
    Q_OBJECT
    QML_ANONYMOUS

public:
    struct Row {
        qint64 id = 0;
        QString markdown;
        QRectF box;
        /// Clockwise degrees about its centre.
        double angle = 0;
        double zoomScale = 1;
        double docScale = 1;
        bool selected = false;
        /// Its z among the page's layers: layer n lies at 2n.
        double stack = 1;
        bool operator==(const Row &o) const
        {
            return id == o.id && markdown == o.markdown && box == o.box && angle == o.angle
                && zoomScale == o.zoomScale && docScale == o.docScale && selected == o.selected
                && stack == o.stack;
        }
    };

    using QAbstractListModel::QAbstractListModel;
    int rowCount(const QModelIndex &parent = {}) const override;
    QVariant data(const QModelIndex &index, int role) const override;
    QHash<int, QByteArray> roleNames() const override;
    void setRows(QList<Row> rows);

private:
    QList<Row> m_rows;
};

class InkCanvas : public QQuickItem
{
    Q_OBJECT
    QML_ELEMENT

    Q_PROPERTY(Tool tool READ tool WRITE setTool NOTIFY toolChanged)
    /// The tool the pen uses right now: the one a held side button or the eraser end stands in
    /// for, otherwise the chosen tool. The tool bars show this one.
    Q_PROPERTY(Tool shownTool READ shownTool NOTIFY shownToolChanged)
    Q_PROPERTY(QColor penColor READ penColor WRITE setPenColor NOTIFY penColorChanged)
    Q_PROPERTY(qreal penWidth READ penWidth WRITE setPenWidth NOTIFY penWidthChanged)
    /// "solid", "dashed" or "dotted".
    Q_PROPERTY(QString penPattern READ penPattern WRITE setPenPattern NOTIFY penPatternChanged)
    Q_PROPERTY(QColor highlighterColor READ highlighterColor WRITE setHighlighterColor NOTIFY highlighterChanged)
    Q_PROPERTY(qreal highlighterWidth READ highlighterWidth WRITE setHighlighterWidth NOTIFY highlighterChanged)
    Q_PROPERTY(bool fingerDrawing READ fingerDrawing WRITE setFingerDrawing NOTIFY fingerDrawingChanged)
    Q_PROPERTY(bool canUndo READ canUndo NOTIFY historyChanged)
    Q_PROPERTY(bool canRedo READ canRedo NOTIFY historyChanged)
    Q_PROPERTY(qreal zoom READ zoom NOTIFY viewChanged)
    /// 0 as zoomed, 1 the page's width, 2 the whole page: it stays fitted until the user zooms.
    Q_PROPERTY(int fit READ fit WRITE setFit NOTIFY fitChanged)
    /// 0 on an endless page.
    Q_PROPERTY(int sheetCount READ sheetCount NOTIFY sheetsChanged)
    /// Selected text of the PDF, and its first and last line in this item's coordinates.
    Q_PROPERTY(bool textSelected READ textSelected NOTIFY textSelectionChanged)
    Q_PROPERTY(QRectF textSelectionStart READ textSelectionStart NOTIFY textSelectionChanged)
    Q_PROPERTY(QRectF textSelectionEnd READ textSelectionEnd NOTIFY textSelectionChanged)
    /// It is being dragged over the text right now.
    Q_PROPERTY(bool selectingText READ selectingText NOTIFY textSelectionChanged)
    /// { title, sheet } each, in page order; `sheet` is -1 on an endless page.
    Q_PROPERTY(QVariantList bookmarks READ bookmarks NOTIFY bookmarksChanged)
    /// The sheet in the middle of the view, from 0; -1 without sheets.
    Q_PROPERTY(int currentSheet READ currentSheet NOTIFY sheetsChanged)
    /// The sheet a jump started from, -1 without a way back.
    Q_PROPERTY(int sheetBefore READ sheetBefore NOTIFY sheetsChanged)
    /// The straightedge (see setRuler) is out.
    Q_PROPERTY(bool rulerVisible READ rulerVisible WRITE setRulerVisible NOTIFY rulerVisibleChanged)
    /// "endless", or a paper size name ("a4", "a5", "letter").
    Q_PROPERTY(QString pageKind READ pageKind NOTIFY pageStyleChanged)
    Q_PROPERTY(bool pageLandscape READ pageLandscape NOTIFY pageStyleChanged)
    /// A PatternStyle's name, e.g. "lined".
    Q_PROPERTY(QString pagePattern READ pagePattern NOTIFY pageStyleChanged)
    /// 0 narrow, 1 normal, 2 wide.
    Q_PROPERTY(int pageSpacing READ pageSpacing WRITE setPageSpacing NOTIFY pageStyleChanged)
    /// 0 light, 1 normal, 2 firm, 3 the same width however hard the pen presses.
    Q_PROPERTY(int pressureResponse READ pressureResponse WRITE setPressureResponse NOTIFY inputSettingsChanged)
    /// 0 = off … 3 = strong.
    Q_PROPERTY(int smoothing READ smoothing WRITE setSmoothing NOTIFY inputSettingsChanged)
    Q_PROPERTY(bool eraserWholeStrokes READ eraserWholeStrokes WRITE setEraserWholeStrokes NOTIFY eraserWholeStrokesChanged)
    Q_PROPERTY(int eraserSize READ eraserSize WRITE setEraserSize NOTIFY eraserSizeChanged)
    Q_PROPERTY(bool shapeAssist READ shapeAssist WRITE setShapeAssist NOTIFY shapeAssistChanged)
    Q_PROPERTY(int selectionCount READ selectionCount NOTIFY selectionChanged)
    Q_PROPERTY(TextBoxModel *texts READ texts CONSTANT)
    /// Layers of the page stacked between text boxes (see InkLayer), the page itself included.
    Q_PROPERTY(int bands READ bands NOTIFY bandsChanged)
    Q_PROPERTY(QRectF mathDraftRect READ mathDraftRect NOTIFY mathDraftChanged)
    Q_PROPERTY(bool selectionHasInk READ selectionHasInk NOTIFY selectionChanged)
    /// Flipping or rotating would change something.
    Q_PROPERTY(bool selectionFlips READ selectionFlips NOTIFY selectionChanged)
    Q_PROPERTY(QRectF selectionRect READ selectionRect NOTIFY selectionChanged)
    Q_PROPERTY(int holdDelay READ holdDelay WRITE setHoldDelay NOTIFY inputSettingsChanged)
    /// One finger scrolls (0), only two do (1), or touch does nothing on the page (2).
    Q_PROPERTY(int touchMode READ touchMode WRITE setTouchMode NOTIFY inputSettingsChanged)
    /// Touch is ignored this long (ms) after pen activity, so a resting palm doesn't scroll.
    Q_PROPERTY(int palmRejection READ palmRejection WRITE setPalmRejection NOTIFY inputSettingsChanged)
    /// What a pen stroke does with its side button held (the second one on pens with two) or with
    /// the eraser end: a Tool, or -1 for the chosen tool.
    Q_PROPERTY(int penButtonTool READ penButtonTool WRITE setPenButtonTool NOTIFY inputSettingsChanged)
    Q_PROPERTY(int penButton2Tool READ penButton2Tool WRITE setPenButton2Tool NOTIFY inputSettingsChanged)
    Q_PROPERTY(int eraserEndTool READ eraserEndTool WRITE setEraserEndTool NOTIFY inputSettingsChanged)
    Q_PROPERTY(bool hasSecondPenButton READ hasSecondPenButton CONSTANT)
    /// A side button's click switches to its tool and the next click back, instead of standing in
    /// while held.
    Q_PROPERTY(bool penButtonsSwitch READ penButtonsSwitch WRITE setPenButtonsSwitch NOTIFY inputSettingsChanged)
    Q_PROPERTY(bool penTipVisible READ penTipVisible WRITE setPenTipVisible NOTIFY inputSettingsChanged)
    /// Radius of the pen-tip dot in logical pixels.
    Q_PROPERTY(qreal penTipSize READ penTipSize WRITE setPenTipSize NOTIFY inputSettingsChanged)
    Q_PROPERTY(QColor deskColor READ deskColor WRITE setDeskColor NOTIFY deskColorChanged)
    /// Dark paper and light ink, on the screen only.
    Q_PROPERTY(bool darkPages READ darkPages WRITE setDarkPages NOTIFY darkPagesChanged)
    /// The text's own color on the page, as shown.
    Q_PROPERTY(QColor textColor READ textColor NOTIFY darkPagesChanged)

public:
    /// Text and Math aren't engine tools: they place boxes.
    enum Tool { Pen, Highlighter, Eraser, Lasso, Text, Math, Hand, Space, SelectText, Laser };
    Q_ENUM(Tool)

    explicit InkCanvas(QQuickItem *parent = nullptr);
    ~InkCanvas() override;

    Tool tool() const;
    void setTool(Tool tool);
    Tool shownTool() const { return m_heldTool >= 0 ? static_cast<Tool>(m_heldTool) : tool(); }
    QColor penColor() const { return m_penColor; }
    void setPenColor(const QColor &color);
    qreal penWidth() const;
    void setPenWidth(qreal width);
    QString penPattern() const { return m_penPattern; }
    void setPenPattern(const QString &pattern);
    QColor highlighterColor() const { return m_highlighterColor; }
    void setHighlighterColor(const QColor &color);
    qreal highlighterWidth() const { return m_highlighterWidth; }
    void setHighlighterWidth(qreal width);
    bool fingerDrawing() const;
    void setFingerDrawing(bool on);
    bool canUndo() const;
    bool canRedo() const;
    qreal zoom() const;
    int fit() const;
    void setFit(int fit);
    int sheetCount() const { return m_sheetCount; }
    int currentSheet() const { return m_currentSheet; }
    int sheetBefore() const { return m_sheetBefore; }
    QVariantList bookmarks() const { return m_bookmarks; }
    bool textSelected() const { return !m_textSelectionStart.isNull(); }
    QRectF textSelectionStart() const { return m_textSelectionStart; }
    QRectF textSelectionEnd() const { return m_textSelectionEnd; }
    bool selectingText() const { return m_selectingText; }
    bool rulerVisible() const { return m_rulerVisible; }
    void setRulerVisible(bool on);
    int touchMode() const { return m_touchMode; }
    void setTouchMode(int mode);
    QString pageKind() const;
    bool pageLandscape() const;
    QString pagePattern() const;
    int pageSpacing() const;
    void setPageSpacing(int level);
    QColor deskColor() const { return m_deskColor; }
    bool darkPages() const { return m_darkPages; }
    void setDarkPages(bool on);
    QColor textColor() const;
    /// A pen's color as it looks on the page.
    Q_INVOKABLE QColor pageColor(const QColor &color) const;
    int pressureResponse() const { return m_pressureResponse; }
    void setPressureResponse(int response);
    int smoothing() const { return m_smoothing; }
    void setSmoothing(int level);
    void setDeskColor(const QColor &color);
    int holdDelay() const { return m_holdDelay; }
    void setHoldDelay(int ms);
    int palmRejection() const { return m_palmRejection; }
    void setPalmRejection(int ms);
    int penButtonTool() const { return m_penButtonTools[0]; }
    int penButton2Tool() const { return m_penButtonTools[1]; }
    int eraserEndTool() const { return m_penButtonTools[2]; }
    void setPenButtonTool(int tool) { setPenButtonTool(0, tool); }
    void setPenButton2Tool(int tool) { setPenButtonTool(1, tool); }
    void setEraserEndTool(int tool) { setPenButtonTool(2, tool); }
    /// Whether the system tells a second side button from the first.
    bool hasSecondPenButton() const;
    bool penButtonsSwitch() const { return m_penButtonsSwitch; }
    void setPenButtonsSwitch(bool on);
    bool penTipVisible() const { return m_penTipVisible; }
    void setPenTipVisible(bool on);
    qreal penTipSize() const { return m_penTipSize; }
    void setPenTipSize(qreal radius);
    bool eraserWholeStrokes() const { return m_eraserWholeStrokes; }
    int eraserSize() const { return m_eraserSize; }
    void setEraserSize(int radius);
    void setEraserWholeStrokes(bool on);
    bool shapeAssist() const { return m_shapeAssist; }
    void setShapeAssist(bool on);
    int selectionCount() const { return m_selectionCount; }
    TextBoxModel *texts() { return &m_texts; }
    int bands() const { return m_bands; }

    /// The overlay (what is being drawn, moved or selected) and the pen tip, above all text.
    static constexpr int OverlayLayer = 255;
    struct TileNode {
        QSGImageNode *node = nullptr;
        quint64 generation = 0;
    };
    /// One layer's scene graph nodes; only touched on the render thread, GUI thread blocked.
    struct LayerNodes {
        QHash<quint64, TileNode> tiles;
        QSGNode *tileRoot = nullptr;
        QSGNode *tipRoot = nullptr;
        QSGImageNode *tip = nullptr;
    };
    /// The nodes of one layer: this item shows the page, InkLayer items the others.
    QSGNode *paintLayer(QSGNode *oldNode, int layer, LayerNodes &nodes);
    void updateTiles(QQuickWindow *win, int layer, LayerNodes &nodes);
    void updatePenTip(QQuickWindow *win, LayerNodes &nodes);
    QRectF mathDraftRect() const { return m_mathDraftRect; }
    bool selectionHasInk() const { return m_selectionHasInk; }
    bool selectionFlips() const { return m_selectionFlips; }
    QRectF selectionRect() const { return m_selectionRect; }

    CanvasEngine &engine() { return *m_engine; }
    quint64 revision() const;
    void documentReplaced();
    /// The controller added items through the engine.
    void itemsAdded() { afterEdit(); }
    /// Puts the selection on the clipboard as a picture with nothing behind it, for other apps.
    Q_INVOKABLE void copySelectionAsPicture();
    /// The page as it was at that moment of a recording; `recording` 0 shows all of it again.
    void showReplay(quint64 recording, quint32 ms);
    /// The replay scrolls to where the pen was, until the user scrolls away.
    void followReplay() { m_followReplay = true; }
    quint64 documentGeneration() const { return m_documentGeneration; }

    Q_INVOKABLE void undo();
    Q_INVOKABLE void redo();
    /// Whether there was any ink to clear.
    Q_INVOKABLE bool clear();
    Q_INVOKABLE void resetView();
    Q_INVOKABLE void zoomBy(qreal factor);
    Q_INVOKABLE void setPageStyle(const QString &kind, bool landscape, const QString &pattern);
    Q_INVOKABLE void selectAll();
    /// Replaces the selected ink with recognized text or a LaTeX formula (one undo step).
    bool replaceInk(const QString &content, bool math, const QString &strokes);
    Q_INVOKABLE void clearSelection();
    Q_INVOKABLE void deleteSelection();
    Q_INVOKABLE void copySelection();
    Q_INVOKABLE void cutSelection();
    /// A picture copied after the last ink copy wins.
    Q_INVOKABLE void paste();
    bool insertImage(const QImage &image, QPointF at = QPointF(qQNaN(), qQNaN()));
    Q_INVOKABLE bool insertImageFile(const QString &fileOrUrl, QPointF at = QPointF(qQNaN(), qQNaN()));
    /// Its first pages as pictures, like a printout; they arrive once rendered.
    Q_INVOKABLE bool insertPdfFile(const QString &fileOrUrl);
    Q_INVOKABLE void recolorSelection(const QColor &color);
    Q_INVOKABLE void flipSelection(bool horizontal);
    Q_INVOKABLE void rotateSelection(int quarterTurns);
    Q_INVOKABLE void reorderSelection(int mode);
    Q_INVOKABLE QPointF toDoc(QPointF itemPoint) const;
    Q_INVOKABLE QPointF toScreen(QPointF docPoint) const;
    void finishTextEditing() { Q_EMIT textCommitRequested(); }
    /// The same for a box that stays open for typing.
    void commitTextDraft() { Q_EMIT textDraftRequested(); }
    Q_INVOKABLE qint64 addText(QPointF docTopLeft, qreal docWidth, qreal docHeight,
                               const QString &markdown);
    Q_INVOKABLE bool setText(qint64 id, const QString &markdown, qreal docHeight);
    Q_INVOKABLE void setTextHeight(qint64 id, qreal docHeight);
    Q_INVOKABLE void beginMath(QPointF position, const QString &syntax);
    Q_INVOKABLE QStringList editMath(qint64 id);
    Q_INVOKABLE QString setMathDraft(const QString &source, const QString &syntax);
    Q_INVOKABLE bool commitMath();
    Q_INVOKABLE void cancelMath();
    void focusDocRect(const QRectF &rect);
    Q_INVOKABLE void focusSheet(int index);
    /// Scrolls just far enough that this part of the canvas's area is in view.
    Q_INVOKABLE void reveal(const QRectF &area);
    /// The same with a way back.
    Q_INVOKABLE void jumpToSheet(int index);
    Q_INVOKABLE void goBack();
    Q_INVOKABLE void stayHere();
    /// To the next page (or back); an endless page scrolls a windowful.
    Q_INVOKABLE void turnPage(int step);
    /// Shows texts whose links were changed from outside, which counts as no edit.
    void textsRewritten();
    Q_INVOKABLE QString selectedText() const;
    Q_INVOKABLE void highlightSelectedText(const QColor &color);
    /// Takes hold of one end of the selected text; the next call moves it.
    Q_INVOKABLE void grabTextSelection(bool first);
    Q_INVOKABLE void moveTextSelection(QPointF position);
    /// Marks a sheet or takes its mark away; -1 is the place in view. Returns the new bookmark's
    /// index, or -1.
    Q_INVOKABLE int toggleBookmark(int sheet = -1);
    Q_INVOKABLE void renameBookmark(int index, const QString &title);
    Q_INVOKABLE void removeBookmark(int index);
    Q_INVOKABLE void focusBookmark(int index);
    /// The PDF's table of contents: { depth, title, sheet } each.
    Q_INVOKABLE QVariantList contents() const;
    /// The straightedge, in this item's coordinates; `length` 0 when it is put away.
    Q_INVOKABLE void setRuler(QPointF center, qreal degrees, qreal length, qreal width);

    /// Changes to the page beyond the ink, such as moved PDF pages, are undone once the ink's are.
    void setPageSteps(bool undo, bool redo);

Q_SIGNALS:
    void pageStepRequested(bool redo);
    /// The page changed on screen: its InkLayer items repaint too.
    void repainted();
    void bandsChanged();
    void toolChanged();
    void shownToolChanged();
    void penColorChanged();
    void penWidthChanged();
    void highlighterChanged();
    void penPatternChanged();
    void fingerDrawingChanged();
    void historyChanged();
    void viewChanged();
    void fitChanged();
    void sheetsChanged();
    void bookmarksChanged();
    void textSelectionChanged();
    void rulerVisibleChanged();
    /// What the pen reports, on or off the page: position in the scene, pressure (0 to 1), tilt in
    /// degrees, `button` 0 none, 1, 2 or 3 for the eraser end, and whether the tip touches.
    void penReported(QPointF scene, qreal pressure, qreal tiltX, qreal tiltY, int button, bool down);
    /// Another page, or this one read again.
    void documentOpened();
    void pageStyleChanged();
    void deskColorChanged();
    void darkPagesChanged();
    void inputSettingsChanged();
    void eraserWholeStrokesChanged();
    void eraserSizeChanged();
    void shapeAssistChanged();
    void selectionChanged();
    void textRequested(QPointF position, qint64 id);
    /// The hand tapped a text box rather than moving it.
    void textTapped(QPointF position, qint64 id);
    /// A link of the PDF to the web.
    void webLinkTapped(const QString &url);
    void mathRequested(QPointF position, qint64 id);
    void mathDraftChanged();
    void textCommitRequested();
    void textDraftRequested();
    /// In a replay the user tapped something written then.
    void momentTapped(quint64 recording, quint32 ms);
    void notice(const QString &message, bool error);
    void edited();
    /// Pen, mouse or finger went down on it: its half of a split view becomes the active one.
    void pressed();

protected:
    bool event(QEvent *event) override;
    bool eventFilter(QObject *watched, QEvent *event) override;
    void itemChange(ItemChange change, const ItemChangeData &value) override;
    void mousePressEvent(QMouseEvent *event) override;
    void mouseMoveEvent(QMouseEvent *event) override;
    void mouseReleaseEvent(QMouseEvent *event) override;
    void hoverMoveEvent(QHoverEvent *event) override;
    void hoverLeaveEvent(QHoverEvent *event) override;
    void touchEvent(QTouchEvent *event) override;
    void wheelEvent(QWheelEvent *event) override;
    void dragEnterEvent(QDragEnterEvent *event) override;
    void dragMoveEvent(QDragMoveEvent *event) override;
    void dropEvent(QDropEvent *event) override;
    void geometryChange(const QRectF &newGeometry, const QRectF &oldGeometry) override;
    QSGNode *updatePaintNode(QSGNode *oldNode, UpdatePaintNodeData *data) override;
    void releaseResources() override;

private:
    bool handleTablet(QTabletEvent *event);
    /// Off the page the pen acts as a mouse.
    void forwardOffPage(QTabletEvent *event);
    void tabletPress(QPointF position, const PointerSample &sample, Tool penTool, bool eraserEnd);
    void tabletMove(QPointF position, const PointerSample &sample);
    void tabletRelease(QPointF position, const PointerSample &sample);
    void cancelTouchStroke();
    void pinch(QPointF a, QPointF b);
    void moveOneFinger(const QEventPoint &point);
    void endTouch();
    void setPenButtonTool(int which, int tool);
    /// The chosen tool, or the one a held pen button or the eraser end stands for.
    Tool penTool(const QTabletEvent *event) const;
    /// The settings slot (0, 1 or 2 for the eraser end) of the button held at a pen event, or -1.
    int heldPenButton(const QTabletEvent *event) const;
    /// Follows the pen's buttons for the tool bars and, in switch mode, clicks.
    void trackPenButtons(const QTabletEvent *event);
    void setHeldTool(int tool);
    void switchToPenButtonTool(int tool);
    void forwardAsMouse(QTabletEvent *event);
    /// False where a control, popup or dialog is on top.
    bool ownsScenePoint(QPointF scenePosition) const;
    QQuickItem *inputItemAt(QQuickItem *item, QPointF scenePosition) const;
    void afterEdit();
    /// A press of the hand that ends where it began.
    void beginTap(QPointF position, Tool tool);
    bool tapLink(QPointF position);
    void showCursor();
    /// In a replay a tap on ink goes to when it was written; false if there is none.
    bool tapMoment(QPointF position);
    void endTap(QPointF position);
    /// The pen, mouse or finger drawing moved on.
    void continueStroke(const PointerSample &sample);
    void finishStroke();
    /// Scrolls as far as the pointer moved from `last`, which follows it.
    void panTo(QPointF position, QPointF &last);
    void zoomAround(QPointF position, qreal factor);
    /// The text and formula tools ask for a box; false for other tools.
    bool requestBox(Tool tool, QPointF position);
    void trackHold(QPointF position);
    void onHold();
    void updateSelection();
    void pollPrintout();
    void refreshTexts();
    bool insertFromMime(const QMimeData *mime, QPointF at);
    void viewMoved();
    void updateShown();
    void updateSheets();
    void updateBookmarks();
    void updateTextSelection();
    bool beginTextSelection(QPointF position);
    void endTextSelection();
    void showPenTip(QPointF position);
    void hidePenTip();
    void hideCursor(bool hide);

    rust::Box<CanvasEngine> m_engine;
    QColor m_penColor;
    QColor m_deskColor;
    bool m_darkPages = false;
    QString m_penPattern = QStringLiteral("solid");
    QColor m_highlighterColor = QColor::fromRgbF(1.0f, 0.85f, 0.1f);
    qreal m_highlighterWidth = 18;
    int m_pressureResponse = 1;
    int m_smoothing = 2;
    quint64 m_revision = 0;
    quint64 m_documentGeneration = 0;

    QPointF m_tipPosition;
    bool m_tipVisible = false;
    QColor m_tipColor;
    QElapsedTimer m_penSeen;
    bool m_cursorHidden = false;

    bool m_mousePanning = false;
    Qt::MouseButton m_panButton = Qt::MiddleButton;
    /// The hand tool's pen on empty paper scrolls the page.
    bool m_tabletPanning = false;
    QPointF m_lastPanPosition;
    bool m_touchDrawing = false;
    bool m_ignoreTouch = false;
    bool m_pinching = false;
    qreal m_pinchStartZoom = 1;
    QPointF m_pinchStartOffset;
    QPointF m_pinchStartCenter;
    qreal m_pinchStartDistance = 1;
    QPointF m_lastTouchPosition;
    // A finger tap with the text or formula tool places a box, as a pen tap does.
    QPointF m_tapStart;
    QElapsedTimer m_tapTime;
    bool m_tapCandidate = false;
    bool m_handTap = false;
    bool m_replaying = false;
    bool m_followReplay = false;
    QTimer m_settleTimer;

    bool m_shapeAssist = true;
    int m_holdDelay = 500;
    int m_palmRejection = 600;
    int m_touchMode = 0;
    bool m_rulerVisible = false;
    int m_fit = 0;
    int m_sheetCount = 0;
    QVariantList m_bookmarks;
    QRectF m_textSelectionStart;
    QRectF m_textSelectionEnd;
    bool m_selectingText = false;
    /// The last press on PDF text: a second one there selects the word.
    QPointF m_textPress;
    QElapsedTimer m_textPressTime;
    bool m_pageUndo = false;
    bool m_pageRedo = false;
    int m_currentSheet = -1;
    int m_sheetBefore = -1;
    bool m_linkTap = false;
    bool m_overLink = false;
    /// Pen button, second pen button, eraser end.
    std::array<int, 3> m_penButtonTools{Eraser, Eraser, Eraser};
    bool m_penButtonsSwitch = false;
    /// What a held side button or the eraser end stands in for, or -1.
    int m_heldTool = -1;
    /// The side buttons down at the last pen event, to see a click begin.
    Qt::MouseButtons m_sideButtons;
    /// The tool before a side button's click switched away from it, or -1.
    int m_toolBeforeSwitch = -1;
    /// Set while a side button's click changes the tool, which keeps m_toolBeforeSwitch.
    bool m_switchingTool = false;
    bool m_penTipVisible = true;
    qreal m_penTipSize = 2.5;
    bool m_eraserWholeStrokes = true;
    int m_eraserSize = 8;
    bool m_tipEraser = false;
    bool m_tipBuiltEraser = false;
    qreal m_tipBuiltRadius = 0;
    QTimer m_holdTimer;
    QTimer m_markTimer;
    /// The laser's lines, from bright to gone.
    QVariantAnimation m_laserFade;
    QPointF m_holdAnchor;
    /// Text, Math or SelectText, which the engine doesn't know, or -1.
    int m_itemTool = -1;
    QRectF m_mathDraftRect;
    TextBoxModel m_texts;
    /// The system clipboard changed after our last ink copy.
    bool m_systemClipboardNewer = true;
    int m_selectionCount = 0;
    bool m_selectionHasInk = false;
    bool m_selectionFlips = false;
    QTimer m_printoutPoll;
    QString m_printoutName;
    QRectF m_selectionRect;

    LayerNodes m_pageNodes;
    int m_bands = 1;
    void repaint();
    /// Every canvas: the pen events of a window reach all of them.
    static inline QList<InkCanvas *> s_canvases;
    /// Both halves of a split view, this one among them.
    QList<InkCanvas *> windowCanvases() const;
    /// Another canvas of this window takes the pen there, or forwards it as a mouse.
    bool otherTakesPen(QPointF scenePosition) const;
    /// A stroke that started on the canvas keeps the pen until release.
    bool m_tabletGrab = false;
    /// A pen press elsewhere is forwarded as mouse input until release.
    bool m_tabletForward = false;
    bool m_mouseForwarded = false;
    Qt::MouseButton m_forwardButton = Qt::LeftButton;
    QPointer<QQuickWindow> m_filteredWindow;
};

/// One layer of a canvas's page above its text boxes, e.g. ink written on a text box.
class InkLayer : public QQuickItem
{
    Q_OBJECT
    QML_ELEMENT
    Q_PROPERTY(InkCanvas *canvas READ canvas WRITE setCanvas NOTIFY canvasChanged)
    /// 1… a band of the page, or InkCanvas::OverlayLayer.
    Q_PROPERTY(int sheet READ sheet WRITE setSheet NOTIFY sheetChanged)

public:
    explicit InkLayer(QQuickItem *parent = nullptr);
    InkCanvas *canvas() const { return m_canvas; }
    void setCanvas(InkCanvas *canvas);
    int sheet() const { return m_layer; }
    void setSheet(int layer);

Q_SIGNALS:
    void canvasChanged();
    void sheetChanged();

protected:
    QSGNode *updatePaintNode(QSGNode *oldNode, UpdatePaintNodeData *data) override;
    void releaseResources() override;

private:
    QPointer<InkCanvas> m_canvas;
    QMetaObject::Connection m_repaint;
    int m_layer = 1;
    /// The nodes were built for another canvas or layer.
    bool m_rebuild = false;
    InkCanvas::LayerNodes m_nodes;
};

#endif
