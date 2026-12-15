; The Windows installer, built with Inno Setup 6 by the release workflow:
;
;   iscc /DAppVersion=0.3.0 "/DSourceExe=<repo>\target\release\fondkoll.exe" "/O<repo>\dist" installer\fondkoll.iss
;
; A per-user install (no admin rights) in %LOCALAPPDATA%\Programs\Fondkoll, with a Start menu shortcut and an entry
; in Installed apps. The in-app updater replaces fondkoll.exe in place, and the program keeps the version shown in
; Installed apps current (app/src/install.rs, which also knows the AppId below). Uninstalling keeps the config
; (%APPDATA%\fondkoll) and the data (%LOCALAPPDATA%\fondkoll).

#ifndef AppVersion
  #error Pass the version: /DAppVersion=X.Y.Z
#endif
#ifndef SourceExe
  #define SourceExe "..\target\release\fondkoll.exe"
#endif

[Setup]
; Never change: Windows finds the installed copy by it (registry key "SvampbobDev.Fondkoll_is1").
AppId=SvampbobDev.Fondkoll
AppName=Fondkoll
AppVersion={#AppVersion}
AppVerName=Fondkoll {#AppVersion}
AppPublisher=Fondkoll
AppPublisherURL=https://fondkoll.byeric.me/
AppSupportURL=https://github.com/SvampbobDev/fondkoll/issues
AppUpdatesURL=https://github.com/SvampbobDev/fondkoll/releases
VersionInfoVersion={#AppVersion}
PrivilegesRequired=lowest
DefaultDirName={autopf}\Fondkoll
DisableProgramGroupPage=yes
DisableDirPage=auto
UninstallDisplayName=Fondkoll
UninstallDisplayIcon={app}\fondkoll.exe
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
WizardStyle=modern
SetupIconFile=..\assets\icon\fondkoll.ico
; Close a running Fondkoll before replacing it; the last page offers to start it again.
CloseApplications=yes
RestartApplications=no
OutputBaseFilename=fondkoll-setup-windows-x86_64
Compression=lzma2
SolidCompression=yes

[Tasks]
Name: desktopicon; Description: "{cm:CreateDesktopIcon}"; GroupDescription: "{cm:AdditionalIcons}"; Flags: unchecked

[Files]
Source: "{#SourceExe}"; DestDir: "{app}"; DestName: "fondkoll.exe"; Flags: ignoreversion

[Icons]
Name: "{autoprograms}\Fondkoll"; Filename: "{app}\fondkoll.exe"
Name: "{autodesktop}\Fondkoll"; Filename: "{app}\fondkoll.exe"; Tasks: desktopicon

[Run]
Filename: "{app}\fondkoll.exe"; Description: "{cm:LaunchProgram,Fondkoll}"; Flags: nowait postinstall skipifsilent

[UninstallDelete]
; Left behind by the in-app updater.
Type: files; Name: "{app}\fondkoll.exe.old"
Type: files; Name: "{app}\fondkoll.exe.new"
