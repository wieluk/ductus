#include "ductus-qt/cpp/soundworker.h"
#include "ductus-qt/cpp/rustconv.h"
#include "ductus-qt/src/ffi.cxx.h"

#include <QIODevice>
#include <QtMath>

#include <algorithm>
#include <cstring>
#include <limits>

using namespace Qt::StringLiterals;

namespace {

constexpr int kRate = 48000;

/// Plain mono if the device takes it, else what it prefers: samples are converted here.
QAudioFormat formatFor(const QAudioDevice &device)
{
    QAudioFormat format;
    format.setSampleRate(kRate);
    format.setChannelCount(1);
    format.setSampleFormat(QAudioFormat::Float);
    return device.isFormatSupported(format) ? format : device.preferredFormat();
}

template <typename T>
float sampleFrom(const char *data)
{
    T value;
    std::memcpy(&value, data, sizeof value);
    if constexpr (std::is_same_v<T, float>)
        return value;
    else if constexpr (std::is_same_v<T, quint8>)
        return (value - 128) / 128.0f;
    else
        return float(value / -double(std::numeric_limits<T>::min()));
}

float readSample(const char *data, QAudioFormat::SampleFormat format)
{
    switch (format) {
    case QAudioFormat::UInt8: return sampleFrom<quint8>(data);
    case QAudioFormat::Int16: return sampleFrom<qint16>(data);
    case QAudioFormat::Int32: return sampleFrom<qint32>(data);
    case QAudioFormat::Float: return sampleFrom<float>(data);
    default: return 0;
    }
}

template <typename T>
void storeSample(char *data, float sample)
{
    T value;
    if constexpr (std::is_same_v<T, float>)
        value = sample;
    else if constexpr (std::is_same_v<T, quint8>)
        value = quint8(qRound(128 + sample * 127));
    else
        value = T(double(sample) * std::numeric_limits<T>::max());
    std::memcpy(data, &value, sizeof value);
}

void writeSample(char *data, QAudioFormat::SampleFormat format, float sample)
{
    sample = std::clamp(sample, -1.0f, 1.0f);
    switch (format) {
    case QAudioFormat::UInt8: return storeSample<quint8>(data, sample);
    case QAudioFormat::Int16: return storeSample<qint16>(data, sample);
    case QAudioFormat::Int32: return storeSample<qint32>(data, sample);
    case QAudioFormat::Float: return storeSample<float>(data, sample);
    default: return;
    }
}

}

/// What the sound system reads the recording from.
class SoundWorker::Speaker : public QIODevice
{
public:
    Speaker(PlayerHandle &player, const QAudioFormat &format)
        : m_player(player)
        , m_format(format)
    {
        open(QIODevice::ReadOnly);
    }

    bool isSequential() const override { return true; }
    // There is more until the end is read.
    qint64 bytesAvailable() const override { return m_ended ? 0 : 1 << 20; }
    bool ended() const { return m_ended; }
    QString error() const { return m_error; }

protected:
    qint64 readData(char *data, qint64 size) override
    {
        const int frame = m_format.bytesPerFrame();
        if (m_ended || frame <= 0 || size < frame)
            return 0;
        m_samples.resize(std::size_t(size / frame));
        std::size_t count = 0;
        try {
            count = m_player.read({m_samples.data(), m_samples.size()});
        } catch (const rust::Error &e) {
            m_error = QString::fromUtf8(e.what());
        }
        if (count == 0) {
            m_ended = true;
            return 0;
        }
        const int width = m_format.bytesPerSample();
        for (std::size_t i = 0; i < count; ++i)
            for (int channel = 0; channel < m_format.channelCount(); ++channel, data += width)
                writeSample(data, m_format.sampleFormat(), m_samples[i]);
        return qint64(count) * frame;
    }

    qint64 writeData(const char *, qint64) override { return -1; }

private:
    PlayerHandle &m_player;
    QAudioFormat m_format;
    std::vector<float> m_samples;
    bool m_ended = false;
    QString m_error;
};

SoundWorker::SoundWorker(QObject *parent)
    : QObject(parent)
    // Children, so that they move to the thread with it.
    , m_toneTimer(this)
    , m_playTimer(this)
{
    m_toneTimer.setInterval(20);
    connect(&m_toneTimer, &QTimer::timeout, this, [this] {
        const quint64 due = quint64(m_toneClock.elapsed()) * kRate / 1000;
        std::vector<float> samples;
        for (; m_toneSamples < due; ++m_toneSamples)
            samples.push_back(0.3f * float(qSin(2 * M_PI * 440 * double(m_toneSamples) / kRate)));
        record(samples);
    });
    m_playTimer.setTimerType(Qt::PreciseTimer);
    m_playTimer.setInterval(30);
    connect(&m_playTimer, &QTimer::timeout, this, &SoundWorker::reportPosition);
}

SoundWorker::~SoundWorker()
{
    close();
    stopRecording();
}

bool SoundWorker::pretends()
{
#ifdef DUCTUS_TEST_HOOKS
    return qEnvironmentVariableIsSet("DUCTUS_FAKE_SOUND");
#else
    return false;
#endif
}

void SoundWorker::startRecording(const QAudioDevice &device, const QString &file)
{
    stopRecording();
    m_paused = false;
    m_rest.clear();
    const QAudioFormat format = pretends() ? QAudioFormat() : formatFor(device);
    const int rate = pretends() ? kRate : format.sampleRate();
    try {
        m_recorder.emplace(create_recorder(toStd(file), std::uint32_t(rate)));
    } catch (const rust::Error &e) {
        Q_EMIT recordingFailed(QString::fromUtf8(e.what()));
        return;
    }
    if (pretends()) {
        m_toneSamples = 0;
        m_toneClock.start();
        m_toneTimer.start();
        return;
    }
    m_source = std::make_unique<QAudioSource>(device, format);
    // Room for a moment when the computer is busy.
    m_source->setBufferSize(format.bytesForDuration(2'000'000));
    connect(m_source.get(), &QAudioSource::stateChanged, this, [this](QAudio::State state) {
        if (state == QAudio::StoppedState && m_source && m_source->error() != QAudio::NoError)
            Q_EMIT recordingFailed(tr("The microphone stopped working."));
    }, Qt::QueuedConnection);
    m_input = m_source->start();
    if (!m_input || m_source->error() != QAudio::NoError) {
        Q_EMIT recordingFailed(tr("The microphone can't be used. Another app may be using it, or the system doesn't allow it."));
        return;
    }
    connect(m_input, &QIODevice::readyRead, this, &SoundWorker::readMicrophone);
}

void SoundWorker::readMicrophone()
{
    if (!m_source || !m_input)
        return;
    const QByteArray data = m_rest + m_input->readAll();
    const QAudioFormat format = m_source->format();
    const int frame = format.bytesPerFrame();
    const int width = format.bytesPerSample();
    if (frame <= 0)
        return;
    std::vector<float> samples(std::size_t(data.size() / frame));
    const char *in = data.constData();
    for (float &sample : samples) {
        float sum = 0;
        for (int channel = 0; channel < format.channelCount(); ++channel, in += width)
            sum += readSample(in, format.sampleFormat());
        sample = sum / float(format.channelCount());
    }
    m_rest = data.right(data.size() % frame);
    record(samples);
}

void SoundWorker::record(const std::vector<float> &samples)
{
    if (!m_recorder || m_paused || samples.empty())
        return;
    RecorderHandle &recorder = **m_recorder;
    try {
        recorder.push({samples.data(), samples.size()});
    } catch (const rust::Error &e) {
        // A full disk, say: every further block would fail too.
        m_paused = true;
        Q_EMIT recordingFailed(QString::fromUtf8(e.what()));
        return;
    }
    Q_EMIT recorded(recorder.millis(), recorder.level());
}

void SoundWorker::pauseRecording(bool pause)
{
    if (!m_recorder || pause == m_paused)
        return;
    if (pause)
        readMicrophone();
    m_paused = pause;
    if (pretends()) {
        if (pause) {
            m_toneTimer.stop();
        } else {
            m_toneSamples = 0;
            m_toneClock.start();
            m_toneTimer.start();
        }
    } else if (m_source) {
        // The system's microphone sign goes out in a pause.
        if (pause)
            m_source->suspend();
        else
            m_source->resume();
    }
}

QString SoundWorker::stopRecording()
{
    m_toneTimer.stop();
    readMicrophone();
    m_input = nullptr;
    if (m_source) {
        m_source->disconnect(this);
        m_source->stop();
        m_source.reset();
    }
    if (!m_recorder)
        return {};
    rust::Box<RecorderHandle> recorder = std::move(*m_recorder);
    m_recorder.reset();
    try {
        finish_recorder(std::move(recorder));
    } catch (const rust::Error &e) {
        return QString::fromUtf8(e.what());
    }
    return {};
}

void SoundWorker::open(const QAudioDevice &device, const QString &file, double speed, bool improved,
                       quint64 take)
{
    close();
    m_output = device;
    m_file = file;
    m_speed = speed;
    m_improved = improved;
    m_take = take;
    m_rate = device.isNull() ? kRate : formatFor(device).sampleRate();
    try {
        m_player.emplace(open_player(toStd(file), std::uint32_t(m_rate)));
        (*m_player)->set_speed(speed);
        (*m_player)->set_improved(improved);
    } catch (const rust::Error &e) {
        failPlaying(QString::fromUtf8(e.what()));
        return;
    }
    Q_EMIT opened((*m_player)->length(), take);
}

void SoundWorker::close()
{
    pause();
    m_player.reset();
}

void SoundWorker::play(const QAudioDevice &device)
{
    if (!m_player || m_playing)
        return;
    // Headphones came or went since: the new device may want another rate.
    if (device != m_output) {
        const quint64 at = (*m_player)->position();
        open(device, m_file, m_speed, m_improved, m_take);
        if (!m_player)
            return;
        seek(at, m_take);
    }
    m_playing = true;
    startSink();
    if (m_playing)
        m_playTimer.start();
}

void SoundWorker::startSink()
{
    m_silentSamples = 0;
    m_silentClock.start();
    if (m_output.isNull())
        return;
    const QAudioFormat format = formatFor(m_output);
    m_speaker = std::make_unique<Speaker>(**m_player, format);
    m_sink = std::make_unique<QAudioSink>(m_output, format);
    m_sink->setBufferSize(format.bytesForDuration(200'000));
    m_sink->start(m_speaker.get());
    if (m_sink->error() != QAudio::NoError && m_sink->error() != QAudio::UnderrunError)
        failPlaying(tr("The sound can't be played on this device."));
}

void SoundWorker::stopSink()
{
    if (m_sink) {
        // What is buffered would be heard after a seek, so it is dropped.
        m_sink->reset();
        m_sink.reset();
    }
    m_speaker.reset();
}

void SoundWorker::pause()
{
    if (!m_playing)
        return;
    m_playing = false;
    m_playTimer.stop();
    if (!m_player)
        return;
    // Read ahead but not heard: playing goes on from what was heard last.
    quint64 heard = (*m_player)->position();
    if (m_sink) {
        const qint64 waiting = m_sink->format().durationForBytes(qint32(m_sink->bufferSize() - m_sink->bytesFree())) / 1000;
        heard -= std::min(heard, quint64(double(std::max<qint64>(waiting, 0)) * m_speed));
    }
    const bool ahead = m_sink != nullptr;
    stopSink();
    if (ahead)
        seek(heard, m_take);
}

void SoundWorker::reportPosition()
{
    if (!m_player || !m_playing)
        return;
    PlayerHandle &player = **m_player;
    bool ended = false;
    quint64 waiting = 0;
    if (m_sink) {
        if (!m_speaker->error().isEmpty())
            return failPlaying(m_speaker->error());
        if (m_sink->state() == QAudio::StoppedState)
            return failPlaying(tr("The sound can't be played on this device."));
        const qsizetype bytes = std::max<qsizetype>(m_sink->bufferSize() - m_sink->bytesFree(), 0);
        waiting = quint64(double(m_sink->format().durationForBytes(qint32(bytes))) / 1000 * m_speed);
        ended = m_speaker->ended() && (waiting == 0 || m_sink->state() == QAudio::IdleState);
    } else {
        const quint64 due = quint64(m_silentClock.elapsed()) * quint64(m_rate) / 1000;
        std::vector<float> dropped(due - std::min(due, m_silentSamples));
        m_silentSamples = due;
        try {
            ended = !dropped.empty() && player.read({dropped.data(), dropped.size()}) < dropped.size();
        } catch (const rust::Error &e) {
            return failPlaying(QString::fromUtf8(e.what()));
        }
    }
    if (ended) {
        m_playing = false;
        m_playTimer.stop();
        stopSink();
        Q_EMIT finished(m_take);
        return;
    }
    const quint64 position = player.position();
    Q_EMIT played(position - std::min(position, waiting), m_take);
}

void SoundWorker::seek(quint64 ms, quint64 take)
{
    m_take = take;
    if (!m_player)
        return;
    stopSink();
    try {
        (*m_player)->seek(ms);
    } catch (const rust::Error &e) {
        failPlaying(QString::fromUtf8(e.what()));
        return;
    }
    if (m_playing)
        startSink();
}

void SoundWorker::setSpeed(double speed)
{
    m_speed = speed;
    if (!m_player)
        return;
    try {
        (*m_player)->set_speed(speed);
    } catch (const rust::Error &e) {
        failPlaying(QString::fromUtf8(e.what()));
    }
}

void SoundWorker::setImproved(bool on)
{
    m_improved = on;
    if (!m_player)
        return;
    try {
        (*m_player)->set_improved(on);
    } catch (const rust::Error &e) {
        failPlaying(QString::fromUtf8(e.what()));
    }
}

void SoundWorker::failPlaying(const QString &reason)
{
    m_playing = false;
    m_playTimer.stop();
    stopSink();
    Q_EMIT playingFailed(reason, m_take);
}
