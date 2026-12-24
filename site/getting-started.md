# Getting started

## Install

Download the file for your system from the
[releases](https://github.com/wieluk/ductus/releases) page.

| System | File | Notes |
| --- | --- | --- |
| Linux | `.flatpak` | `flatpak install --user Ductus-<version>-linux-x86_64.flatpak`. On ARM, take `linux-aarch64`. |
| Windows | `-setup.exe` | `windows-x64` for most PCs, `windows-arm64` for PCs with a Snapdragon or other ARM processor. Needs no administrator rights. |
| Android | `.apk` | For 64-bit ARM devices. Android asks you to allow the install. |
| iPad | `.ipa` | Experimental, needs iPadOS 17. See [Install on an iPad](#install-on-an-ipad). |

On Linux you can also install from the Ductus repository:

```bash
flatpak install --user https://wieluk.github.io/ductus/repo/ductus.flatpakref
```

### Install on an iPad

Ductus isn't in the App Store. You install it with your own Apple ID; a free one is enough. One of
these tools does it:

- **[Sideloadly](https://sideloadly.io)** on a Windows PC or Mac: connect the iPad, choose the
  `.ipa` file and start.
- **[SideStore](https://sidestore.io)** on the iPad itself: needs a computer only to set it up, then
  opens the `.ipa` file.

If the iPad doesn't open Ductus at first, turn on **Settings, Privacy & Security, Developer Mode**
and trust your Apple ID in **Settings, General, VPN & Device Management**.

With a free Apple ID, Apple lets an app run for **7 days**. Then it doesn't open until the tool
refreshes it, and both tools can do that for you. Your notes stay.

## First start

Ductus starts with a notebook and an empty page, so you can write right away. Notes are kept in
**Documents/Ductus**. To use another folder, choose **File, Library…**.

- The **pen** writes. **Fingers** scroll and zoom.
- The **mouse** draws too, if you have no pen at hand.
- The tabs at the top hold everything else: **File**, **Draw**, **Insert**, **Page** and **View**.
- Pages save by themselves.

No pen, but a touchscreen? Turn on **Draw, Finger draws**.

## Where Android keeps notes

On Android, Ductus asks once whether to keep notes in **Documents/Ductus**. This needs the
"All files access" permission.

| | In Documents | Inside the app |
| --- | --- | --- |
| Uninstalling Ductus | Notes stay | Notes are deleted |
| Backups and sync apps | Can reach them | Can't reach them |

If you kept them in the app, **Settings, Library, Move them to Documents** moves them later.

## Where an iPad keeps notes

Notes are in the app's own folder. The Files app shows it under **On My iPad, Ductus**. Deleting
Ductus deletes them too, so copy them somewhere else first.

## Updates

Ductus looks for a new version when it starts and once a day, and offers each one once. Nothing
installs before you agree.

- **Flatpak**: updates come from the Ductus repository.
- **Windows installer**: the update downloads and installs itself.
- **Android**: the update downloads, then Android asks before installing it.
- **iPad**: Ductus opens the download page. Install the new `.ipa` file over the old app.

The check asks GitHub for the newest release and sends nothing else. Turn it off in
**Settings, About**.

## Troubleshooting

**The window looks garbled or stays empty.** Turn on **Settings, Appearance, Draw without the
graphics card** and restart Ductus. This is slower, but avoids graphics driver problems.

**The pen writes thin lines, or its buttons do nothing.** **Settings, Pen & input, Pen test**
shows what the pen reports: pressure, tilt, buttons and the eraser end. What doesn't show up
there doesn't reach Ductus.

**A page couldn't be saved.** Your changes stay on the open page. Check that the library folder
is there and can be written to, then choose **Try again**.

Something else? [Open an issue](https://github.com/wieluk/ductus/issues) with your system and
the version from **Settings, About**.
