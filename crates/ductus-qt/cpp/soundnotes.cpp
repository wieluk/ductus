#include "ductus-qt/cpp/soundnotes.h"
#include "ductus-qt/cpp/appcontroller.h"
#include "ductus-qt/cpp/rustconv.h"
#include "ductus-qt/src/ffi.cxxqt.h"

#include <QCoreApplication>
#include <QDateTime>
#include <QLocale>
#include <QMediaDevices>
#include <QPermissions>
#include <QSettings>

#include <algorithm>

#if defined(Q_OS_ANDROID)
#include <QJniObject>
#elif defined(Q_OS_LINUX)
#include <QDBusConnection>
#include <QDBusMessage>
#include <QDBusObjectPath>
#include <QDBusReply>
#elif defined(Q_OS_WIN)
// Else it makes macros of min and max.
#define NOMINMAX
#include <objbase.h>
#include <windows.h>
#endif

using namespace Qt::StringLiterals;

namespace {

const QString kIdFormat = u"yyyyMMddHHmmss"_s;

/// The screen going dark would end the lecture's recording on many devices.
void keepAwake(bool on)
{
    if (SoundWorker::pretends())
        return;
#if defined(Q_OS_ANDROID)
    QNativeInterface::QAndroidApplication::runOnAndroidMainThread([on] {
        const QJniObject activity = QNativeInterface::QAndroidApplication::context();
        const QJniObject window = activity.callObjectMethod("getWindow", "()Landroid/view/Window;");
        constexpr jint keepScreenOn = 128;
        if (window.isValid())
            window.callMethod<void>(on ? "addFlags" : "clearFlags", "(I)V", keepScreenOn);
    });
#elif defined(Q_OS_LINUX)
    static QString request;
    QDBusConnection bus = QDBusConnection::sessionBus();
    if (!request.isEmpty()) {
        bus.send(QDBusMessage::createMethodCall(u"org.freedesktop.portal.Desktop"_s, request,
                                                u"org.freedesktop.portal.Request"_s, u"Close"_s));
        request.clear();
    }
    if (!on || !bus.isConnected())
        return;
    QDBusMessage call = QDBusMessage::createMethodCall(
        u"org.freedesktop.portal.Desktop"_s, u"/org/freedesktop/portal/desktop"_s,
        u"org.freedesktop.portal.Inhibit"_s, u"Inhibit"_s);
    constexpr uint suspend = 4;
    constexpr uint idle = 8;
    call << QString() << (suspend | idle)
         << QVariantMap{{u"reason"_s, SoundNotes::tr("Recording")}};
    // Desktops without the portal go on as they are set up.
    const QDBusReply<QDBusObjectPath> reply = bus.call(call, QDBus::Block, 500);
    if (reply.isValid())
        request = reply.value().path();
#elif defined(Q_OS_WIN)
    SetThreadExecutionState(on ? ES_CONTINUOUS | ES_SYSTEM_REQUIRED | ES_DISPLAY_REQUIRED : ES_CONTINUOUS);
#else
    Q_UNUSED(on);
#endif
}

QAudioDevice speaker()
{
    return SoundWorker::pretends() ? QAudioDevice() : QMediaDevices::defaultAudioOutput();
}

quint64 newId()
{
#ifdef DUCTUS_TEST_HOOKS
    // Tests know the file's name in advance.
    if (const quint64 id = qEnvironmentVariable("DUCTUS_FAKE_SOUND").toULongLong(); id > 1)
        return id;
#endif
    return QDateTime::currentDateTime().toString(kIdFormat).toULongLong();
}

}

SoundNotes::SoundNotes(AppController *app)
    : QObject(app)
    , m_app(app)
    , m_worker(new SoundWorker)
    , m_improved(QSettings().value(u"sound/improved"_s, true).toBool())
{
    m_thread.setObjectName(u"sound"_s);
    m_worker->moveToThread(&m_thread);
#ifdef Q_OS_WIN
    connect(&m_thread, &QThread::started, m_worker, [] { CoInitializeEx(nullptr, COINIT_MULTITHREADED); });
#endif
    connect(&m_thread, &QThread::finished, m_worker, &QObject::deleteLater);
    connect(m_worker, &SoundWorker::recorded, this, &SoundNotes::onRecorded);
    connect(m_worker, &SoundWorker::recordingFailed, this, [this](const QString &reason) {
        if (!recording())
            return;
        // What there is stays with the page.
        stopRecording();
        Q_EMIT m_app->errorOccurred(tr("The recording stopped: %1").arg(reason));
    });
    connect(m_worker, &SoundWorker::opened, this, [this](quint64 length, quint64 take) {
        if (take != m_take)
            return;
        m_length = length;
        Q_EMIT playerChanged();
    });
    connect(m_worker, &SoundWorker::played, this, [this](quint64 ms, quint64 take) {
        if (take == m_take && m_playing)
            showPosition(ms);
    });
    connect(m_worker, &SoundWorker::finished, this, [this](quint64 take) {
        if (take != m_take)
            return;
        setPlaying(false);
        showPosition(m_length);
    });
    connect(m_worker, &SoundWorker::playingFailed, this, [this](const QString &reason, quint64 take) {
        if (take != m_take)
            return;
        setPlaying(false);
        Q_EMIT m_app->errorOccurred(tr("The recording can't be played: %1").arg(reason));
    });
    m_clock.setInterval(100);
    connect(&m_clock, &QTimer::timeout, this, [this] {
        tellTime();
        Q_EMIT recordedChanged();
    });
    connect(app, &AppController::currentPageChanged, this, &SoundNotes::refresh);
}

SoundNotes::~SoundNotes()
{
    m_thread.quit();
    m_thread.wait();
    // Never started: there is no thread to delete it.
    if (!m_thread.isFinished())
        delete m_worker;
}

QString SoundNotes::pageOn(const InkCanvas *canvas) const
{
    if (!canvas)
        return {};
    return canvas == m_app->canvas() ? m_app->currentPage()
           : canvas == m_app->otherCanvas() ? m_app->otherPage()
                                            : QString();
}

void SoundNotes::refresh()
{
    const QString page = m_app->currentPage();
    const bool available = !page.isEmpty() && !m_app->library().recordings(toStd(page)).empty();
    if (available != m_available) {
        m_available = available;
        Q_EMIT availableChanged();
    }
}

void SoundNotes::hookCanvas(InkCanvas *canvas)
{
    connect(canvas, &InkCanvas::documentOpened, this, [this, canvas] { followCanvas(canvas); });
    connect(canvas, &InkCanvas::momentTapped, this, [this, canvas](quint64 recording, quint32 ms) {
        if (canvas != m_canvas)
            return;
        const int index = int(m_ids.indexOf(recording));
        // A little earlier: what is written down was said just before.
        const quint64 at = ms > 2000 ? ms - 2000 : 0;
        if (index == m_current)
            seek(double(at));
        else if (index >= 0)
            load(index, at, m_playing);
    });
}

void SoundNotes::followCanvas(InkCanvas *canvas)
{
    // The controller knows the new page only after this.
    QTimer::singleShot(0, canvas, [this, canvas] {
        tellTime();
        if (canvas != m_canvas)
            return;
        if (pageOn(canvas) != m_page)
            closePlayer();
        else
            showPosition(m_position);
    });
}

// Recording

void SoundNotes::record()
{
    if (recording() || m_asking || m_app->currentPage().isEmpty())
        return;
    if (SoundWorker::pretends()) {
        beginRecording();
        return;
    }
    const QMicrophonePermission microphone;
    switch (qApp->checkPermission(microphone)) {
    case Qt::PermissionStatus::Granted:
        beginRecording();
        break;
    case Qt::PermissionStatus::Undetermined:
        m_asking = true;
        qApp->requestPermission(microphone, this, [this](const QPermission &answer) {
            m_asking = false;
            if (answer.status() == Qt::PermissionStatus::Granted)
                beginRecording();
            else
                Q_EMIT m_app->errorOccurred(tr("Ductus may not use the microphone. Allow it in the system's settings to record."));
        });
        break;
    case Qt::PermissionStatus::Denied:
        Q_EMIT m_app->errorOccurred(tr("Ductus may not use the microphone. Allow it in the system's settings to record."));
        break;
    }
}

void SoundNotes::beginRecording()
{
    const QString page = m_app->currentPage();
    if (recording() || page.isEmpty())
        return;
    const QAudioDevice device = SoundWorker::pretends() ? QAudioDevice() : QMediaDevices::defaultAudioInput();
    if (device.isNull() && !SoundWorker::pretends()) {
        Q_EMIT m_app->errorOccurred(tr("No microphone was found."));
        return;
    }
    closePlayer();
    quint64 id = newId();
    const rust::Vec<std::uint64_t> taken = m_app->library().recordings(toStd(page));
    while (std::find(taken.begin(), taken.end(), id) != taken.end())
        ++id;
    QString file;
    if (!m_app->attempt([&] { file = toQ(m_app->library().begin_recording(toStd(page), id)); }))
        return;
    m_recording = id;
    m_recordingPage = page;
    m_paused = false;
    m_recorded = 0;
    m_level = 0;
    m_silentSince = 0;
    if (!m_thread.isRunning())
        m_thread.start();
    post([worker = m_worker, device, file] { worker->startRecording(device, file); });
    m_clock.start();
    tellTime();
    keepAwake(true);
    Q_EMIT recordingChanged();
    Q_EMIT recordedChanged();
}

void SoundNotes::onRecorded(quint64 ms, float level)
{
    if (!recording())
        return;
    m_recorded = ms;
    // Falls slowly, so that the meter can be read.
    m_level = std::max(level, m_level * 0.85f);
    // Even a quiet room is louder than this.
    if (level > 0.0003f)
        m_silentSince = -1;
    else if (m_silentSince < 0)
        m_silentSince = qint64(ms);
    tellTime();
}

void SoundNotes::tellTime()
{
    if (!recording())
        return;
    for (InkCanvas *canvas : {m_app->canvas(), m_app->otherCanvas()}) {
        if (canvas && pageOn(canvas) == m_recordingPage)
            canvas->engine().set_recording_time(m_recording, std::uint32_t(m_recorded));
    }
}

void SoundNotes::pauseRecording(bool pause)
{
    if (!recording() || pause == m_paused)
        return;
    m_paused = pause;
    m_level = 0;
    m_silentSince = -1;
    post([worker = m_worker, pause] { worker->pauseRecording(pause); });
    keepAwake(!pause);
    Q_EMIT recordingChanged();
}

void SoundNotes::stopRecording()
{
    if (!recording())
        return;
    QString problem;
    postAndWait([worker = m_worker, &problem] { problem = worker->stopRecording(); });
    m_clock.stop();
    keepAwake(false);
    for (InkCanvas *canvas : {m_app->canvas(), m_app->otherCanvas()}) {
        if (canvas)
            canvas->engine().set_recording_time(0, 0);
    }
    const quint64 id = std::exchange(m_recording, 0);
    const QString page = std::exchange(m_recordingPage, {});
    m_paused = false;
    Q_EMIT recordingChanged();
    QString kept;
    const bool ok = m_app->attempt([&] {
        kept = toQ(m_app->library().keep_recording(id, toStd(tr("Recording")), m_app->canvas()->engine()));
    });
    if (!problem.isEmpty())
        Q_EMIT m_app->errorOccurred(tr("The recording stopped: %1").arg(problem));
    else if (ok && kept.isEmpty())
        Q_EMIT m_app->errorOccurred(tr("The microphone gave no sound, so there is no recording."));
    else if (ok && kept != page)
        Q_EMIT m_app->notice(tr("Its page is gone, so the recording has a new one: %1").arg(m_app->displayName(kept)));
    else if (ok)
        Q_EMIT m_app->notice(tr("The recording is kept with the page."));
    if (!kept.isEmpty() && kept != page)
        m_app->refreshTree();
    refresh();
}

void SoundNotes::recover()
{
    if (recording())
        return;
    QStringList pages;
    for (const std::uint64_t id : m_app->library().unfinished_recordings()) {
        m_app->attempt([&] {
            const QString page = toQ(m_app->library().keep_recording(id, toStd(tr("Recording")), m_app->canvas()->engine()));
            if (!page.isEmpty() && !pages.contains(page))
                pages << page;
        });
    }
    if (pages.isEmpty())
        return;
    // Ductus is just starting: the window can't show it yet.
    const QString text = tr("A recording that was cut off is kept with its page: %1").arg(m_app->displayName(pages.last()));
    QTimer::singleShot(1500, this, [this, text] { Q_EMIT m_app->notice(text); });
}

// Playing

QStringList SoundNotes::recordings() const
{
    QStringList out;
    for (const quint64 id : m_ids) {
        const QDateTime start = QDateTime::fromString(QString::number(id), kIdFormat);
        out << (start.isValid() ? QLocale().toString(start, QLocale::ShortFormat) : QString::number(id));
    }
    return out;
}

void SoundNotes::openPlayer()
{
    InkCanvas *canvas = m_app->canvas();
    const QString page = m_app->currentPage();
    if (recording() || !canvas || page.isEmpty())
        return;
    closePlayer();
    for (const std::uint64_t id : m_app->library().recordings(toStd(page)))
        m_ids << id;
    refresh();
    if (m_ids.isEmpty())
        return;
    m_canvas = canvas;
    m_page = page;
    if (!SoundWorker::pretends() && speaker().isNull())
        Q_EMIT m_app->notice(tr("No speaker was found: the ink plays without sound."));
    load(int(m_ids.size()) - 1, 0, true);
}

void SoundNotes::load(int recording, quint64 at, bool play)
{
    m_current = recording;
    m_length = 0;
    const quint64 take = ++m_take;
    const QString file = toQ(m_app->library().recording_file(toStd(m_page), m_ids.at(recording)));
    if (!m_thread.isRunning())
        m_thread.start();
    post([worker = m_worker, device = speaker(), file, speed = m_speed, improved = m_improved, take] {
        worker->open(device, file, speed, improved, take);
    });
    setPlaying(false);
    m_canvas->followReplay();
    showPosition(at);
    if (at > 0)
        post([worker = m_worker, at, take] { worker->seek(at, take); });
    Q_EMIT playerChanged();
    if (play)
        this->play();
}

void SoundNotes::choose(int recording)
{
    if (m_canvas && recording != m_current && recording >= 0 && recording < m_ids.size())
        load(recording, 0, m_playing);
}

void SoundNotes::closePlayer()
{
    if (m_page.isEmpty())
        return;
    ++m_take;
    // Waits, so that the file can be moved or deleted.
    postAndWait([worker = m_worker] { worker->close(); });
    setPlaying(false);
    if (m_canvas)
        m_canvas->showReplay(0, 0);
    m_canvas = nullptr;
    m_page.clear();
    m_ids.clear();
    m_current = -1;
    m_position = 0;
    m_length = 0;
    Q_EMIT positionChanged();
    Q_EMIT playerChanged();
}

void SoundNotes::play()
{
    if (!m_canvas || m_playing)
        return;
    if (m_length > 0 && m_position >= m_length)
        seek(0);
    m_canvas->followReplay();
    post([worker = m_worker, device = speaker()] { worker->play(device); });
    setPlaying(true);
}

void SoundNotes::pause()
{
    if (!m_playing)
        return;
    post([worker = m_worker] { worker->pause(); });
    setPlaying(false);
}

void SoundNotes::seek(double ms)
{
    if (!m_canvas)
        return;
    const auto at = quint64(std::clamp(ms, 0.0, double(m_length)));
    const quint64 take = ++m_take;
    post([worker = m_worker, at, take] { worker->seek(at, take); });
    // It may have come to its end while the slider was dragged.
    if (m_playing)
        post([worker = m_worker, device = speaker()] { worker->play(device); });
    m_canvas->followReplay();
    showPosition(at);
}

void SoundNotes::scrub(double ms)
{
    if (!m_canvas)
        return;
    // Positions of the sound still playing are ignored until the seek.
    ++m_take;
    m_canvas->followReplay();
    showPosition(quint64(std::clamp(ms, 0.0, double(m_length))));
}

void SoundNotes::showPosition(quint64 ms)
{
    m_position = ms;
    if (m_canvas && m_current >= 0)
        m_canvas->showReplay(m_ids.at(m_current), quint32(ms));
    Q_EMIT positionChanged();
}

void SoundNotes::setPlaying(bool playing)
{
    if (playing == m_playing)
        return;
    m_playing = playing;
    Q_EMIT playingChanged();
}

void SoundNotes::setSpeed(double speed)
{
    speed = std::clamp(speed, 0.5, 3.0);
    if (qFuzzyCompare(speed, m_speed))
        return;
    m_speed = speed;
    post([worker = m_worker, speed] { worker->setSpeed(speed); });
    Q_EMIT speedChanged();
}

void SoundNotes::setImproved(bool on)
{
    if (on == m_improved)
        return;
    m_improved = on;
    QSettings().setValue(u"sound/improved"_s, on);
    post([worker = m_worker, on] { worker->setImproved(on); });
    Q_EMIT improvedChanged();
}

void SoundNotes::removeCurrent()
{
    if (m_current < 0)
        return;
    const QString page = m_page;
    const quint64 id = m_ids.at(m_current);
    closePlayer();
    if (m_app->attempt([&] { m_app->library().remove_recording(toStd(page), id); }))
        Q_EMIT m_app->notice(tr("The recording was deleted."));
    refresh();
}

// The library

void SoundNotes::follow(const std::function<QString(const QString &)> &moved)
{
    if (!recording())
        return;
    const QString page = moved(m_recordingPage);
    if (page == m_recordingPage)
        return;
    m_recordingPage = page;
    m_app->attempt([&] { m_app->library().note_recording(toStd(page), m_recording); });
    Q_EMIT recordingChanged();
}

void SoundNotes::release(const std::function<bool(const QString &)> &goes)
{
    if (!m_page.isEmpty() && goes(m_page))
        closePlayer();
}

void SoundNotes::leave(const std::function<bool(const QString &)> &goes)
{
    release(goes);
    if (recording() && goes(m_recordingPage))
        stopRecording();
}

void SoundNotes::leaveAll()
{
    stopRecording();
    closePlayer();
}
