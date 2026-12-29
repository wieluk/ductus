// Include guards: the build reaches headers through two include paths.
#ifndef DUCTUS_SOUNDWORKER_H
#define DUCTUS_SOUNDWORKER_H

#include <QAudioDevice>
#include <QAudioFormat>
#include <QAudioSink>
#include <QAudioSource>
#include <QElapsedTimer>
#include <QPointer>
#include <QTimer>

#include "rust/cxx.h"

#include <memory>
#include <optional>
#include <vector>

struct RecorderHandle;
struct PlayerHandle;

/// Talks to the microphone and the speaker on a thread of its own, so that saving or drawing a page
/// never leaves a gap in a recording.
class SoundWorker : public QObject
{
    Q_OBJECT

public:
    explicit SoundWorker(QObject *parent = nullptr);
    ~SoundWorker() override;

    /// Tests run without sound hardware: a tone is recorded, and nothing is heard.
    static bool pretends();

    void startRecording(const QAudioDevice &device, const QString &file);
    void pauseRecording(bool pause);
    /// The file is complete once this returns; an error text if it isn't.
    QString stopRecording();

    /// Without a device it plays silently. `take` comes back with every position, to tell those
    /// before a seek or of another recording from the current ones.
    void open(const QAudioDevice &device, const QString &file, double speed, bool improved, quint64 take);
    void close();
    void play(const QAudioDevice &device);
    void pause();
    void seek(quint64 ms, quint64 take);
    void setSpeed(double speed);
    void setImproved(bool on);

Q_SIGNALS:
    void recorded(quint64 ms, float level);
    /// It stops here; what was recorded before is kept.
    void recordingFailed(const QString &reason);
    void opened(quint64 length, quint64 take);
    void played(quint64 ms, quint64 take);
    void finished(quint64 take);
    void playingFailed(const QString &reason, quint64 take);

private:
    class Speaker;

    void record(const std::vector<float> &samples);
    void readMicrophone();
    void startSink();
    void stopSink();
    void reportPosition();
    void failPlaying(const QString &reason);

    std::optional<rust::Box<RecorderHandle>> m_recorder;
    std::unique_ptr<QAudioSource> m_source;
    QPointer<QIODevice> m_input;
    QByteArray m_rest;
    bool m_paused = false;
    /// Drives a pretended microphone.
    QTimer m_toneTimer;
    QElapsedTimer m_toneClock;
    quint64 m_toneSamples = 0;

    std::optional<rust::Box<PlayerHandle>> m_player;
    QString m_file;
    QAudioDevice m_output;
    int m_rate = 0;
    double m_speed = 1;
    bool m_improved = true;
    quint64 m_take = 0;
    std::unique_ptr<Speaker> m_speaker;
    std::unique_ptr<QAudioSink> m_sink;
    bool m_playing = false;
    /// Reports positions, and without a speaker moves on by itself.
    QTimer m_playTimer;
    QElapsedTimer m_silentClock;
    quint64 m_silentSamples = 0;
};

#endif
