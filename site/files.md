# Files, versions and import

## Library folder

Your library is an ordinary folder, **Documents/Ductus** unless you choose another one in
**File, Library…**.

- Notebooks and sections are folders.
- Pages are SVG files. Any browser can show them, pictures included.
- PDFs stay PDFs.
- Recordings are Ogg files in a folder beside their page, such as `Week 1.assets`. Most players can play them.

You can copy, back up and rename them with any file manager. When you copy or rename a page over a PDF or one
with recordings, take its `.assets` folder along.

## Sync

Sync the library folder with Nextcloud, Syncthing or a similar tool to use your notes on several
devices. Ductus has no cloud of its own.

Let the sync finish before you open the same page on another device. If a page changed on two
devices at once, the sync tool keeps a second copy, and the sidebar marks it as a
**Sync conflict copy**. The **•••** menu of that copy settles it:

- **Compare with the original** shows the two side by side.
- **Combine both** adds to the original what only the copy has. This also brings back what one of the
  two had deleted. **Undo** takes it back.
- **Keep this version** puts the copy in the original's place. What was there stays in **Versions**.
- **Keep the original** moves the copy to the trash.

## Saving

Ductus saves shortly after you stop writing, when you switch pages and when you quit.
**Settings, Library** changes the delay or turns automatic saving off. **Ctrl+S** saves at once.

If a page can't be saved, for example because the disk is full or the folder is gone, **Not saved** in
the title bar stays until it is. Your changes are still on the open page, and Ductus keeps trying.

## Versions

**File, Versions…** lists earlier versions of the open page. Ductus keeps one from each session
and one every 10 minutes while you work, up to 30 per page. Large PDFs may keep fewer.

- **Restore** puts a version back. The current state is kept as a version too.
- The copy button opens it as a page of its own.

## Trash

Deleted pages and notebooks go to **File, Trash…**, where you can restore them. They stay until
you delete them for good.

Versions and trash are kept on each device, outside the library folder, so they are **not**
synced or backed up with it. **Settings, Library, Show data folder** shows where they are.

## Import

**File, Import…** brings in a file or a whole folder. The originals are only read, never changed.

| App | Files |
| --- | --- |
| Xournal++, Xournal | `.xopp`, `.xoj` |
| Rnote | `.rnote` |
| OneNote | `.one`, `.onetoc2`, `.onepkg`, or a notebook folder |

Ductus tells you when something couldn't be brought over, such as LaTeX formulas from Xournal++.
For a Xournal++ file written on a PDF, keep that PDF next to it, or its pages come in blank.
