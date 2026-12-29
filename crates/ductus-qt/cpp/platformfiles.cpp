#include "ductus-qt/cpp/platformfiles.h"

#include <QCoreApplication>
#include <QDir>
#include <QFile>
#include <QFileInfo>
#include <QStandardPaths>
#include <QUrl>

#if defined(Q_OS_ANDROID)
#include <QtCore/qcoreapplication_platform.h>
#include <QJniEnvironment>
#include <QJniObject>
#endif

using namespace Qt::StringLiterals;

namespace {

bool isLocal(const QString &fileOrUrl)
{
    const QUrl url(fileOrUrl);
    return url.isLocalFile() || url.scheme().isEmpty() || url.scheme().size() == 1; // C:/…
}

QString localFile(const QString &fileOrUrl)
{
    const QUrl url(fileOrUrl);
    return url.isLocalFile() ? url.toLocalFile() : fileOrUrl;
}

QString cacheFile(const QString &folder, const QString &name)
{
    const QString dir = QStandardPaths::writableLocation(QStandardPaths::CacheLocation)
                        + u'/' + folder;
    QDir().mkpath(dir);
    // The name comes from another app: it never leads out of this folder.
    QString plain = name;
    plain.replace(u'/', u'_').replace(u'\\', u'_');
    while (plain.startsWith(u'.'))
        plain.remove(0, 1);
    return dir + u'/' + (plain.isEmpty() ? u"file"_s : plain);
}

/// The path in shared storage that a storage provider's link names, or "". After `kind` ("tree"
/// or "document") comes the item's id, such as primary:Documents/Notes; in a tree link a
/// "document" part may follow.
QString storagePath(const QString &url, const QString &kind)
{
    const QUrl parsed(url);
    if (parsed.host() != u"com.android.externalstorage.documents")
        return {};
    const QStringList parts = parsed.path(QUrl::FullyDecoded).split(u'/', Qt::SkipEmptyParts);
    const qsizetype at = parts.indexOf(kind);
    if (at < 0 || at + 1 >= parts.size())
        return {};
    QString id = parts.mid(at + 1).join(u'/');
    if (kind == u"tree")
        id = id.section(u"/document/"_s, 0, 0);
    const QString volume = id.section(u':', 0, 0);
    const QString rest = id.section(u':', 1);
    if (rest.split(u'/').contains(u".."_s))
        return {};
    const QString base = volume == u"primary" ? u"/storage/emulated/0"_s
                                               : u"/storage/"_s + volume;
    return rest.isEmpty() ? base : base + u'/' + rest;
}

#if defined(Q_OS_ANDROID)
int sdkVersion()
{
    return QJniObject::getStaticField<jint>("android/os/Build$VERSION", "SDK_INT");
}

QJniObject context()
{
    return QNativeInterface::QAndroidApplication::context();
}
#endif

} // namespace

namespace PlatformFiles {

QString displayName(const QString &fileOrUrl)
{
    // Qt names content:// files by the name the providing app gives them.
    return QFileInfo(localFile(fileOrUrl)).fileName();
}

QString readable(const QString &fileOrUrl)
{
    if (isLocal(fileOrUrl))
        return localFile(fileOrUrl);
    // With access to shared storage, a page in the library opens in place rather than as a copy.
    if (const QString path = storagePath(fileOrUrl, u"document"_s);
        !path.isEmpty() && QFileInfo(path).isFile() && QFileInfo(path).isReadable())
        return path;
    QFile source(fileOrUrl);
    if (!source.open(QIODevice::ReadOnly))
        return {};
    const QString copy = cacheFile(u"opened"_s, displayName(fileOrUrl));
    QFile::remove(copy);
    QFile target(copy);
    if (!target.open(QIODevice::WriteOnly) || target.write(source.readAll()) < 0)
        return {};
    return copy;
}

QString writable(const QString &fileOrUrl)
{
    if (isLocal(fileOrUrl))
        return localFile(fileOrUrl);
    const QString copy = cacheFile(u"saved"_s, displayName(fileOrUrl));
    QFile::remove(copy);
    return copy;
}

bool deliver(const QString &written, const QString &fileOrUrl)
{
    if (isLocal(fileOrUrl))
        return true;
    QFile source(written);
    QFile target(fileOrUrl);
    const bool ok = source.open(QIODevice::ReadOnly)
                    && target.open(QIODevice::WriteOnly | QIODevice::Truncate)
                    && target.write(source.readAll()) >= 0;
    source.close();
    QFile::remove(written);
    return ok;
}

QString folderPath(const QString &pathOrUrl)
{
    if (isLocal(pathOrUrl))
        return localFile(pathOrUrl);
    // content://com.android.externalstorage.documents/tree/primary%3ADocuments%2FNotes
    return storagePath(pathOrUrl, u"tree"_s);
}

#if defined(Q_OS_ANDROID)

bool hasSharedAccess()
{
    if (sdkVersion() >= 30)
        return QJniObject::callStaticMethod<jboolean>("android/os/Environment", "isExternalStorageManager", "()Z");
    const jint granted = context().callMethod<jint>(
        "checkSelfPermission", "(Ljava/lang/String;)I",
        QJniObject::fromString(u"android.permission.WRITE_EXTERNAL_STORAGE"_s).object<jstring>());
    return granted == 0;
}

void requestSharedAccess()
{
    QJniObject activity = context();
    if (sdkVersion() >= 30) {
        const QString package = activity.callObjectMethod("getPackageName", "()Ljava/lang/String;").toString();
        const QJniObject uri = QJniObject::callStaticObjectMethod(
            "android/net/Uri", "parse", "(Ljava/lang/String;)Landroid/net/Uri;",
            QJniObject::fromString(u"package:"_s + package).object<jstring>());
        QJniObject intent("android/content/Intent", "(Ljava/lang/String;Landroid/net/Uri;)V",
                          QJniObject::fromString(u"android.settings.MANAGE_APP_ALL_FILES_ACCESS_PERMISSION"_s)
                              .object<jstring>(),
                          uri.object());
        activity.callMethod<void>("startActivity", "(Landroid/content/Intent;)V", intent.object());
        return;
    }
    QJniEnvironment env;
    const QStringList permissions{u"android.permission.READ_EXTERNAL_STORAGE"_s,
                                  u"android.permission.WRITE_EXTERNAL_STORAGE"_s};
    jobjectArray array = env->NewObjectArray(jsize(permissions.size()), env.findClass("java/lang/String"), nullptr);
    for (qsizetype i = 0; i < permissions.size(); ++i)
        env->SetObjectArrayElement(array, jsize(i), QJniObject::fromString(permissions.at(i)).object<jstring>());
    activity.callMethod<void>("requestPermissions", "([Ljava/lang/String;I)V", array, jint(1));
    env->DeleteLocalRef(array);
}

void moveToBack()
{
    context().callMethod<jboolean>("moveTaskToBack", "(Z)Z", jboolean(true));
}

QString sharedLibraryPath()
{
    const QJniObject dir = QJniObject::callStaticObjectMethod(
        "android/os/Environment", "getExternalStoragePublicDirectory", "(Ljava/lang/String;)Ljava/io/File;",
        QJniObject::fromString(u"Documents"_s).object<jstring>());
    return dir.callObjectMethod("getAbsolutePath", "()Ljava/lang/String;").toString() + u"/Ductus"_s;
}

bool canShare()
{
    return true;
}

bool share(const QString &path, const QString &mimeType)
{
    const QJniObject activity = context();
    const QString authority =
        activity.callObjectMethod("getPackageName", "()Ljava/lang/String;").toString() + u".qtprovider"_s;
    const QJniObject file("java/io/File", "(Ljava/lang/String;)V", QJniObject::fromString(path).object<jstring>());
    const QJniObject uri = QJniObject::callStaticObjectMethod(
        "androidx/core/content/FileProvider", "getUriForFile",
        "(Landroid/content/Context;Ljava/lang/String;Ljava/io/File;)Landroid/net/Uri;", activity.object(),
        QJniObject::fromString(authority).object<jstring>(), file.object());
    QJniEnvironment env;
    if (env.checkAndClearExceptions() || !uri.isValid())
        return false;
    QJniObject intent("android/content/Intent", "(Ljava/lang/String;)V",
                      QJniObject::fromString(u"android.intent.action.SEND"_s).object<jstring>());
    intent.callObjectMethod("setType", "(Ljava/lang/String;)Landroid/content/Intent;",
                            QJniObject::fromString(mimeType).object<jstring>());
    intent.callObjectMethod("putExtra", "(Ljava/lang/String;Landroid/os/Parcelable;)Landroid/content/Intent;",
                            QJniObject::fromString(u"android.intent.extra.STREAM"_s).object<jstring>(), uri.object());
    // FLAG_GRANT_READ_URI_PERMISSION: only the app that is picked may read it.
    intent.callObjectMethod("addFlags", "(I)Landroid/content/Intent;", jint(1));
    const QJniObject chooser = QJniObject::callStaticObjectMethod(
        "android/content/Intent", "createChooser",
        "(Landroid/content/Intent;Ljava/lang/CharSequence;)Landroid/content/Intent;", intent.object(),
        static_cast<jobject>(nullptr));
    activity.callMethod<void>("startActivity", "(Landroid/content/Intent;)V", chooser.object());
    return !env.checkAndClearExceptions();
}

#else

bool canShare()
{
    return false;
}

bool share(const QString &, const QString &)
{
    return false;
}

bool hasSharedAccess()
{
    return true;
}

void requestSharedAccess() {}

void moveToBack() {}

QString sharedLibraryPath()
{
    const QString documents = QStandardPaths::writableLocation(QStandardPaths::DocumentsLocation);
    return canChooseLibrary() ? documents + u"/Ductus"_s : documents;
}

#endif

QString shareFolder()
{
    const QString folder = QStandardPaths::writableLocation(QStandardPaths::CacheLocation) + u"/share"_s;
    QDir(folder).removeRecursively();
    QDir().mkpath(folder);
    return folder;
}

bool canChooseLibrary()
{
#if defined(Q_OS_IOS)
    return false;
#else
    return true;
#endif
}

bool insideApp(const QString &path)
{
#if defined(Q_OS_ANDROID)
    const QString app = QStandardPaths::writableLocation(QStandardPaths::AppDataLocation);
    return path.contains(u"/Android/data/"_s) || path.startsWith(app);
#else
    Q_UNUSED(path);
    return false;
#endif
}

QString displayPath(const QString &path)
{
#if defined(Q_OS_ANDROID)
    if (insideApp(path))
        return QCoreApplication::translate("PlatformFiles", "Inside the app");
    const QString storage = u"/storage/emulated/0/"_s;
    if (path.startsWith(storage))
        return path.mid(storage.size());
    return path;
#elif defined(Q_OS_IOS)
    Q_UNUSED(path);
    return QCoreApplication::translate("PlatformFiles", "Ductus in the Files app");
#else
    return QDir::toNativeSeparators(path);
#endif
}

QString privateLibraryPath()
{
    // On Android: the app's own folder in external storage; elsewhere the same as shared.
    return QStandardPaths::writableLocation(QStandardPaths::DocumentsLocation) + u"/Ductus"_s;
}

} // namespace PlatformFiles
