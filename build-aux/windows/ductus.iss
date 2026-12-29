; Built by package.ps1. Per-user by default, so no administrator rights are needed.

#ifndef AppVersion
  #define AppVersion "0.0.0"
#endif
#ifndef Arch
  #define Arch "x64"
#endif
; The x64 build also runs on Windows on ARM.
#define Allowed Arch == "x64" ? "x64compatible" : Arch

[Setup]
AppId={{6B0E6C9A-3F1D-4D7B-9A8E-2C5F1D0B7E41}
AppName=Ductus
AppVersion={#AppVersion}
AppPublisher=Ductus
DefaultDirName={autopf}\Ductus
DefaultGroupName=Ductus
DisableProgramGroupPage=yes
PrivilegesRequired=lowest
PrivilegesRequiredOverridesAllowed=dialog
ArchitecturesAllowed={#Allowed}
ArchitecturesInstallIn64BitMode={#Allowed}
LicenseFile={#SourceDir}\LICENSE.txt
OutputDir={#OutputDir}
OutputBaseFilename=Ductus-{#AppVersion}-windows-{#Arch}-setup
SetupIconFile=..\..\data\icons\app.ductus.Ductus.ico
UninstallDisplayIcon={app}\ductus.exe
Compression=lzma2/max
SolidCompression=yes
WizardStyle=modern
ChangesAssociations=yes

[Languages]
Name: "english"; MessagesFile: "compiler:Default.isl"
Name: "german"; MessagesFile: "compiler:Languages\German.isl"

[Tasks]
Name: "desktopicon"; Description: "{cm:CreateDesktopIcon}"; GroupDescription: "{cm:AdditionalIcons}"; Flags: unchecked
Name: "svgassoc"; Description: "{cm:AssocFileExtension,Ductus,.svg}"

[Files]
Source: "{#SourceDir}\*"; DestDir: "{app}"; Flags: ignoreversion recursesubdirs createallsubdirs

[Registry]
; Ductus pages: Ductus shows up under "Open with" for .svg files and in Settings › Default apps.
; Windows asks once which app to keep; it doesn't let installers take over a file type.
Root: HKA; Subkey: "Software\Classes\Ductus.Page"; ValueType: string; ValueName: ""; ValueData: "Ductus page"; Flags: uninsdeletekey; Tasks: svgassoc
Root: HKA; Subkey: "Software\Classes\Ductus.Page\DefaultIcon"; ValueType: string; ValueName: ""; ValueData: "{app}\ductus.exe,0"; Tasks: svgassoc
Root: HKA; Subkey: "Software\Classes\Ductus.Page\shell\open\command"; ValueType: string; ValueName: ""; ValueData: """{app}\ductus.exe"" ""%1"""; Tasks: svgassoc
Root: HKA; Subkey: "Software\Classes\.svg\OpenWithProgids"; ValueType: string; ValueName: "Ductus.Page"; ValueData: ""; Flags: uninsdeletevalue; Tasks: svgassoc
Root: HKA; Subkey: "Software\Classes\Applications\ductus.exe"; Flags: uninsdeletekey; Tasks: svgassoc
Root: HKA; Subkey: "Software\Classes\Applications\ductus.exe\SupportedTypes"; ValueType: string; ValueName: ".svg"; ValueData: ""; Tasks: svgassoc
; PDFs: only offered, under "Open with" and in Settings › Default apps. Nothing changes until the user picks Ductus.
Root: HKA; Subkey: "Software\Classes\Ductus.Pdf"; ValueType: string; ValueName: ""; ValueData: "PDF"; Flags: uninsdeletekey
Root: HKA; Subkey: "Software\Classes\Ductus.Pdf\DefaultIcon"; ValueType: string; ValueName: ""; ValueData: "{app}\ductus.exe,0"
Root: HKA; Subkey: "Software\Classes\Ductus.Pdf\shell\open\command"; ValueType: string; ValueName: ""; ValueData: """{app}\ductus.exe"" ""%1"""
Root: HKA; Subkey: "Software\Classes\.pdf\OpenWithProgids"; ValueType: string; ValueName: "Ductus.Pdf"; ValueData: ""; Flags: uninsdeletevalue
Root: HKA; Subkey: "Software\Ductus"; Flags: uninsdeletekeyifempty
Root: HKA; Subkey: "Software\Ductus\Capabilities"; ValueType: string; ValueName: "ApplicationName"; ValueData: "Ductus"; Flags: uninsdeletekey
Root: HKA; Subkey: "Software\Ductus\Capabilities"; ValueType: string; ValueName: "ApplicationDescription"; ValueData: "Handwritten notebooks for pen and touch"
Root: HKA; Subkey: "Software\Ductus\Capabilities\FileAssociations"; ValueType: string; ValueName: ".pdf"; ValueData: "Ductus.Pdf"
Root: HKA; Subkey: "Software\Ductus\Capabilities\FileAssociations"; ValueType: string; ValueName: ".svg"; ValueData: "Ductus.Page"; Tasks: svgassoc
Root: HKA; Subkey: "Software\RegisteredApplications"; ValueType: string; ValueName: "Ductus"; ValueData: "Software\Ductus\Capabilities"; Flags: uninsdeletevalue

[Icons]
Name: "{autoprograms}\Ductus"; Filename: "{app}\ductus.exe"
Name: "{autodesktop}\Ductus"; Filename: "{app}\ductus.exe"; Tasks: desktopicon

[Run]
Filename: "{app}\ductus.exe"; Description: "{cm:LaunchProgram,Ductus}"; Flags: nowait postinstall skipifsilent
; Silent runs are updates from inside Ductus: start it again.
Filename: "{app}\ductus.exe"; Flags: nowait; Check: WizardSilent
