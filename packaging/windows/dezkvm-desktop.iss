; Inno Setup script for DezKVM Desktop.
; Build: iscc /DAppVersion=0.1.0 /DArch=x64 /DSourceDir=<dir with exe> /DOutputDir=<out> dezkvm-desktop.iss
#ifndef AppVersion
  #define AppVersion "0.1.0"
#endif
#ifndef Arch
  #define Arch "x64"
#endif
#ifndef SourceDir
  #define SourceDir "."
#endif
#ifndef OutputDir
  #define OutputDir "."
#endif

[Setup]
AppId={{B7C6C6E1-3B53-4E59-9C4A-6D0E5E1A9D41}
AppName=DezKVM Desktop
AppVersion={#AppVersion}
AppPublisher=DezKVM Desktop contributors
AppPublisherURL=https://github.com/palermostest25/DezKVM-Go
DefaultDirName={autopf}\DezKVM Desktop
DefaultGroupName=DezKVM Desktop
DisableProgramGroupPage=yes
PrivilegesRequired=lowest
PrivilegesRequiredOverridesAllowed=dialog
OutputDir={#OutputDir}
OutputBaseFilename=DezKVM_Desktop-{#AppVersion}-windows-{#Arch}-setup
SetupIconFile=..\..\app\assets\icon.ico
UninstallDisplayIcon={app}\dezkvm-desktop.exe
Compression=lzma2/max
SolidCompression=yes
WizardStyle=modern
LicenseFile=..\..\..\LICENSE
#if Arch == "arm64"
ArchitecturesAllowed=arm64
ArchitecturesInstallIn64BitMode=arm64
#else
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
#endif

[Files]
Source: "{#SourceDir}\dezkvm-desktop.exe"; DestDir: "{app}"; Flags: ignoreversion
Source: "{#SourceDir}\LICENSE.txt"; DestDir: "{app}"; Flags: ignoreversion
Source: "{#SourceDir}\THIRD_PARTY_LICENSES.md"; DestDir: "{app}"; Flags: ignoreversion
Source: "{#SourceDir}\THIRD_PARTY_LICENSES_FULL.txt"; DestDir: "{app}"; Flags: ignoreversion skipifsourcedoesntexist
Source: "{#SourceDir}\README.txt"; DestDir: "{app}"; Flags: ignoreversion isreadme

[Icons]
Name: "{autoprograms}\DezKVM Desktop"; Filename: "{app}\dezkvm-desktop.exe"
Name: "{autodesktop}\DezKVM Desktop"; Filename: "{app}\dezkvm-desktop.exe"; Tasks: desktopicon

[Tasks]
Name: "desktopicon"; Description: "{cm:CreateDesktopIcon}"; GroupDescription: "{cm:AdditionalIcons}"; Flags: unchecked

[Run]
Filename: "{app}\dezkvm-desktop.exe"; Description: "{cm:LaunchProgram,DezKVM Desktop}"; Flags: nowait postinstall skipifsilent

; Settings live in %APPDATA%\DezKVM\DezKVM Desktop\config and are kept on uninstall
; so a reinstall remembers your devices. Delete that folder to remove them.
