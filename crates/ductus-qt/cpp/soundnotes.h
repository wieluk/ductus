// Include guards: the build reaches headers through two include paths.
#ifndef DUCTUS_SOUNDNOTES_H
#define DUCTUS_SOUNDNOTES_H

#include <QObject>
#include <QPointer>
#include <QThread>
#include <QTimer>
#include <QVariantList>
#include <QtQml/qqmlregistration.h>

#include "ductus-qt/cpp/inkcanvas.h"
#include "ductus-qt/cpp/soundworker.h"

#include <functional>

class AppController;

/// Records what is said while a page is written on, and plays it back with the ink appearing as it
/// was written.
class SoundNotes : public QObject
{
    Q_OBJECT
    QML_ANONYMOUS

    Q_PROPERTY(bool recording READ recording NOTIFY recordingChanged)
    Q_PROPERTY(bool paused READ paused NOTIFY recordingChanged)
    /// The page the recording belongs to; others may be open meanwhile.
    Q_PROPERTY(QString recordingPage READ recordingPage NOTIFY recordingChanged)
    Q_PROPERTY(double recorded READ recorded NOTIFY recordedChanged)
    /// How loud it is, 0 to 1.
    Q_PROPERTY(qreal level READ level NOTIFY recordedChanged)
    /// Nothing has come from the microphone for a while: it is muted, or the wrong one.
    Q_PROPERTY(bool silent READ silent NOTIFY recordedChanged)

    /// The active page has recordings.
    Q_PROPERTY(bool available READ available NOTIFY availableChanged)
    /// Whose page is played, or null.
    Q_PROPERTY(InkCanvas *canvas READ canvas NOTIFY playerChanged)
    /// When each recording of that page was started, oldest first.
    Q_PROPERTY(QStringList recordings READ recordings NOTIFY playerChanged)
    Q_PROPERTY(int current READ current NOTIFY playerChanged)
    Q_PROPERTY(bool playing READ playing NOTIFY playingChanged)
    Q_PROPERTY(double position READ position NOTIFY positionChanged)
    Q_PROPERTY(double length READ length NOTIFY playerChanged)
    Q_PROPERTY(double speed READ speed WRITE setSpeed NOTIFY speedChanged)
    /// Less noise and even loudness, for speech.
    Q_PROPERTY(bool improved READ improved WRITE setImproved NOTIFY improvedChanged)

public:
    explicit SoundNotes(AppController *app);
    ~SoundNotes() override;

    bool recording() const { return m_recording != 0; }
    bool paused() const { return m_paused; }
    QString recordingPage() const { return m_recordingPage; }
    double recorded() const { return double(m_recorded); }
    qreal level() const { return m_level; }
    bool silent() const { return m_silentSince >= 0 && double(m_recorded) - double(m_silentSince) > 5000; }
    bool available() const { return m_available; }
    InkCanvas *canvas() const { return m_canvas; }
    QStringList recordings() const;
    int current() const { return m_current; }
    bool playing() const { return m_playing; }
    double position() const { return double(m_position); }
    double length() const { return double(m_length); }
    double speed() const { return m_speed; }
    void setSpeed(double speed);
    bool improved() const { return m_improved; }
    void setImproved(bool on);

    /// Records for the active page, asking for the microphone first where needed.
    Q_INVOKABLE void record();
    Q_INVOKABLE void pauseRecording(bool pause);
    /// Keeps the recording with its page.
    Q_INVOKABLE void stopRecording();
    /// The active page's newest recording from the start.
    Q_INVOKABLE void openPlayer();
    Q_INVOKABLE void closePlayer();
    Q_INVOKABLE void choose(int recording);
    Q_INVOKABLE void play();
    Q_INVOKABLE void pause();
    Q_INVOKABLE void seek(double ms);
    /// While the slider is dragged the page follows at once, the sound once it is let go.
    Q_INVOKABLE void scrub(double ms);
    /// Deletes the recording being played. The ink stays.
    Q_INVOKABLE void removeCurrent();

    /// The recordings of the active page may be others now.
    void refresh();
    /// A page or folder has moved.
    void follow(const std::function<QString(const QString &)> &moved);
    /// A page or folder is about to move: Windows can't move files being read.
    void release(const std::function<bool(const QString &)> &goes);
    /// A page or folder is about to be deleted: its recording goes with it.
    void leave(const std::function<bool(const QString &)> &goes);
    /// The library is about to close.
    void leaveAll();
    /// Keeps the recordings a crash cut off.
    void recover();
    void hookCanvas(InkCanvas *canvas);

Q_SIGNALS:
    void recordingChanged();
    void recordedChanged();
    void availableChanged();
    void playerChanged();
    void playingChanged();
    void positionChanged();
    void speedChanged();
    void improvedChanged();

private:
    void beginRecording();
    void tellTime();
    void onRecorded(quint64 ms, float level);
    void load(int recording, quint64 at, bool play);
    void showPosition(quint64 ms);
    void setPlaying(bool playing);
    void followCanvas(InkCanvas *canvas);
    QString pageOn(const InkCanvas *canvas) const;
    /// Runs on the sound thread, after what was asked before.
    template <typename Call>
    void post(Call call)
    {
        QMetaObject::invokeMethod(m_worker, call, Qt::QueuedConnection);
    }
    template <typename Call>
    void postAndWait(Call call)
    {
        QMetaObject::invokeMethod(m_worker, call, Qt::BlockingQueuedConnection);
    }

    AppController *m_app;
    QThread m_thread;
    SoundWorker *m_worker;

    /// Its start as yyyyMMddHHmmss, which is its id; 0 when none is made.
    quint64 m_recording = 0;
    QString m_recordingPage;
    bool m_paused = false;
    bool m_asking = false;
    quint64 m_recorded = 0;
    float m_level = 0;
    qint64 m_silentSince = -1;
    /// Tells the canvas the time, also in a pause.
    QTimer m_clock;

    bool m_available = false;
    QPointer<InkCanvas> m_canvas;
    QString m_page;
    QList<quint64> m_ids;
    int m_current = -1;
    bool m_playing = false;
    quint64 m_position = 0;
    quint64 m_length = 0;
    double m_speed = 1;
    bool m_improved = true;
    /// Every seek starts a new one; positions of earlier ones are out of date.
    quint64 m_take = 0;
};

#endif
